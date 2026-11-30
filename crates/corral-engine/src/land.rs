use anyhow::{Context, Result};
use serde_json::json;

use crate::{
    Actor, CheckKind, CheckResult, Engine, Next, Op, Outcome, Run, Runner, Status, Store, Task,
    checkout::Checkout,
    events::EventKind,
    gate_attempts::GateStopped,
    pipeline::OperationFailure,
    refuse,
    review::{SendBack, gate_notes, next_done},
    review_verdict::changed_approved_candidate,
    tasks::{next_retry, set_lifecycle},
};

const APPROVE_FAILED: &str = "approve failed";

fn reviewable(task: &Task) -> bool {
    task.status == Status::Review
        || task
            .blocked
            .as_ref()
            .is_some_and(|blocked| blocked.reason == APPROVE_FAILED)
}

impl Engine {
    pub fn approve(&self, id: &str, onto: Option<&str>, force: bool) -> Result<Run> {
        // A same-task pipeline gate may still be finishing after Done replied.
        // Wait for it before checking the checkout fence in approve_as.
        self.with_pipeline_lock(id, || self.approve_as(id, onto, force, self.actor))
    }

    pub(crate) fn approve_as(
        &self,
        id: &str,
        onto: Option<&str>,
        force: bool,
        actor: Actor,
    ) -> Result<Run> {
        let _writer = self.checkout_writer(id)?;
        self.check_force(force, || approve_op(id, onto))?;
        let task = self.store.require_task(id)?;
        let worker = self.last_worker(&self.store, &task)?;
        let landing_repo = Checkout::from_run(&worker)?.repo;
        let lock =
            corral_git::landing_lock(&landing_repo).context("acquire repository landing lock")?;
        #[cfg(target_os = "linux")]
        crate::gate_fences::require_held_closed(&lock)?;
        let _lock = corral_git::CommandLease::hold(lock);
        let task = self.store.require_task(id)?;
        let mut worker = self.last_worker(&self.store, &task)?;
        let checkout = Checkout::from_run(&worker)?;
        if checkout.repo != landing_repo {
            return Err(refuse(
                "the task repository changed while waiting to land; retry approval",
                vec![Next {
                    op: approve_op(id, onto),
                    force,
                }],
            ));
        }
        let _source = self.checkout_repo_writer(&checkout.repo, id)?;
        let target = onto.unwrap_or(&checkout.base);
        let reason = if target == checkout.branch {
            Some(format!(
                "cannot land a task branch onto itself ({target:?})"
            ))
        } else if !corral_git::local_branch_exists(&checkout.repo, target)
            .context("check landing target branch")?
        {
            Some(format!("landing target branch {target:?} does not exist"))
        } else {
            None
        };
        if let Some(reason) = reason {
            let next = corral_git::local_branches(&checkout.repo)?
                .into_iter()
                .filter(|branch| branch != &checkout.branch)
                .map(|branch| Next {
                    op: approve_op(id, Some(&branch)),
                    force,
                })
                .collect();
            return Err(refuse(reason, next));
        }
        let next_force = || Next::force(approve_op(id, onto));
        let mut skipped = Vec::new();
        if !check_queued_repair(&self.store, id, onto, force, &mut skipped)? && !reviewable(&task) {
            if !force {
                let next = if matches!(task.status, Status::Running | Status::Blocked) {
                    next_done(id)
                } else {
                    next_retry(id)
                };
                return Err(refuse(
                    "approve requires a task in Review",
                    vec![next, next_force()],
                ));
            }
            skipped.push("status rule");
        }
        if !checkout.branch_exists()? {
            return Err(refuse(
                "cannot land a missing task branch, even with --force",
                vec![next_retry(id)],
            ));
        }
        let _target_writer = self.landing_target_writer(&checkout.repo, target)?;
        self.require_previous_gate_closed(id)?;
        if force {
            // A stopped attempt is not an ordinary test failure that can be
            // waived. Explicitly run a new gate instead of reusing its result.
            let head = corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())
                .context("read candidate before forced landing")?;
            self.check_unattended_gate(&worker, &head)?;
            if let Some(check) = self.store.latest_check(id, CheckKind::Gate, &head)? {
                self.check_reused_gate(&check)?;
            }
        }
        let mut effects_started = false;
        let result = (|| -> Result<()> {
            let target_ref = format!("refs/heads/{target}");
            if !checkout.path.is_dir() {
                effects_started = true;
                corral_git::worktree_add(
                    &checkout.repo,
                    &checkout.path,
                    &checkout.branch,
                    &target_ref,
                )
                .context("recreate landing worktree")?;
            }
            checkout.verify_branch()?;
            let target_sha = corral_git::rev_sha(&checkout.repo, &target_ref)
                .context("read landing target SHA")?;
            let source_sha = checkout.merge_base()?;
            if actor == Actor::Auto
                && let Some(approved) = self.store.bound_approval_sha(&task)?
                && corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())
                    .context("verify automatically approved candidate before rebase")?
                    != approved
            {
                return Err(changed_approved_candidate());
            }
            effects_started = true;
            match corral_git::rebase_onto(&checkout.path, &source_sha, &target_sha)
                .context("rebase landing worktree")?
            {
                corral_git::RebaseOutcome::Rebased => {
                    if worker.base_sha != target_sha {
                        // Keep the actual fork even if the subsequent gate or merge refuses.
                        self.store.transaction(|store| {
                            let mut current = store
                                .get_run(id, &worker.id)?
                                .context("landing worker run disappeared")?;
                            current.base_sha.clone_from(&target_sha);
                            store.update_run(&current)
                        })?;
                        worker.base_sha.clone_from(&target_sha);
                    }
                }
                corral_git::RebaseOutcome::Conflict { message, .. } => {
                    return self.landing_send_back(
                        &worker,
                        onto,
                        &format!("rebase onto {target} and resolve conflicts\n\n{message}"),
                        force,
                        &skipped,
                        actor,
                    );
                }
            }
            let head = corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())
                .context("read rebased branch HEAD")?;
            let gate_can_be_reused = match self.check_unattended_gate(&worker, &head) {
                // An explicit non-forced approval may run a fresh gate, but an
                // older green check must not mask a later interrupted attempt.
                Err(error) if !force && actor != Actor::Auto && error.is::<GateStopped>() => false,
                result => {
                    result?;
                    true
                }
            };
            let prior = self.store.latest_check(id, CheckKind::Gate, &head)?;
            if (force || actor == Actor::Auto)
                && let Some(check) = &prior
            {
                self.check_reused_gate(check)?;
            }
            let project = self.project_for(&task)?;
            if let Some(project) = project.as_ref().filter(|project| !project.gate.is_empty()) {
                let green = gate_can_be_reused
                    && prior.is_some_and(|check| check.result == CheckResult::Pass);
                if !green {
                    if force {
                        skipped.push("gate");
                    } else {
                        let check = self.run_gate(
                            &worker,
                            task.round,
                            Some(project),
                            actor,
                            &mut effects_started,
                        )?;
                        anyhow::ensure!(
                            check.key == head,
                            "checkout HEAD changed before the landing gate"
                        );
                        if check.result == CheckResult::Fail {
                            return self.landing_send_back(
                                &worker,
                                onto,
                                &gate_notes(&check),
                                false,
                                &skipped,
                                actor,
                            );
                        }
                    }
                }
            }
            let current_base = corral_git::rev_sha(&checkout.repo, &target_ref)
                .context("read landing target before fast-forward")?;
            let current_branch = corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())
                .context("read branch before fast-forward")?;
            anyhow::ensure!(
                head == current_branch
                    && current_base == target_sha
                    && corral_git::is_ancestor(&checkout.repo, &current_base, &head)
                        .context("check that rebased HEAD still contains the base")?,
                "base or task branch changed during landing; run approve again"
            );
            self.store.transaction(|store| {
                let mut task = store.require_task(id)?;
                check_queued_repair(store, id, onto, force, &mut skipped)?;
                if !force && !reviewable(&task) {
                    return Err(refuse(
                        "task left Review before landing",
                        vec![next_done(id), next_force()],
                    ));
                }
                if self.last_worker(store, &task)?.id != worker.id {
                    return Err(refuse(
                        "the task acquired a different worker run before landing",
                        vec![next_done(id), next_force()],
                    ));
                }
                corral_git::fast_forward_in_worktree_guarded(
                    &checkout.repo,
                    &checkout.branch,
                    target,
                    |path| self.landing_checkout_writer(&checkout.repo, path),
                )
                .context("fast-forward landing target")?;
                self.stop_landing_sessions(store, id, &worker.id, actor)?;
                corral_git::worktree_remove(&checkout.repo, &checkout.path, true)
                    .context("remove landed task worktree")?;
                checkout
                    .delete_branch()
                    .context("delete landed task branch")?;
                worker.head_sha = Some(head);
                self.end_run(store, &mut worker, Outcome::Landed, false)?;
                set_lifecycle(&mut task, Status::Done);
                if actor == Actor::Owner {
                    task.round = 0;
                }
                store.update_task(&task)?;
                self.event(
                    store,
                    Some(id),
                    Some(&worker.id),
                    EventKind::Landed,
                    actor,
                    json!({"sha":worker.head_sha,"base":target,"project":task.project}),
                )?;
                self.record_forced_approve(store, &task, &worker.id, force, &skipped, actor)
            })
        })();
        if let Err(error) = result {
            if !effects_started {
                return Err(error);
            }
            let recorded = self.store.transaction(|store| {
                let mut current = store.require_task(id)?;
                if !current.status.holds_slot()
                    || current.status != task.status
                    || self.last_worker(store, &current)?.id != worker.id
                {
                    return Ok(false);
                }
                // Blocking would leave Review and delete the queued feedback.
                if store.has_queued_repair(id)? {
                    if force {
                        self.record_forced_approve(
                            store, &current, &worker.id, force, &skipped, actor,
                        )?;
                    }
                    return Ok(false);
                }
                self.record_operation_failure(
                    store,
                    &mut current,
                    Some(&worker.id),
                    OperationFailure {
                        operation: "approve",
                        reason: APPROVE_FAILED,
                        error: &error,
                        next: if error.is::<GateStopped>() {
                            vec![Next::run(approve_op(id, onto))]
                        } else {
                            vec![Next::run(approve_op(id, onto)), next_force()]
                        },
                    },
                    actor,
                )?;
                self.record_forced_approve(store, &current, &worker.id, force, &skipped, actor)?;
                Ok(true)
            })?;
            if !recorded || error.is::<GateStopped>() {
                return Err(error);
            }
        }
        Ok(worker)
    }

    fn stop_landing_sessions(
        &self,
        store: &Store,
        task: &str,
        landing: &str,
        actor: Actor,
    ) -> Result<()> {
        for mut run in store.live_runs_for_task(task)? {
            let stop = self.live_session(&run)?.is_some();
            if landing == run.id {
                if stop && let Some(session) = &run.session {
                    self.session_runner()
                        .stop(session)
                        .context("stop landed worker session")?;
                }
            } else {
                self.end_run(store, &mut run, Outcome::Stopped, stop)?;
            }
            if stop {
                self.event(
                    store,
                    Some(task),
                    Some(&run.id),
                    EventKind::Stopped,
                    actor,
                    json!({"reason":"landing"}),
                )?;
            }
        }
        Ok(())
    }

    fn landing_send_back(
        &self,
        worker: &Run,
        onto: Option<&str>,
        notes: &str,
        force: bool,
        skipped: &[&str],
        actor: Actor,
    ) -> Result<()> {
        self.launch_transaction(&worker.task, |store, pending| {
            let mut task = store.require_task(&worker.task)?;
            // A failed landing must not replace feedback already waiting to run.
            if store.has_queued_repair(&worker.task)? {
                return Err(queued_repair_refusal(&worker.task, onto));
            }
            if force || reviewable(&task) {
                self.send_back_in(
                    store,
                    pending,
                    &mut task,
                    notes,
                    SendBack::Automatic { onto },
                )?;
                self.record_forced_approve(store, &task, &worker.id, force, skipped, actor)?;
            }
            Ok(())
        })
    }

    fn record_forced_approve(
        &self,
        store: &Store,
        task: &Task,
        run: &str,
        force: bool,
        skipped: &[&str],
        actor: Actor,
    ) -> Result<()> {
        if force {
            self.event(
                store,
                Some(&task.id),
                Some(run),
                EventKind::Forced,
                actor,
                json!({"operation":"approve","skipped":skipped}),
            )?;
        }
        Ok(())
    }
}

fn check_queued_repair(
    store: &Store,
    id: &str,
    onto: Option<&str>,
    force: bool,
    skipped: &mut Vec<&str>,
) -> Result<bool> {
    let queued = store.has_queued_repair(id)?;
    if queued {
        if !force {
            return Err(queued_repair_refusal(id, onto));
        }
        if !skipped.contains(&"queued repair") {
            skipped.push("queued repair");
        }
    }
    Ok(queued)
}

fn queued_repair_refusal(id: &str, onto: Option<&str>) -> anyhow::Error {
    refuse(
        "a legacy queued repair is awaiting processing",
        vec![Next::force(approve_op(id, onto))],
    )
}

fn approve_op(id: &str, onto: Option<&str>) -> Op {
    Op::Approve {
        id: id.to_owned(),
        onto: onto.map(str::to_owned),
    }
}
