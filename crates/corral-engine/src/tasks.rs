use std::{borrow::Cow, path::PathBuf};

use anyhow::{Context, Result};
use corral_types::{TASK_SIZES, normalize_tags};
use jiff::Timestamp;
use serde_json::json;

use crate::{
    Applied, ArtifactKind, Config, Engine, Next, Op, Run, Runner,
    config::EffectiveProject,
    error::{as_refusal, refuse},
    events::{EventKind, NewEvent},
    model::{Actor, Blocked, Outcome, Status, Task},
    store::Store,
};

pub use corral_types::{NewTask, TaskEdit};

impl Engine {
    pub fn new_task(&self, new: NewTask) -> Result<Task> {
        self.store
            .transaction(|store| self.insert_new_task(store, new, &[]))
    }

    /// Publish the task and its reference attachments together, so a ready task
    /// cannot be dispatched before the artifacts in its body are available.
    pub fn file_task(&self, new: NewTask, paths: &[PathBuf]) -> Result<(Applied, Vec<String>)> {
        self.store.transaction(|store| {
            let task = self.insert_new_task(store, new, &[])?;
            let references = self.attach_references_in(store, &task.id, paths)?;
            let mut applied = crate::applied_task(task);
            applied.seq = store.latest_seq()?;
            Ok((applied, references))
        })
    }

    fn attach_references_in(
        &self,
        store: &Store,
        id: &str,
        paths: &[PathBuf],
    ) -> Result<Vec<String>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let run = self.artifact_run(store, id)?;
        paths
            .iter()
            .map(|path| {
                self.add_artifact_file_in(
                    store,
                    self.artifact_target(id, run.as_deref()),
                    path,
                    ArtifactKind::Reference,
                    None,
                    Some(self.config.artifacts.max_bytes),
                )
                .map(|artifact| artifact.reference())
            })
            .collect()
    }

    pub(crate) fn message_with_attachments<'a>(
        &self,
        store: &Store,
        id: &str,
        text: &'a str,
        paths: &[PathBuf],
    ) -> Result<Cow<'a, str>> {
        let references = self.attach_references_in(store, id, paths)?;
        if references.is_empty() {
            return Ok(Cow::Borrowed(text));
        }
        let mut message = text.to_owned();
        if !text.is_empty() {
            message.push_str("\n\n");
        }
        message.push_str(&references.join("\n"));
        Ok(Cow::Owned(message))
    }

    /// The caller holds the creating transaction, including any dedup lookup.
    pub(crate) fn insert_new_task(
        &self,
        store: &Store,
        new: NewTask,
        lens_keys: &[String],
    ) -> Result<Task> {
        if !planning(new.status) {
            return Err(refuse(
                "new tasks must start in idea, backlog, or ready",
                vec![Next::run(Op::New {
                    task: NewTask {
                        status: Status::Backlog,
                        ..new
                    },
                })],
            ));
        }
        validate_size(new.size.as_deref())?;
        let tags = normalize_tags(new.tags).map_err(|reason| refuse(reason, vec![]))?;
        let now = Timestamp::now();
        let mut task = Task {
            id: String::new(),
            title: new.title,
            body: new.body,
            status: new.status,
            project: new.project,
            priority: new.priority,
            kind: new.kind,
            size: new.size,
            difficulty: new.difficulty,
            tags,
            profile: new.profile,
            base: new.base,
            parent: new.parent,
            depends_on: new.depends_on,
            blocked: None,
            attention: None,
            round: 0,
            created: now,
            updated: now,
        };
        if task.status == Status::Ready {
            require_ready_route(&self.config, &task, false).map_err(|error| {
                refuse(
                    format!("{error}; correct the route or let the task start in Backlog by omitting --ready"),
                    vec![],
                )
            })?;
        }
        task.id = store.next_task_id()?;
        store.insert_task(&task)?;
        let mut detail = json!({"status":task.status,"title":task.title});
        if !lens_keys.is_empty() {
            detail["lens_task_keys"] = json!(lens_keys);
        }
        self.task_event(store, &task.id, EventKind::Created, detail)?;
        Ok(task)
    }

    /// Retarget an untouched lens draft without creating a second open task.
    /// The caller holds the writer transaction across both lookup and retargeting.
    pub(crate) fn retarget_lens_draft(
        &self,
        store: &Store,
        mut task: Task,
        repair: NewTask,
        lens_keys: &[String],
    ) -> Result<Task> {
        if !planning(task.status)
            || task.created != task.updated
            || !store.list_runs(&task.id)?.is_empty()
            || !matches!(
                store.event_page(Some(&task.id), None, None, true, 2)?.as_slice(),
                [event] if event.kind == EventKind::Created
                    && event.detail["lens_task_keys"].as_array().is_some_and(|keys| {
                        matches!(keys.as_slice(), [key] if key.as_str().is_some_and(|key| key.starts_with("draft:")))
                    })
            )
        {
            // An existing task satisfies deduplication, but owner edits and runs
            // must never be overwritten by an automatic retarget.
            return Ok(task);
        }
        task.title = repair.title;
        task.body = repair.body;
        self.touch(&mut task);
        store.update_task(&task)?;
        self.task_event(
            store,
            &task.id,
            EventKind::Edited,
            json!({"title":task.title, "body":task.body, "lens_task_keys":lens_keys}),
        )?;
        Ok(task)
    }

    pub fn edit_task(&self, id: &str, mut edit: TaskEdit) -> Result<Task> {
        let _writer = edit
            .project
            .as_ref()
            .map(|_| self.checkout_writer(id))
            .transpose()?;
        self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            if let Some(size) = &edit.size
                && size != &task.size
            {
                validate_size(size.as_deref())?;
            }
            edit.tags = edit
                .tags
                .map(normalize_tags)
                .transpose()
                .map_err(|reason| refuse(reason, vec![]))?;
            let detail = serde_json::to_value(&edit)?;
            if let Some(value) = edit.title {
                task.title = value;
            }
            if let Some(value) = edit.body {
                task.body = value;
            }
            if let Some(value) = edit.project {
                let from = std::mem::replace(&mut task.project, value);
                if task.status.holds_slot() && task.project != from {
                    let project = self.project_for(&task)?;
                    self.require_project_slot(store, task.project.as_deref(), project.as_ref())?;
                }
            }
            if let Some(value) = edit.priority {
                task.priority = value;
            }
            if let Some(value) = edit.kind {
                task.kind = value;
            }
            if let Some(value) = edit.size {
                task.size = value;
            }
            if let Some(value) = edit.difficulty {
                task.difficulty = value;
            }
            if let Some(value) = edit.tags {
                task.tags = value;
            }
            if let Some(value) = edit.profile {
                task.profile = value;
            }
            if let Some(value) = edit.base {
                task.base = value;
            }
            if let Some(value) = edit.parent {
                task.parent = value;
            }
            if let Some(value) = edit.depends_on {
                task.depends_on = value;
            }
            self.touch(&mut task);
            store.update_task(&task)?;
            self.task_event(store, id, EventKind::Edited, detail)?;
            Ok(task)
        })
    }

    pub fn comment(&self, id: &str, text: &str) -> Result<Task> {
        self.comment_with_attachments(id, text, &[])
    }

    pub fn comment_with_attachments(
        &self,
        id: &str,
        text: &str,
        paths: &[PathBuf],
    ) -> Result<Task> {
        self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            let text = self.message_with_attachments(store, id, text, paths)?;
            if !task.body.is_empty() {
                task.body.push_str("\n\n");
            }
            task.body.push_str(&text);
            self.touch(&mut task);
            store.update_task(&task)?;
            self.task_event(store, id, EventKind::Commented, json!({"text":text}))?;
            Ok(task)
        })
    }

    pub fn move_task(&self, id: &str, status: Status, force: bool) -> Result<Task> {
        let _writer = self.checkout_writer(id)?;
        let move_op = || Op::Move {
            id: id.to_owned(),
            status,
        };
        self.check_force(force, move_op)?;
        let task = self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            let allowed = (planning(task.status) && planning(status))
                || (matches!(task.status, Status::Done | Status::Dropped)
                    && status == Status::Backlog);
            if !allowed && !force {
                return Err(refuse(
                    format!(
                        "cannot move {} to {} without force",
                        task.status.as_str(),
                        status.as_str()
                    ),
                    vec![Next::force(move_op())],
                ));
            }
            let from = task.status;
            self.set_status(store, &mut task, status)?;
            self.task_event(
                store,
                id,
                EventKind::Moved,
                json!({"from":from,"to":status}),
            )?;
            if force {
                let skipped: Vec<&str> = if allowed {
                    Vec::new()
                } else {
                    vec!["status rule"]
                };
                self.task_event(
                    store,
                    id,
                    EventKind::Forced,
                    json!({"operation":"move","from":from,"to":status,"skipped":skipped}),
                )?;
            }
            Ok(task)
        })?;
        self.clean_terminal_pipeline_lock(&task)?;
        Ok(task)
    }

    pub fn drop_task(&self, id: &str) -> Result<Task> {
        let _writer = self.checkout_writer(id)?;
        let task = self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            let from = task.status;
            self.set_status(store, &mut task, Status::Dropped)?;
            self.task_event(store, id, EventKind::Dropped, json!({"from":from}))?;
            Ok(task)
        })?;
        self.clean_terminal_pipeline_lock(&task)?;
        Ok(task)
    }

    pub fn reopen(&self, id: &str) -> Result<Task> {
        let _writer = self.checkout_writer(id)?;
        self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            let from = task.status;
            self.set_status(store, &mut task, Status::Backlog)?;
            self.task_event(store, id, EventKind::Reopened, json!({"from":from}))?;
            Ok(task)
        })
    }

    // Call inside the write transaction, only when acquiring a slot (not when
    // resuming a task that already holds one, even if the limit was lowered).
    pub(crate) fn full_slot_limits(
        &self,
        store: &Store,
        project_name: Option<&str>,
        project: Option<&EffectiveProject>,
    ) -> Result<Vec<&'static str>> {
        let mut limits = Vec::new();
        if store.occupied_slots(None)? >= self.config.limits.running {
            limits.push("limits.running");
        }
        if Self::project_slot_full(store, project_name, project)? {
            limits.push("project.running");
        }
        Ok(limits)
    }

    pub(crate) fn require_dispatch_slot(
        &self,
        store: &Store,
        project_name: Option<&str>,
        project: Option<&EffectiveProject>,
    ) -> Result<()> {
        if let Some(limit) = self.full_slot_limits(store, project_name, project)?.first() {
            return Err(refuse(format!("no free task slot ({limit})"), vec![]));
        }
        Ok(())
    }

    pub(crate) fn require_project_slot(
        &self,
        store: &Store,
        project_name: Option<&str>,
        project: Option<&EffectiveProject>,
    ) -> Result<()> {
        if Self::project_slot_full(store, project_name, project)? {
            return Err(refuse("no free task slot (project.running)", vec![]));
        }
        Ok(())
    }

    fn project_slot_full(
        store: &Store,
        project_name: Option<&str>,
        project: Option<&EffectiveProject>,
    ) -> Result<bool> {
        Ok(match project.and_then(|p| p.running) {
            Some(limit) => store.occupied_slots(project_name)? >= limit,
            None => false,
        })
    }

    fn set_status(&self, store: &Store, task: &mut Task, status: Status) -> Result<()> {
        if status == Status::Ready && task.status != Status::Ready {
            // Refuse before a forced move can stop a live run.
            require_ready_route(&self.config, task, true)?;
        }
        if status.holds_slot() && !task.status.holds_slot() {
            let project = self.project_for(task)?;
            self.require_dispatch_slot(store, task.project.as_deref(), project.as_ref())?;
        }
        if !status.holds_slot()
            && (task.status.holds_slot() || matches!(status, Status::Done | Status::Dropped))
        {
            let reason = if matches!(status, Status::Done | Status::Dropped) {
                "terminal task move"
            } else {
                "task returned to planning"
            };
            for mut run in store.live_runs_for_task(&task.id)? {
                self.end_run(store, &mut run, Outcome::Stopped, true)?;
                store.append_event(&NewEvent {
                    task: Some(task.id.clone()),
                    run: Some(run.id),
                    kind: EventKind::Stopped,
                    actor: self.actor,
                    detail: json!({"reason":reason}),
                })?;
            }
        }
        task.status = status;
        task.blocked = None;
        if status == Status::Blocked {
            let blocked = Blocked {
                reason: "moved to blocked".to_owned(),
                detail: None,
                next: vec![Next::force(Op::Move {
                    id: task.id.clone(),
                    status: Status::Backlog,
                })],
            };
            // A manual block is the same required action as any other: Needs Me and the
            // Inbox read it from its own `blocked` event.
            let event = store.append_event(&NewEvent {
                task: Some(task.id.clone()),
                run: None,
                kind: EventKind::Blocked,
                actor: self.actor,
                detail: serde_json::to_value(&blocked).context("encode blocked event")?,
            })?;
            store.open_question(task, None, event.seq, &blocked, self.actor, None)?;
            task.blocked = Some(blocked);
        }
        self.touch(task);
        store.update_task(task)
    }

    fn touch(&self, task: &mut Task) {
        task.updated = Timestamp::now();
        if self.actor == Actor::Owner {
            task.round = 0;
        }
    }

    fn task_event(
        &self,
        store: &Store,
        id: &str,
        kind: EventKind,
        detail: serde_json::Value,
    ) -> Result<()> {
        self.event(store, Some(id), None, kind, self.actor, detail)
    }

    pub(crate) fn event(
        &self,
        store: &Store,
        task: Option<&str>,
        run: Option<&str>,
        kind: EventKind,
        actor: Actor,
        detail: serde_json::Value,
    ) -> Result<()> {
        store.append_event(&NewEvent {
            task: task.map(str::to_owned),
            run: run.map(str::to_owned),
            kind,
            actor,
            detail,
        })?;
        Ok(())
    }

    pub(crate) fn check_force(&self, force: bool, op: impl FnOnce() -> Op) -> Result<()> {
        if force && self.actor == Actor::Auto {
            return Err(refuse("auto never forces", vec![Next::force(op())]));
        }
        Ok(())
    }

    pub(crate) fn end_run(
        &self,
        store: &Store,
        run: &mut Run,
        outcome: Outcome,
        stop: bool,
    ) -> Result<()> {
        #[cfg(target_os = "linux")]
        self.revoke_checkout_pin(store, run)?;
        if stop && let Some(session) = &run.session {
            self.session_runner()
                .stop(session)
                .with_context(|| format!("stop session {}:{}", run.task, run.id))?;
        }
        run.ended = Some(Timestamp::now());
        run.outcome = Some(outcome);
        run.quiet_since = None;
        store.update_run(run)
    }

    pub(crate) fn block_in(
        &self,
        store: &Store,
        task: &mut Task,
        run: Option<&str>,
        blocked: Blocked,
        actor: Actor,
    ) -> Result<()> {
        self.block_in_bound(store, task, run, blocked, actor, None)
    }

    /// `block_in` for a block a host's question card holds (`card`), which only that card
    /// answers. The same block on the same card is not recorded twice.
    pub(crate) fn block_in_bound(
        &self,
        store: &Store,
        task: &mut Task,
        run: Option<&str>,
        mut blocked: Blocked,
        actor: Actor,
        card: Option<corral_types::inbox::InboxCard>,
    ) -> Result<()> {
        if task.blocked.as_ref().map(unbound) == Some(unbound(&blocked))
            && store.last_card(&task.id)? == card
        {
            return Ok(());
        }
        // A host that has not yet caught up with its card's confirmed answer still shows it.
        if let Some(card) = &card
            && store.answered_card(card)?
        {
            return Ok(());
        }
        let mut detail = serde_json::to_value(&blocked).context("encode blocked event")?;
        if matches!(
            blocked.reason.as_str(),
            crate::pipeline::GATE_FAILED | crate::pipeline::PIPELINE_FAILED
        ) {
            // Pin the submission whose review was interrupted, not the last head
            // ever submitted by a worker that may already be back in rework.
            let sha: Option<String> = match task.status {
                Status::Review => store.connection.query_row(
                    "SELECT (SELECT json_extract(detail,'$.sha') FROM events WHERE task=?1 AND kind='done' ORDER BY seq DESC LIMIT 1)",
                    [&task.id], |row| row.get(0),
                ).context("read interrupted submission")?,
                Status::Blocked => store.interrupted_submission(&task.id)?,
                _ => None,
            };
            if let Some(sha) = sha {
                detail["interrupted_submission"] = json!(sha);
            }
        }
        let event = store.append_event(&NewEvent {
            task: Some(task.id.clone()),
            run: run.map(str::to_owned),
            kind: EventKind::Blocked,
            actor,
            detail,
        })?;
        set_lifecycle(task, Status::Blocked);
        // A reply offered by this block answers this block only: once it is answered or
        // replaced, the engine refuses that reply before sending anything.
        for next in &mut blocked.next {
            if let Op::Reply { id, block, .. } = &mut next.op
                && *id == task.id
            {
                *block = Some(event.seq);
            }
        }
        store.open_question(task, run, event.seq, &blocked, actor, card)?;
        task.blocked = Some(blocked);
        store.update_task(task)
    }
}

impl Store {
    // Missing on legacy blocks: require resubmission rather than inferring Review.
    pub(crate) fn interrupted_submission(&self, id: &str) -> Result<Option<String>> {
        self.connection.query_row(
            "SELECT (SELECT json_extract(detail,'$.interrupted_submission') FROM events WHERE task=?1 AND kind='blocked' ORDER BY seq DESC LIMIT 1)",
            [id], |row| row.get(0),
        ).context("read blocked review candidate")
    }
}

/// A block as its reason, words and steps, apart from the block its replies are bound to.
fn unbound(blocked: &Blocked) -> Blocked {
    let mut blocked = blocked.clone();
    for next in &mut blocked.next {
        if let Op::Reply { block, .. } = &mut next.op {
            *block = None;
        }
    }
    blocked
}

pub(crate) fn set_lifecycle(task: &mut Task, status: Status) {
    task.status = status;
    task.blocked = None;
    task.attention = None;
    task.updated = Timestamp::now();
}

pub(crate) fn next_reply(id: &str) -> Next {
    Next::run(Op::Reply {
        id: id.to_owned(),
        text: String::new(),
        block: None,
    })
}

pub(crate) fn next_retry(id: &str) -> Next {
    Next::run(Op::Retry {
        id: id.to_owned(),
        profile: None,
        fresh: false,
        note: None,
    })
}

pub(crate) fn next_review(id: &str) -> Next {
    Next::run(Op::Review {
        id: id.to_owned(),
        profile: None,
    })
}

pub(crate) fn next_changes(id: &str) -> Next {
    Next::run(Op::Changes {
        id: id.to_owned(),
        text: String::new(),
    })
}

pub(crate) fn next_force_approve(id: &str) -> Next {
    Next::force(Op::Approve {
        id: id.to_owned(),
        onto: None,
    })
}

fn validate_size(size: Option<&str>) -> Result<()> {
    if let Some(size) = size
        && !TASK_SIZES.contains(&size)
    {
        return Err(refuse(
            format!("unknown size {size:?} ({})", TASK_SIZES.join(", ")),
            vec![],
        ));
    }
    Ok(())
}

fn planning(status: Status) -> bool {
    matches!(status, Status::Idea | Status::Backlog | Status::Ready)
}

/// Call only on entry to Ready. Unlike dispatch, admission cannot use a one-run
/// override, and unfiled tasks have no ID to edit.
pub(crate) fn require_ready_route(config: &Config, task: &Task, persisted: bool) -> Result<()> {
    if config.routing_labels.is_none() {
        return Ok(());
    }
    config
        .resolve_worker_route(task, None)
        .map(|_| ())
        .map_err(|error| {
            let refusal = as_refusal(&error);
            let reason = refusal.map_or_else(
                || format!("check routing configuration in .corral-next/corral.toml: {error:#}"),
                |refusal| refusal.reason.clone(),
            );
            let mut next = Vec::new();
            if persisted {
                if let Some(refusal) = refusal {
                    next.extend(
                        refusal
                            .next
                            .iter()
                            .filter(|next| matches!(next.op, Op::Edit { .. }))
                            .cloned(),
                    );
                }
                if next.is_empty() {
                    next.extend(config.profiles.keys().map(|profile| {
                        Next::run(Op::Edit {
                            id: task.id.clone(),
                            edit: TaskEdit {
                                profile: Some(Some(profile.clone())),
                                ..TaskEdit::default()
                            },
                        })
                    }));
                }
            }
            refuse(format!("cannot enter Ready: {reason}"), next)
        })
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
