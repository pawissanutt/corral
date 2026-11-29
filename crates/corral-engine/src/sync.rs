use std::fs::OpenOptions;

use anyhow::{Context, Result};
use jiff::Timestamp;
use serde_json::json;

use crate::{
    Actor, Blocked, Engine, Op, Outcome, Role, Run, SessionRef, SessionStatus, Status, Store, Task,
    as_refusal,
    dispatch::DispatchAcp,
    events::EventKind,
    review::worker_blocked,
    runner::{acp, pi::Activity},
    store::TaskFilter,
    tasks::{next_force_approve, next_retry, set_lifecycle},
};

mod acp_worker;
mod attention;
pub(crate) mod episodes;
mod reminder;
#[cfg(test)]
mod tests;

struct Observation {
    status: Option<SessionStatus>,
    paused: Option<bool>,
    activity: Option<Activity>,
}

#[derive(Default)]
struct RunAttention {
    reason: Option<attention::Reason>,
    obligation: Option<attention::BoardObligation>,
}

impl Engine {
    pub fn sync(&self) -> Result<()> {
        for run in self.store.live_runs(None)? {
            if matches!(run.session, Some(SessionRef::Acp { .. }))
                && let Err(error) = self.recover_acp_initial(&run)
            {
                self.sync_error(&run.task, Some(&run.id), "ACP initial delivery", &error)?;
            }
            if let Err(error) = self.reconcile_observation(&run) {
                self.sync_error(&run.task, Some(&run.id), "session reconciliation", &error)?;
            }
        }
        // Resume legacy queued repairs before admitting new work.
        for id in self.store.queued_repairs()? {
            let _ = self.advance(&id);
        }
        let mut occupied = self.store.occupied_slots(None)?;
        for task in self.store.list_tasks(&TaskFilter {
            statuses: vec![Status::Ready],
            ..TaskFilter::default()
        })? {
            if occupied >= self.config.limits.running {
                break;
            }
            let Some(project) = self.project_for(&task)? else {
                continue;
            };
            if !project.auto_dispatch {
                continue;
            }
            // Existing Ready tasks can become ineligible after a policy or metadata
            // change. Readback shows the refusal; don't attempt a launch every poll.
            // dispatch_as checks again under the writer transaction before launch.
            if self.config.routing_labels.is_some()
                && self.config.resolve_worker_route(&task, None).is_err()
            {
                continue;
            }
            match self.dispatch_as(
                &task.id,
                None,
                None,
                false,
                Actor::Auto,
                DispatchAcp {
                    enabled: true,
                    mode: None,
                },
            ) {
                Ok(_) => occupied += 1,
                Err(error) if as_refusal(&error).is_none() => {
                    self.sync_error(&task.id, None, "automatic dispatch", &error)?;
                }
                Err(_) => {}
            }
        }
        for task in self.store.list_tasks(&TaskFilter {
            statuses: vec![Status::Review],
            ..TaskFilter::default()
        })? {
            // advance records any error and always tries the lock without waiting.
            let _ = self.advance(&task.id);
        }
        Ok(())
    }

    pub(crate) fn reconcile(&self, observed: &Run) -> Result<()> {
        if let Some(failure) = self.reconcile_observation(observed)? {
            anyhow::bail!(
                "read session {}:{}: {}",
                observed.task,
                observed.id,
                failure.reason()
            );
        }
        Ok(())
    }

    // Polling records transport failures as episodes. Explicit relaunch callers
    // still receive a failure, rather than treating an unreadable session as gone.
    fn reconcile_observation(&self, observed: &Run) -> Result<Option<episodes::Failure>> {
        // Serialize sampling through commit across CLI sync, daemon sync and
        // relaunch. An older observation must not win by committing last.
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.state_dir.join("locks/reconcile"))
            .context("open reconciliation lock")?;
        lock.lock().context("lock session reconciliation")?;
        // A send-back, re-review request or verdict may commit while we're
        // outside the store reading the socket. Don't use that snapshot for
        // the new obligation, even if the run/session/round were reused.
        let seq = self.store.task_event_seq(&observed.task)?;
        let state = match &observed.session {
            Some(session @ SessionRef::Pi { .. }) => self
                .session_runner()
                .observe_activity(session)
                .map(|(status, paused, activity)| (Some(status), paused, activity)),
            Some(SessionRef::Acp { .. }) => {
                acp::observe_run(observed).map(|status| (Some(status), None, None))
            }
            Some(session) => self
                .runner
                .reconciliation_status(session)
                .map(|status| (status, None, None)),
            None => Ok((Some(SessionStatus::Gone), None, None)),
        };
        let (sample, failure) = match state {
            Ok((status, paused, activity)) => (
                Observation {
                    status,
                    paused,
                    activity,
                },
                None,
            ),
            Err(error) => (
                Observation {
                    status: None,
                    paused: None,
                    activity: None,
                },
                Some(
                    if matches!(observed.session, Some(SessionRef::Acp { .. })) {
                        episodes::Failure::from_acp_error(&error)
                    } else {
                        episodes::Failure::from_error(&error)
                    },
                ),
            ),
        };
        self.reconcile_sample(observed, seq, sample, failure.as_ref(), Timestamp::now())?;
        Ok(failure)
    }

    fn reconcile_sample(
        &self,
        observed: &Run,
        seq: i64,
        sample: Observation,
        failure: Option<&episodes::Failure>,
        now: Timestamp,
    ) -> Result<()> {
        let reminder = self.store.transaction(|store| {
            let Some(mut run) = store.get_run(&observed.task, &observed.id)? else {
                return Ok(None);
            };
            if run.ended.is_some()
                || run.session != observed.session
                || store.task_event_seq(&run.task)? != seq
            {
                return Ok(None);
            }
            // Every live run is sampled, even if a newer run owns its role's
            // lifecycle. Attribute any incident to the exact sampled run only.
            if let Some(failure) = failure {
                store.record_observation_failure(&run, failure, now)?;
            } else if sample.status == Some(SessionStatus::Gone)
                || (sample.status.is_some()
                    && (!matches!(run.session, Some(SessionRef::Pi { .. }))
                        || sample.paused.is_some()))
            {
                // Unknown status and Pi's fallback presentation are not evidence
                // that the failed observation channel is working again.
                store.recover_observation_episode(&run, now)?;
            }
            if store
                .latest_run(&run.task, run.role)?
                .is_none_or(|latest| latest.id != run.id)
            {
                return Ok(None);
            }
            // ACP activity is never a verdict or release of the checkout.
            if matches!(run.session, Some(SessionRef::Acp { .. })) {
                self.reconcile_acp_worker(
                    store,
                    &run,
                    failure.is_some() || sample.status == Some(SessionStatus::Gone),
                )?;
                return Ok(None);
            }
            let mut task = store.require_task(&run.task)?;
            let review_requested = run.role == Role::Reviewer
                && task.status == Status::Review
                && store.has_review_request_since_done(&task.id, &run.id, task.round)?
                && !store.has_verdict_since_done(&task.id, task.round)?;
            let RunAttention { reason, obligation } = self.reconcile_attention(
                store,
                &mut run,
                &mut task,
                review_requested,
                &sample,
                now,
            )?;
            let Some(status) = sample.status else {
                return Ok(None);
            };
            if run.role == Role::Reviewer {
                if status == SessionStatus::Gone {
                    let waiting = review_requested;
                    let outcome = if !waiting && run.head_sha.is_some() {
                        Outcome::Done
                    } else {
                        Outcome::Failed
                    };
                    self.end_run(store, &mut run, outcome, false)?;
                    if waiting {
                        let next = vec![
                            crate::Next::run(Op::Review {
                                id: task.id.clone(),
                                profile: Some(run.profile.clone()),
                            }),
                            next_force_approve(&task.id),
                        ];
                        self.block_in(
                            store,
                            &mut task,
                            Some(&run.id),
                            Blocked {
                                reason: crate::session_recovery::LOST_REVIEWER.into(),
                                detail: None,
                                next,
                            },
                            Actor::Auto,
                        )?;
                    }
                }
                return Ok(None);
            }
            let waiting_for_reply = task
                .blocked
                .as_ref()
                .and_then(|b| b.next.first())
                .is_some_and(|next| matches!(next.op, Op::Reply { .. }));
            if status == SessionStatus::Gone {
                let outcome = if task.status == Status::Review && run.head_sha.is_some() {
                    Outcome::Done
                } else {
                    Outcome::Failed
                };
                self.end_run(store, &mut run, outcome, false)?;
                if task.status == Status::Running || waiting_for_reply {
                    let next = vec![next_retry(&task.id), next_force_approve(&task.id)];
                    self.block_in(
                        store,
                        &mut task,
                        Some(&run.id),
                        Blocked {
                            reason: crate::session_recovery::LOST_WORKER.into(),
                            detail: None,
                            next,
                        },
                        Actor::Auto,
                    )?;
                }
                return Ok(None);
            }
            match status {
                SessionStatus::Idle if reason == Some(attention::Reason::Unfinished) => {
                    return reminder::claim(
                        store,
                        &task,
                        &run,
                        obligation.as_ref(),
                        sample.activity.as_ref(),
                    );
                }
                // Keep a current pending or missed pickup visible to reconciliation
                // instead of replacing it with Pi's coarse provider error. An actual
                // wait can't produce a pickup reason.
                SessionStatus::Blocked { excerpt }
                    if (task.status == Status::Running || waiting_for_reply)
                        && !reason.is_some_and(attention::Reason::is_pickup) =>
                {
                    // The host's own card holds the question: Needs Me, the Inbox and its
                    // answer all name that card.
                    let card = sample
                        .activity
                        .as_ref()
                        .and_then(|activity| activity.question.clone())
                        .map(|question| corral_types::inbox::InboxCard {
                            session: format!("{}_{}", task.id, run.id),
                            id: question.card,
                            approval: question.approval,
                        });
                    let blocked = worker_blocked(&task.id, excerpt);
                    self.block_in_bound(
                        store,
                        &mut task,
                        Some(&run.id),
                        blocked,
                        Actor::Auto,
                        card,
                    )?;
                }
                SessionStatus::Working if waiting_for_reply => {
                    set_lifecycle(&mut task, Status::Running);
                    store.update_task(&task)?;
                    self.event(
                        store,
                        Some(&task.id),
                        Some(&run.id),
                        EventKind::Resumed,
                        Actor::Auto,
                        json!({}),
                    )?;
                }
                _ => (),
            }
            Ok(None)
        })?;
        if let Some(reminder) = reminder {
            reminder.deliver(&self.store, observed)?;
        }
        Ok(())
    }

    fn reconcile_attention(
        &self,
        store: &Store,
        run: &mut Run,
        task: &mut Task,
        review_requested: bool,
        sample: &Observation,
        now: Timestamp,
    ) -> Result<RunAttention> {
        let pi = matches!(run.session, Some(SessionRef::Pi { .. }));
        let quiet = if pi {
            // Pi can report a diagnostic Blocked status after a terminal error
            // without waiting for anyone. Its native facts govern the obligation.
            sample.paused == Some(false)
                && sample
                    .activity
                    .as_ref()
                    .is_some_and(|a| !a.waiting && !a.busy)
        } else {
            sample.status == Some(SessionStatus::Idle)
        };
        let since = run.quiet_since;
        let quiet_since = quiet.then_some(since.unwrap_or(now));
        if quiet_since != since {
            run.quiet_since = quiet_since;
            store.update_run(run)?;
        }

        // Running workers owe a new submission even when head_sha still names
        // an earlier submission. In Review only the asked reviewer owes work.
        if !matches!(
            (run.role, task.status),
            (Role::Worker, Status::Running) | (Role::Reviewer, Status::Review)
        ) {
            return Ok(RunAttention::default());
        }
        let owed = run.role == Role::Worker || review_requested;
        let mut obligation = None;
        let reason = if !quiet || !owed {
            None
        } else if let Some(activity) = &sample.activity {
            obligation = store.board_obligation(run)?;
            let pickup = obligation.as_ref().and_then(|o| o.pickup.as_ref());
            attention::pi_reason(activity, pickup, since, now)
        } else if attention::elapsed(since, now, self.config.sync.quiet_after_secs) {
            Some(attention::Reason::PossiblyStalled)
        } else {
            None
        };
        let message = reason.and_then(|reason| reason.message(run.role));
        if task.attention.as_deref() != message {
            task.attention = message.map(str::to_owned);
            store.update_task(task)?;
        }
        Ok(RunAttention { reason, obligation })
    }

    fn sync_error(
        &self,
        id: &str,
        run: Option<&str>,
        op: &str,
        error: &anyhow::Error,
    ) -> Result<()> {
        self.store.transaction(|store| {
            self.event(
                store,
                Some(id),
                run,
                EventKind::Error,
                Actor::Auto,
                json!({"operation":op,"reason":format!("{error:#}")}),
            )
        })
    }
}
