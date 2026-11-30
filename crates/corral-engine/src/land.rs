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
    takeover::{is_checkout_reserved, try_landing_branch_writer},
    tasks::{next_retry, set_lifecycle},
};

mod progress;

const APPROVE_FAILED: &str = "approve failed";

#[derive(Debug)]
struct LandingChanged(String);

impl std::fmt::Display for LandingChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "landing needs revalidation: {}", self.0)
    }
}

impl std::error::Error for LandingChanged {}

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
        let mut worker = self.last_worker(&self.store, &task)?;
        let checkout = Checkout::from_run(&worker)?;
        // The task's worktree is the isolated preparation directory. Retain its
        // lease, but do not own the target checkout or the repository landing lock.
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
        let _source_branch = try_landing_branch_writer(&checkout.repo, &checkout.branch)?
            .ok_or_else(|| {
                refuse(
                    "another landing owns the source branch",
                    vec![Next::run(approve_op(id, onto))],
                )
            })?;
        self.require_previous_gate_closed(id)?;
        let approval = self.store.approval_identity(&task)?;
        let original = corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())
            .context("read landing input SHA")?;
        if actor == Actor::Auto
            && approval
                .candidate
                .as_ref()
                .is_some_and(|sha| *sha != original)
        {
            return Err(changed_approved_candidate());
        }
        if force {
            // A stopped attempt is not an ordinary test failure that can be
            // waived. Explicitly run a new gate instead of reusing its result.
            self.check_unattended_gate(&worker, &original)?;
            if let Some(check) = self.store.latest_check(id, CheckKind::Gate, &original)? {
                self.check_reused_gate(&check)?;
            }
        }
        let verify_admission = |store: &Store, current: &Task, expected: &Run| -> Result<()> {
            let run = self.last_worker(store, current)?;
            anyhow::ensure!(
                run.id == expected.id
                    && run.worktree == expected.worktree
                    && run.branch == expected.branch
                    && run.base == expected.base
                    && run.base_sha == expected.base_sha
                    && run.head_sha == expected.head_sha
                    && run.ended == expected.ended
                    && run.outcome == expected.outcome,
                LandingChanged("the worker run or its checkout changed before landing".into())
            );
            anyhow::ensure!(
                current.status == task.status
                    && current.blocked == task.blocked
                    && current.project == task.project
                    && current.round == task.round
                    && store.approval_identity(current)? == approval,
                LandingChanged("the submission or review approval changed before landing".into())
            );
            Ok(())
        };
        let mut effects_started = false;
        let mut wait_ms = None;
        let result = (|| -> Result<()> {
            let target_ref = format!("refs/heads/{target}");
            let target_sha = corral_git::rev_sha(&checkout.repo, &target_ref)
                .context("read landing target SHA")?;
            self.landing_phase(&worker, actor, json!({
                "phase":"validating", "target":target, "target_sha":target_sha, "source":original,
                "pid":std::process::id(),
            }))?;
            if !checkout.path.is_dir() {
                effects_started = true;
                corral_git::worktree_add(
                    &checkout.repo,
                    &checkout.path,
                    &checkout.branch,
                    &target_sha,
                )
                .context("recreate landing worktree")?;
            }
            checkout.verify_branch()?;
            let source_sha = if target == checkout.base {
                checkout.merge_base_at(&target_sha, &original)?
            } else {
                checkout.merge_base_at(&checkout.base_ref(), &original)?
            };
            anyhow::ensure!(
                corral_git::rev_sha(&checkout.path, "HEAD")? == original,
                LandingChanged("task branch changed before rebase".into())
            );
            effects_started = true;
            let mut notes = None;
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
                    notes = Some(format!(
                        "rebase onto {target} and resolve conflicts\n\n{message}"
                    ));
                }
            }
            let head = corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())
                .context("read rebased branch HEAD")?;
            let mut proof = self.store.latest_check(id, CheckKind::Gate, &head)?;
            if notes.is_none() {
                let gate_can_be_reused = match self.check_unattended_gate(&worker, &head) {
                    // An explicit non-forced approval may run a fresh gate, but an
                    // older green check must not mask a later interrupted attempt.
                    Err(error) if !force && actor != Actor::Auto && error.is::<GateStopped>() => {
                        false
                    }
                    result => {
                        result?;
                        true
                    }
                };
                if (force || actor == Actor::Auto)
                    && let Some(check) = &proof
                {
                    self.check_reused_gate(check)?;
                }
                let project = self.project_for(&task)?;
                if let Some(project) = project.as_ref().filter(|project| !project.gate.is_empty()) {
                    let green = gate_can_be_reused
                        && if let Some(check) = &proof {
                            check.result == CheckResult::Pass
                                && self
                                    .store
                                    .gate_landing_base(check)?
                                    .is_none_or(|base| base == target_sha)
                        } else {
                            false
                        };
                    if !green {
                        if force {
                            skipped.push("gate");
                        } else {
                            let check = self.run_gate_for_target(
                                &worker,
                                task.round,
                                Some(project),
                                actor,
                                &mut effects_started,
                                Some(&target_sha),
                            )?;
                            anyhow::ensure!(
                                check.key == head,
                                LandingChanged(
                                    "checkout HEAD changed before the landing gate".into()
                                )
                            );
                            if check.result == CheckResult::Fail {
                                notes = Some(gate_notes(&check));
                            }
                            proof = Some(check);
                        }
                    }
                }
            }
            let (lock, waited) = self.lock_landing_update(
                &worker,
                &checkout.repo,
                target,
                &target_sha,
                &head,
                actor,
            )?;
            wait_ms = waited;
            let mut lock = Some(lock);
            self.store.transaction(|store| {
                let mut task = store.require_task(id)?;
                check_queued_repair(store, id, onto, force, &mut skipped)?;
                if !force && !reviewable(&task) {
                    return Err(refuse(
                        "task left Review before landing",
                        vec![next_done(id), next_force()],
                    ));
                }
                verify_admission(store, &task, &worker)?;
                require_landing_target(&checkout, target, &target_sha)?;
                checkout.verify_branch()?;
                anyhow::ensure!(corral_git::rev_sha(&checkout.repo, &checkout.branch_ref())? == head,
                    LandingChanged("the task branch changed after validation".into()));
                anyhow::ensure!(store.latest_check(id, CheckKind::Gate, &head)? == proof,
                    LandingChanged("the candidate gate changed after validation".into()));
                if notes.is_some() {
                    return Ok(());
                }
                let target_branch = try_landing_branch_writer(&checkout.repo, target)?
                    .ok_or_else(|| LandingChanged(format!("another landing owns target {target:?}")))?;
                if let Err(error) = corral_git::fast_forward_exact_guarded(
                    &checkout.repo, target, &target_sha, &head,
                    |path| self.landing_checkout_writer(&checkout.repo, path),
                ) {
                    require_landing_target(&checkout, target, &target_sha)?;
                    return Err(error).context("fast-forward landing target");
                }
                // The source ref remains leased until after retirement. Another
                // board cannot land onto it when its worktree becomes unchecked.
                drop((target_branch, lock.take()));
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
                    json!({"sha":worker.head_sha,"base":target,"project":task.project,"wait_ms":wait_ms}),
                )?;
                self.record_forced_approve(store, &task, &worker.id, force, &skipped, actor)
            })?;
            drop(lock);
            if let Some(notes) = notes {
                self.launch_transaction(id, |store, pending| {
                    let mut current = store.require_task(id)?;
                    verify_admission(store, &current, &worker)?;
                    // A failed landing must not replace feedback already waiting to run.
                    if store.has_queued_repair(id)? {
                        return Err(queued_repair_refusal(id, onto));
                    }
                    require_landing_target(&checkout, target, &target_sha)?;
                    self.send_back_in(
                        store,
                        pending,
                        &mut current,
                        &notes,
                        SendBack::Automatic { onto },
                    )?;
                    self.record_forced_approve(store, &current, &worker.id, force, &skipped, actor)
                })?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            if (!effects_started && !error.is::<LandingChanged>()) || is_checkout_reserved(&error) {
                return Err(error);
            }
            let recorded = self.store.transaction(|store| {
                let mut current = store.require_task(id)?;
                if error.is::<LandingChanged>() {
                    self.event(store, Some(id), Some(&worker.id), EventKind::Landing, actor,
                        json!({"phase":"needs_revalidation", "target":target, "wait_ms":wait_ms, "reason":error.to_string()}))?;
                }
                if !current.status.holds_slot()
                    || current.status != task.status
                    || current.blocked != task.blocked
                    || current.project != task.project
                    || current.round != task.round
                    || self.last_worker(store, &current)?.id != worker.id
                    || store.approval_identity(&current)? != approval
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
                        next: if error.is::<GateStopped>() || error.is::<LandingChanged>() {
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

fn require_landing_target(checkout: &Checkout, target: &str, expected: &str) -> Result<()> {
    let current = if corral_git::local_branch_exists(&checkout.repo, target)? {
        Some(corral_git::rev_sha(
            &checkout.repo,
            &format!("refs/heads/{target}"),
        )?)
    } else {
        None
    };
    anyhow::ensure!(
        current.as_deref() == Some(expected),
        LandingChanged(format!(
            "target {target:?} moved from {expected} to {}",
            current.as_deref().unwrap_or("a missing branch")
        ))
    );
    Ok(())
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
