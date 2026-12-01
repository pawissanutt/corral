use std::{fs, path::PathBuf};

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use serde_json::json;

use crate::{
    Actor, Engine, LaunchSpec, Next, Op, Origin, Outcome, Role, Run, Runner, SessionRef, Status,
    Store, Task, TaskEdit, as_refusal,
    checkout::Checkout,
    config::{CommandContext, EffectiveProject, render_command, render_wrap, valid_env_key},
    events::EventKind,
    prompt::{PromptReferences, write_prompt},
    refuse,
    runner::{
        InputTag, acp,
        pi::{PiRunner, SubmitReply},
    },
    tasks::{next_retry, set_lifecycle},
};

mod base;
mod pending;
mod stop;
pub(crate) mod worker;

use base::dispatch_next;
pub(crate) use pending::PendingLaunch;

#[derive(Clone, Copy)]
pub(crate) struct DispatchAcp<'a> {
    pub enabled: bool,
    pub mode: Option<&'a str>,
}

pub(crate) struct LaunchRequest<'a> {
    pub task: &'a Task,
    pub checkout: &'a Checkout,
    pub role: Role,
    pub profile: &'a str,
    pub note: Option<&'a str>,
    pub project: Option<&'a EffectiveProject>,
    pub fresh: bool,
}

impl Engine {
    pub fn dispatch(
        &self,
        id: &str,
        profile: Option<&str>,
        base: Option<&str>,
        force: bool,
    ) -> Result<Run> {
        self.dispatch_with_acp_mode(id, profile, base, force, None)
    }

    pub fn dispatch_with_acp_mode(
        &self,
        id: &str,
        profile: Option<&str>,
        base: Option<&str>,
        force: bool,
        acp_mode: Option<&str>,
    ) -> Result<Run> {
        self.dispatch_as(
            id,
            profile,
            base,
            force,
            self.actor,
            DispatchAcp {
                enabled: true,
                mode: acp_mode,
            },
        )
    }

    pub(crate) fn dispatch_as(
        &self,
        id: &str,
        profile: Option<&str>,
        base: Option<&str>,
        force: bool,
        actor: Actor,
        acp: DispatchAcp<'_>,
    ) -> Result<Run> {
        let op = |id: &str| Op::Dispatch {
            id: id.into(),
            profile: profile.map(str::to_owned),
            base: base.map(str::to_owned),
            acp_mode: acp.mode.map(str::to_owned),
        };
        self.check_force(force, || op(id))?;
        self.launch_transaction(id, |store, pending| {
            let mut task = store.require_task(id)?;
            if store.is_filed_plan_parent(id)? {
                return Err(refuse(
                    "a filed board plan parent summarizes its children and is never dispatched, \
                     even with --force; dispatch its children instead",
                    Vec::new(),
                ));
            }
            if !matches!(task.status, Status::Backlog | Status::Ready) {
                let move_op = Op::Move {
                    id: id.into(),
                    status: Status::Ready,
                };
                let next = if task.status == Status::Idea {
                    Next::run(move_op)
                } else {
                    Next::force(move_op)
                };
                return Err(refuse(
                    "dispatch requires a Backlog or Ready task, even with --force",
                    vec![next],
                ));
            }
            let project_name = self.dispatch_project(&task)?;
            let project = self.config.effective_project(project_name)?;
            // The immediate transaction holds admission until the worker start and
            // Running transition commit. Sync's earlier count is only a hint.
            let limits = self.full_slot_limits(store, Some(project_name), Some(&project))?;
            if actor != Actor::Owner
                && let Some(limit) = limits.first()
            {
                return Err(refuse(format!("no free task slot ({limit})"), vec![]));
            }
            let mut skipped = Vec::new();
            let mut next = Vec::new();
            for dependency in &task.depends_on {
                let dependency_task = store.get_task(dependency)?;
                if dependency_task
                    .as_ref()
                    .is_some_and(|dep| dep.status == Status::Done)
                {
                    continue;
                }
                if skipped.is_empty() {
                    skipped.push("dependencies");
                }
                if !force && dependency_task.is_some() {
                    next.push(Next::force(Op::Move {
                        id: dependency.clone(),
                        status: Status::Done,
                    }));
                }
            }
            skipped.extend(limits);
            if !skipped.is_empty() && !force {
                next.insert(0, Next::force(op(id)));
                return Err(refuse(
                    format!("dispatch blocked by {}", skipped.join(", ")),
                    next,
                ));
            }
            let profile = self
                .config
                .resolve_worker_route(&task, profile)
                .map_err(|error| {
                    self.profile_choices(
                        error,
                        |profile| Op::Dispatch {
                            id: id.into(),
                            profile: Some(profile),
                            base: base.map(str::to_owned),
                            acp_mode: acp.mode.map(str::to_owned),
                        },
                        force,
                    )
                })?
                .profile;
            let worker = self.acp_worker_options(&profile, actor, acp)?;
            let latest = store.latest_run(id, Role::Worker)?;
            let repo = self
                .root
                .join(&project.path)
                .canonicalize()
                .context("resolve project repository path")?;
            let branch = format!("{}{id}", project.branch_prefix);
            let base = base::resolve_base(
                &repo,
                &branch,
                base.or(task.base.as_deref()).or(project.base.as_deref()),
                |base| Op::Dispatch {
                    id: id.into(),
                    profile: Some(profile.clone()),
                    base: Some(base),
                    acp_mode: acp.mode.map(str::to_owned),
                },
                force,
            )?;
            let mut checkout = Checkout {
                path: repo.join(".worktrees").join(id),
                repo,
                branch,
                base,
                base_sha: String::new(),
            };
            let reuse = latest.as_ref().is_some_and(|last| {
                last.branch == checkout.branch && last.worktree == checkout.path
            });
            pending.reserve_checkout(self.checkout_repo_writer(&checkout.repo, id)?);
            #[cfg(unix)]
            if worker.is_some() {
                self.require_takeover_sessions_closed(id)?;
            }
            self.prepare_checkout(&mut checkout, pending, reuse, false, None)?;
            let run = self.start_run_selected(
                store,
                pending,
                LaunchRequest {
                    task: &task,
                    checkout: &checkout,
                    role: Role::Worker,
                    profile: &profile,
                    note: None,
                    project: Some(&project),
                    fresh: false,
                },
                worker,
            )?;
            set_lifecycle(&mut task, Status::Running);
            if actor == Actor::Owner {
                task.round = 0;
            }
            store.update_task(&task)?;
            self.event(
                store,
                Some(id),
                Some(&run.id),
                EventKind::Dispatched,
                actor,
                json!({"profile":run.profile,"base":run.base}),
            )?;
            if force {
                self.event(
                    store,
                    Some(id),
                    Some(&run.id),
                    EventKind::Forced,
                    actor,
                    json!({"operation":"dispatch","skipped":skipped}),
                )?;
            }
            self.supersede_runs(store, id, |previous| previous.id != run.id)?;
            Ok(run)
        })
    }

    fn dispatch_project<'a>(&self, task: &'a Task) -> Result<&'a str> {
        task.project.as_deref().filter(|name| self.config.projects.contains_key(*name)).ok_or_else(|| {
            let next = self.config.projects.keys().map(|project| {
                Next::run(Op::Edit {
                    id: task.id.clone(),
                    edit: TaskEdit { project: Some(Some(project.clone())), ..TaskEdit::default() },
                })
            }).collect();
            refuse("dispatch requires a configured project; set the task's project or update .corral-next/corral.toml", next)
        })
    }

    pub fn reply(&self, id: &str, text: &str) -> Result<Run> {
        self.reply_with_attachments(id, text, &[])
    }

    pub fn reply_with_attachments(&self, id: &str, text: &str, paths: &[PathBuf]) -> Result<Run> {
        self.reply_to(id, None, text, paths)
    }

    /// Answer block `block` (its `blocked` event's sequence number), or with `None` send an
    /// ordinary reply. A bound answer is refused before anything is sent once its block was
    /// answered or replaced, so two surfaces or a retry answer it once.
    pub fn reply_to(
        &self,
        id: &str,
        block: Option<u64>,
        text: &str,
        paths: &[PathBuf],
    ) -> Result<Run> {
        self.reply_with(
            id,
            None,
            block,
            text,
            paths,
            |runner, run, session, origin, message| {
                if matches!(session, SessionRef::Acp { .. }) {
                    return worker::send_owner_reply(run, message, None).map(|_| ());
                }
                runner.send(session, message, origin)
            },
        )
        .map(|(run, ())| run)
    }

    pub fn reply_tagged(
        &self,
        id: &str,
        run: &str,
        text: &str,
        tag: InputTag<'_>,
    ) -> Result<SubmitReply> {
        self.reply_with(
            id,
            Some(run),
            None,
            text,
            &[],
            |runner, run, session, origin, message| {
                if matches!(session, SessionRef::Acp { .. }) {
                    return worker::send_owner_reply(run, message, Some(tag));
                }
                runner.send_tagged(session, message, origin, tag)
            },
        )
        .map(|(_, reply)| reply)
    }

    fn reply_with<T>(
        &self,
        id: &str,
        expected_run: Option<&str>,
        expected_block: Option<u64>,
        text: &str,
        paths: &[PathBuf],
        send: impl FnOnce(PiRunner<'_>, &Run, &SessionRef, Origin, &str) -> Result<T>,
    ) -> Result<(Run, T)> {
        let acp_route = self
            .store
            .latest_run(id, Role::Worker)?
            .is_some_and(|run| matches!(run.session, Some(SessionRef::Acp { .. })));
        let _writer = if acp_route {
            self.checkout_stop_locks(id)?
        } else {
            self.checkout_writer(id)?
        };
        self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            let mut run = self.last_worker(store, &task)?;
            if expected_run.is_some_and(|expected| expected != run.id) {
                return Err(refuse("reply requires the current worker run", vec![]));
            }
            if matches!(task.status, Status::Done | Status::Dropped) {
                return Err(refuse("reply requires a live worker", vec![next_retry(id)]));
            }
            if let Some(block) = expected_block {
                store.require_current_block(&task, block)?;
            }
            // A host's question card is answered only on that card: ordinary text is neither
            // consent to a tool call nor a structured answer, and must not unblock it.
            if task.status == Status::Blocked
                && let Some(card) = store.open_card(id)?
            {
                return Err(refuse(
                    format!(
                        "{id} waits on the worker's question {} in session {}: answer it on that card; nothing was sent",
                        card.id, card.session
                    ),
                    vec![],
                ));
            }
            let session = if acp_route {
                if self.actor != Actor::Owner || !paths.is_empty() || !task.status.holds_slot() {
                    return Err(refuse("ACP task reply requires the owner, an active task and text without attachments", vec![]));
                }
                self.require_acp_worker_input_ready(&run)?;
                run.session.as_ref().context("no committed ACP worker session")?
            } else {
                let Some(session) = self.live_session(&run)? else {
                    return Err(refuse("reply requires a live worker", vec![next_retry(id)]));
                };
                // The host may have asked since the last sync: its card, not this text,
                // answers that question.
                if let Ok((_, _, Some(activity))) = self.session_runner().observe_activity(session)
                    && let Some(question) = activity.question
                {
                    return Err(refuse(
                        format!(
                            "{id}'s worker now asks question {} on its card: answer it there; nothing was sent",
                            question.card
                        ),
                        vec![],
                    ));
                }
                session
            };
            let origin = if self.actor == Actor::Auto {
                Origin::Auto
            } else {
                Origin::Owner
            };
            let message = self.message_with_attachments(store, id, text, paths)?;
            let delivered = send(self.session_runner(), &run, session, origin, &message)
                .map_err(|error| {
                    if acp_route {
                        return error;
                    }
                    if let Some(refusal) = as_refusal(&error) {
                        refuse(
                            &refusal.reason,
                            vec![Next::run(Op::Retry {
                                id: id.into(),
                                profile: None,
                                fresh: false,
                                note: Some(text.into()),
                            })],
                        )
                    } else {
                        error
                    }
                })
                .context("deliver worker reply")?;
            if run.quiet_since.take().is_some() {
                store.update_run(&run)?;
            }
            self.event(
                store,
                Some(id),
                Some(&run.id),
                EventKind::Replied,
                self.actor,
                json!({"text":message}),
            )?;
            if task.status == Status::Blocked && !acp_route {
                // The owner's own words are the outcome; attachment content stays on the task.
                store.resolve_questions(
                    id,
                    corral_types::inbox::InboxResolution::Answered,
                    self.actor,
                    Some(store.latest_seq()?),
                    Some(text),
                )?;
                set_lifecycle(&mut task, Status::Running);
                if self.actor == Actor::Owner {
                    task.round = 0;
                }
                store.update_task(&task)?;
                self.event(
                    store,
                    Some(id),
                    Some(&run.id),
                    EventKind::Resumed,
                    self.actor,
                    json!({}),
                )?;
            }
            Ok((run, delivered))
        })
    }

    pub fn retry(
        &self,
        id: &str,
        profile: Option<&str>,
        fresh: bool,
        note: Option<&str>,
    ) -> Result<Run> {
        self.retry_selected(id, profile, fresh, note, None)
    }

    pub(crate) fn retry_selected(
        &self,
        id: &str,
        profile: Option<&str>,
        fresh: bool,
        note: Option<&str>,
        selected: Option<&str>,
    ) -> Result<Run> {
        self.launch_transaction(id, |store, pending| {
            let mut task = store.require_task(id)?;
            if store.is_filed_plan_parent(id)? {
                return Err(refuse(
                    "a filed board plan parent summarizes its children and never runs a worker",
                    Vec::new(),
                ));
            }
            if let Some(run) = selected {
                store.require_relaunch_target(&task, Role::Worker, run)?;
            }
            let last = self.last_worker(store, &task)?;
            let profile = self
                .config
                .require_profile(profile.unwrap_or(&last.profile))
                .map_err(|error| {
                    self.profile_choices(
                        error,
                        |profile| Op::Retry {
                            id: id.into(),
                            profile: Some(profile),
                            fresh,
                            note: note.map(str::to_owned),
                        },
                        false,
                    )
                })?;
            // Refuse before stopping the old worker or modifying its checkout.
            self.config.reject_acp_launch(&profile)?;
            let project = self.project_for(&task)?;
            if !task.status.holds_slot() {
                self.require_dispatch_slot(store, task.project.as_deref(), project.as_ref())?;
            }
            let mut checkout = Checkout::from_run(&last)?;
            pending.reserve_checkout(self.checkout_repo_writer(&checkout.repo, id)?);
            self.supersede_runs(store, id, |run| run.role == Role::Worker)?;
            self.prepare_checkout(
                &mut checkout,
                pending,
                true,
                fresh,
                last.head_sha.as_deref(),
            )?;
            let run = self.start_run(
                store,
                pending,
                LaunchRequest {
                    task: &task,
                    checkout: &checkout,
                    role: Role::Worker,
                    profile: &profile,
                    note,
                    project: project.as_ref(),
                    fresh,
                },
            )?;
            set_lifecycle(&mut task, Status::Running);
            task.round = 0;
            store.update_task(&task)?;
            self.event(
                store,
                Some(id),
                Some(&run.id),
                EventKind::Resumed,
                self.actor,
                json!({"retry":true,"fresh":fresh,"note":note}),
            )?;
            Ok(run)
        })
    }

    fn prepare_checkout(
        &self,
        checkout: &mut Checkout,
        pending: &mut PendingLaunch,
        reuse: bool,
        fresh: bool,
        old_head: Option<&str>,
    ) -> Result<()> {
        corral_git::validate_branch_name(&checkout.branch).context("validate task branch name")?;
        corral_git::validate_branch_name(&checkout.base).context("validate base branch name")?;
        ensure!(
            checkout.branch != checkout.base,
            "task branch and base must differ"
        );
        let base_ref = checkout.base_ref();
        let base_sha =
            corral_git::rev_sha(&checkout.repo, &base_ref).context("resolve local base branch")?;
        let exists = checkout.branch_exists()?;
        let path_exists = checkout
            .path
            .try_exists()
            .context("inspect task worktree path")?;
        ensure!(
            reuse || !(exists || path_exists),
            "task worktree or branch already exists outside its run history"
        );
        if path_exists {
            ensure!(exists, "task worktree exists but its branch is missing");
        } else {
            let start = if fresh {
                &base_sha
            } else {
                old_head.unwrap_or(&base_sha)
            };
            corral_git::worktree_add(&checkout.repo, &checkout.path, &checkout.branch, start)
                .context("create task worktree")?;
            pending.checkout = Some((
                Checkout {
                    repo: checkout.repo.clone(),
                    path: checkout.path.clone(),
                    branch: checkout.branch.clone(),
                    base: checkout.base.clone(),
                    base_sha: String::new(),
                },
                !exists,
            ));
        }
        checkout.verify_branch()?;
        if fresh && exists {
            checkout.reset_to_base()?;
        }
        checkout.base_sha = if fresh || (!exists && old_head.is_none()) {
            base_sha
        } else {
            checkout.merge_base()?
        };
        Ok(())
    }

    pub(crate) fn start_run(
        &self,
        store: &Store,
        pending: &mut PendingLaunch,
        request: LaunchRequest<'_>,
    ) -> Result<Run> {
        self.start_run_selected(store, pending, request, None)
    }

    fn start_run_selected(
        &self,
        store: &Store,
        pending: &mut PendingLaunch,
        request: LaunchRequest<'_>,
        worker: Option<worker::WorkerOptions<'_>>,
    ) -> Result<Run> {
        let LaunchRequest {
            task,
            checkout,
            role,
            profile,
            note,
            project,
            fresh,
        } = request;
        let definition = self
            .config
            .profiles
            .get(profile)
            .with_context(|| format!("unknown profile {profile:?}"))?;
        let harness = self
            .config
            .harnesses
            .get(&definition.harness)
            .with_context(|| format!("unknown harness {:?}", definition.harness))?;
        if worker.is_none() || role != Role::Worker {
            definition.reject_acp_launch(Some(harness))?;
        }
        pending.reserve_checkout(self.checkout_repo_writer(&checkout.repo, &task.id)?);
        let mut run = Run {
            id: store.next_run_id(&task.id)?,
            task: task.id.clone(),
            role,
            profile: profile.to_owned(),
            harness: definition.harness.clone(),
            model: definition.model.clone(),
            effort: definition.effort.clone(),
            worktree: checkout.path.clone(),
            branch: checkout.branch.clone(),
            base: checkout.base.clone(),
            base_sha: checkout.base_sha.clone(),
            session: None,
            started: Timestamp::now(),
            ended: None,
            outcome: None,
            summary: None,
            head_sha: None,
            quiet_since: None,
        };
        let checkout_identity = crate::takeover::identity::CheckoutIdentity::capture_run(&run);
        let parent = self.state_dir.join("runs").join(&task.id);
        fs::create_dir_all(&parent).context("create task run directory")?;
        let dir = parent.join(&run.id);
        let pi = harness.kind(&definition.harness) == crate::config::HarnessKind::Pi;
        if pi || worker.is_some() {
            crate::runner::pi::private_dir(&dir, false)?;
        } else {
            fs::create_dir(&dir)
                .with_context(|| format!("create run directory {}", dir.display()))?;
        }
        pending.dir = Some(dir.clone());
        let mut references = PromptReferences::load(self, store, task, note)?;
        if crate::review_verdict::is_pi_reviewer(&run) {
            references.review_request = Some(store.pi_review_request(task)?);
        }
        if let Some(options) = worker {
            let identity =
                checkout_identity.context("cannot verify ACP worker checkout identity")?;
            self.start_acp_worker(store, pending, &mut run, &request, &references, options)?;
            identity.record(store, &run)?;
            return Ok(run);
        }
        let prompt_file = dir.join("prompt.md");
        let bin = crate::binary_path()?;
        write_prompt(
            &prompt_file,
            &bin,
            task,
            &run,
            note,
            &self.config,
            &references,
        )?;
        let label = format!("{} {}", task.id, task.title);
        let command = render_command(
            harness,
            definition,
            &CommandContext {
                prompt_file: &prompt_file,
                name: &label,
                task: &task.id,
                worktree: &run.worktree,
                corral: &bin,
            },
        )
        .context("render session launch command")?;
        let root = self.root.to_str().context("workspace root is not UTF-8")?;
        let exports = [
            ("CORRAL_NEXT_ROOT", root),
            ("CORRAL_TASK", task.id.as_str()),
            ("CORRAL_RUN", run.id.as_str()),
            (
                "CORRAL_ACTOR",
                if role == Role::Reviewer {
                    "reviewer"
                } else {
                    "agent"
                },
            ),
        ];
        let mut env = Vec::with_capacity(
            exports.len() + usize::from(pi) + project.map_or(0, |p| p.env.len()),
        );
        if let Some(project) = project {
            for (key, value) in &project.env {
                if exports.iter().any(|(reserved, _)| reserved == key)
                    || (pi && key == "CORRAL_FRESH")
                {
                    continue;
                }
                ensure!(
                    valid_env_key(key) && !value.contains('\0'),
                    "invalid project environment variable {key:?}"
                );
                env.push((key.clone(), value.clone()));
            }
        }
        if pi {
            // Only the engine decides whether the new host inherits its transcript.
            env.push(("CORRAL_FRESH".into(), if fresh { "1" } else { "0" }.into()));
        }
        env.extend(exports.map(|(key, value)| (key.to_owned(), value.to_owned())));
        let mut spec = LaunchSpec {
            label,
            cwd: run.worktree.clone(),
            command,
            env,
            dir,
            tokens: vec![
                ("task".into(), task.id.clone()),
                ("run".into(), run.id.clone()),
            ],
        };
        let wrap = project.map_or(self.config.runner.wrap.as_deref(), |p| p.wrap.as_deref());
        let prepare = |launch: &mut LaunchSpec| -> Result<()> {
            if let Some(template) = wrap {
                launch.command = render_wrap(
                    template,
                    &launch.command,
                    &self.root,
                    &launch.cwd,
                    &launch.dir,
                )
                .context("render session wrap command")?;
            }
            Ok(())
        };
        let session = if pi {
            self.session_runner().start_with(&spec, prepare)
        } else {
            prepare(&mut spec)?;
            self.runner.start(&spec)
        }
        .context("start agent session")?;
        pending.session = Some(session.clone());
        run.session = Some(session);
        store.insert_run(&run)?;
        if let Some(identity) = checkout_identity {
            identity.record(store, &run)?;
        }
        Ok(run)
    }

    pub(crate) fn launch_transaction<T>(
        &self,
        id: &str,
        execute: impl FnOnce(&Store, &mut PendingLaunch) -> Result<T>,
    ) -> Result<T> {
        let writer = self.checkout_writer(id)?;
        let mut pending = PendingLaunch::default();
        let result = self
            .store
            .transaction(|store| {
                execute(store, &mut pending).map_err(|error| pending.rollback(self, error))
            })
            .map_err(|error| pending.rollback(self, error))?;
        let initial = pending.committed();
        drop(writer);
        if let Some(run) = initial {
            self.recover_acp_initial(&run)?;
        }
        Ok(result)
    }

    pub(crate) fn last_worker(&self, store: &Store, task: &Task) -> Result<Run> {
        store
            .latest_run(&task.id, Role::Worker)?
            .ok_or_else(|| refuse("task has not had a worker run", vec![dispatch_next(task)]))
    }

    pub(crate) fn project_for(&self, task: &Task) -> Result<Option<EffectiveProject>> {
        task.project
            .as_deref()
            .filter(|name| self.config.projects.contains_key(*name))
            .map(|name| self.config.effective_project(name))
            .transpose()
    }

    pub(crate) fn live_session<'a>(&self, run: &'a Run) -> Result<Option<&'a SessionRef>> {
        let Some(session) = run.session.as_ref().filter(|_| run.ended.is_none()) else {
            return Ok(None);
        };
        let live = if matches!(session, SessionRef::Acp { .. }) {
            acp::observe_run(run).map(|_| true)
        } else {
            self.session_runner().is_live(session)
        }
        .with_context(|| format!("read session {}:{}", run.task, run.id))?;
        Ok(live.then_some(session))
    }

    fn supersede_runs(
        &self,
        store: &Store,
        id: &str,
        should_stop: impl Fn(&Run) -> bool,
    ) -> Result<()> {
        for mut run in store.live_runs_for_task(id)? {
            if should_stop(&run) {
                self.end_run(store, &mut run, Outcome::Superseded, true)?;
            }
        }
        Ok(())
    }
}
