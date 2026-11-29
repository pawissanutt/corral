use anyhow::Result;
use serde_json::json;

use super::dispatch_next;
use crate::{
    Actor, Blocked, Engine, Outcome, Role, Run, SessionRef,
    events::EventKind,
    refuse,
    runner::acp,
    tasks::{next_force_approve, next_retry, next_review},
};

impl Engine {
    pub fn stop(&self, id: &str) -> Result<Run> {
        self.stop_selected(id, None)
    }

    /// Stop the addressed live run, not another role's run on the same task.
    pub fn stop_run(&self, id: &str, run: &str) -> Result<Run> {
        self.stop_selected(id, Some(run))
    }

    fn stop_selected(&self, id: &str, selected: Option<&str>) -> Result<Run> {
        let _writer = self.checkout_stop_locks(id)?;
        self.store.transaction(|store| {
            let mut task = store.require_task(id)?;
            let runs = store.live_runs_for_task(id)?;
            for mut run in runs.into_iter().rev() {
                if selected.is_some_and(|selected| selected != run.id) {
                    continue;
                }
                let acp = matches!(run.session, Some(SessionRef::Acp { .. }));
                let reason = if acp {
                    if self.actor != Actor::Owner {
                        return Err(refuse("only the owner may stop an ACP task run", vec![]));
                    }
                    acp::request_shutdown(&run)?;
                    // Record the owner's stop, not a release of the writer.
                    // ACP runs remain fenced even after they are ended in the board.
                    self.end_run(store, &mut run, Outcome::Stopped, false)?;
                    "ACP shutdown requested; checkout writer release unconfirmed"
                } else {
                    if self.live_session(&run)?.is_none() {
                        continue;
                    }
                    self.end_run(store, &mut run, Outcome::Stopped, true)?;
                    "stopped by owner"
                };
                self.event(
                    store,
                    Some(id),
                    Some(&run.id),
                    EventKind::Stopped,
                    self.actor,
                    json!({"reason":reason}),
                )?;
                let next = if acp {
                    vec![]
                } else if run.role == Role::Reviewer {
                    vec![next_review(id), next_force_approve(id)]
                } else {
                    vec![next_retry(id), next_force_approve(id)]
                };
                if task.status.holds_slot() {
                    self.block_in(
                        store,
                        &mut task,
                        Some(&run.id),
                        Blocked {
                            reason: reason.into(),
                            detail: None,
                            next,
                        },
                        self.actor,
                    )?;
                }
                return Ok(run);
            }
            if store
                .list_runs(id)?
                .iter()
                .any(|run| matches!(run.session, Some(SessionRef::Acp { .. })))
            {
                return Err(refuse(acp::UNCONFIRMED_WRITER, vec![]));
            }
            let next = if store.latest_run(id, Role::Worker)?.is_some() {
                next_retry(id)
            } else {
                dispatch_next(&task)
            };
            Err(refuse("stop requires a live session", vec![next]))
        })
    }
}
