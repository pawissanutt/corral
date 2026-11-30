//! One best-effort nudge for a live Pi worker's outstanding submission.

use anyhow::{Context, Result};
use rusqlite::params;
use serde_json::{Value, json};

use super::attention::BoardObligation;
use crate::{
    Actor, Role, Run, SessionRef, Status, Store, Task,
    events::{EventKind, NewEvent},
    runner::pi::{Activity, Client, Disposition, InputState, PiRefusal},
};

const MESSAGE: &str = "Corral automatic reminder (not an owner reply or new instructions): This run still owes a submission. If more work is needed, continue the assigned task. If the candidate is ready, use the normal submission tool (corral_done). If a real blocker prevents progress, report it through the normal workflow.";

pub(super) struct Reminder {
    claim_seq: u64,
    obligation: i64,
    input_id: String,
    epoch: String,
    turn: u64,
}

pub(super) fn claim(
    store: &Store,
    task: &Task,
    run: &Run,
    obligation: Option<&BoardObligation>,
    activity: Option<&Activity>,
) -> Result<Option<Reminder>> {
    let Some(Activity {
        reminder_epoch: Some(epoch),
        turn,
        inputs,
        ..
    }) = activity
    else {
        return Ok(None);
    };
    if run.role != Role::Worker
        || !matches!(run.session, Some(SessionRef::Pi { .. }))
        || task.status != Status::Running
        || task.blocked.is_some()
        || inputs
            .values()
            .any(|input| matches!(input, InputState::Pending { .. }))
    {
        return Ok(None);
    }
    // Initial work is per worker run. A send-back can reuse that run and even
    // its review round, but has a distinct immutable event sequence.
    // A later turn can justify attention after a lost/failed receipt, but
    // does not prove the worker ever received this send-back's feedback.
    if let Some(pickup) = obligation.and_then(|o| o.pickup.as_ref())
        && inputs.get(&pickup.input_id) != Some(&InputState::Applied)
    {
        return Ok(None);
    }
    let Some(obligation) = obligation_key(store, run, obligation)? else {
        return Ok(None);
    };
    let already_attempted: bool = store
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE task=?1 AND kind='commented' AND run=?2 AND seq>?3
             AND detail ->> 'operation'='worker_reminder' AND detail ->> 'obligation'=?3
             AND detail ->> 'state'='attempting')",
            params![task.id, run.id, obligation],
            |row| row.get(0),
        )
        .context("check whether this worker submission was already nudged")?;
    if already_attempted {
        return Ok(None);
    }
    let input_id = format!("board-reminder-{}-{}-{obligation}", task.id, run.id);
    let claim = store.append_event(&event(
        run,
        "Trying to remind the settled worker to finish its submission.",
        json!({
            "state": "attempting", "obligation": obligation, "input_id": input_id, "turn": turn,
        }),
    ))?;
    Ok(Some(Reminder {
        claim_seq: claim.seq,
        obligation,
        input_id,
        epoch: epoch.clone(),
        turn: *turn,
    }))
}

fn obligation_key(
    store: &Store,
    run: &Run,
    obligation: Option<&BoardObligation>,
) -> Result<Option<i64>> {
    if let Some(obligation) = obligation {
        return Ok(Some(obligation.seq));
    }
    let submitted: bool = store
        .connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE task=?1 AND kind='done' AND run=?2)",
            params![run.task, run.id],
            |row| row.get(0),
        )
        .context("check whether the worker already submitted")?;
    Ok((!submitted).then_some(0))
}

impl Reminder {
    pub(super) fn deliver(self, store: &Store, observed: &Run) -> Result<()> {
        // Commit the attempt first, then order the request against Done, replies
        // and send-backs under the writer lock. Pi checks its sampled turn at
        // reservation; SDK preflight and transcript delivery follow asynchronously.
        // If we die after writing the frame, it can still arrive within the short
        // host deadline. A lost reply never authorizes replay.
        store.transaction(|store| {
            let current = store.latest_run(&observed.task, Role::Worker)?;
            let task = store.require_task(&observed.task)?;
            let (state, reason) = if task.status == Status::Running
                && task.blocked.is_none()
                && let Some(run) = current
                && run.id == observed.id
                && run.ended.is_none()
                && run.session == observed.session
                && let Some(session @ SessionRef::Pi { .. }) = &run.session
                && obligation_key(store, &run, store.board_obligation(&run)?.as_ref())?
                    == Some(self.obligation)
            {
                self.send(session)
            } else {
                ("superseded", None)
            };
            store.append_event(&event(
                observed,
                &format!("Worker reminder: {state}."),
                json!({
                    "state": state, "reason": reason, "obligation": self.obligation,
                    "input_id": self.input_id, "attempt_seq": self.claim_seq,
                }),
            ))?;
            Ok(())
        })
    }

    fn send(&self, session: &SessionRef) -> (&'static str, Option<String>) {
        match Client::for_session(session).and_then(|client| {
            client.remind_worker(MESSAGE, &self.input_id, self.turn, &self.epoch)
        }) {
            Ok(reply) => {
                let state = match reply.disposition {
                    Disposition::Pending => "admitted",
                    Disposition::Started => "started",
                    Disposition::Handled => "handled",
                    Disposition::Rejected => "rejected",
                    Disposition::Queued => "queued",
                };
                (state, reply.reason)
            }
            Err(error) if error.is::<PiRefusal>() => ("rejected", Some(error.to_string())),
            Err(error) => ("unconfirmed", Some(format!("{error:#}"))),
        }
    }
}

// Use an automated log note instead of a new wire EventKind: older readers
// can render the text and ignore the structured diagnosis without failing.
fn event(run: &Run, text: &str, mut detail: Value) -> NewEvent {
    detail["operation"] = json!("worker_reminder");
    detail["text"] = json!(text);
    NewEvent {
        task: Some(run.task.clone()),
        run: Some(run.id.clone()),
        kind: EventKind::Commented,
        actor: Actor::Auto,
        detail,
    }
}
