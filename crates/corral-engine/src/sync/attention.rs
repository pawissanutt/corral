//! Advisory run attention. No task lifecycle transition or recovery action is implied.

use std::time::Duration;

use anyhow::{Context, Result};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use crate::{
    Role, Run, Store,
    runner::pi::{Activity, InputState, Pickup},
};

const PICKUP_WINDOW_SECS: u64 = 30;

pub(super) struct BoardObligation {
    pub seq: i64,
    pub pickup: Option<Pickup>,
}

impl Store {
    pub(super) fn board_obligation(&self, run: &Run) -> Result<Option<BoardObligation>> {
        let kind = match run.role {
            Role::Worker => "sent_back",
            Role::Reviewer => "review_started",
        };
        let row: Option<(i64, Option<String>)> = self
            .connection
            .query_row(
                "SELECT seq, detail -> 'pickup' FROM events WHERE task=?1 AND kind=?2 AND run=?3
             AND seq > COALESCE((SELECT MAX(seq) FROM events WHERE task=?1 AND kind='done'),0)
             ORDER BY seq DESC LIMIT 1",
                params![run.task, kind, run.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .context("read current board obligation")?;
        row.map(|(seq, pickup)| {
            Ok(BoardObligation {
                seq,
                pickup: match pickup {
                    Some(pickup) => {
                        serde_json::from_str(&pickup).context("decode board obligation input")?
                    }
                    None => None,
                },
            })
        })
        .transpose()
    }
}

pub(super) fn elapsed(since: Option<Timestamp>, now: Timestamp, seconds: u64) -> bool {
    since.is_some_and(|since| {
        now >= since && now.duration_since(since).unsigned_abs() >= Duration::from_secs(seconds)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
    PickupPending,
    PickupMissed,
    Unfinished,
    PossiblyStalled,
}

impl Reason {
    pub(super) fn is_pickup(self) -> bool {
        matches!(self, Self::PickupPending | Self::PickupMissed)
    }

    pub(super) fn message(self, role: Role) -> Option<&'static str> {
        Some(match (self, role) {
            (Self::PickupPending, _) => return None,
            (Self::PickupMissed, Role::Worker) => {
                "Send-back feedback wasn’t picked up. Open the session to follow up."
            }
            (Self::PickupMissed, Role::Reviewer) => {
                "Review request wasn’t picked up. Open the session to follow up."
            }
            (Self::Unfinished, Role::Worker) => {
                "Worker settled without submitting. Open the session to follow up."
            }
            (Self::Unfinished, Role::Reviewer) => {
                "Reviewer settled without a verdict. Open the session to follow up."
            }
            (Self::PossiblyStalled, _) => "Possibly stalled. Open the session to check progress.",
        })
    }
}

pub(super) fn pi_reason(
    activity: &Activity,
    pickup: Option<&Pickup>,
    since: Option<Timestamp>,
    now: Timestamp,
) -> Option<Reason> {
    if activity.waiting || activity.busy {
        return None;
    }
    if let Some(pickup) = pickup {
        let state = activity.inputs.get(&pickup.input_id).copied();
        match state {
            Some(InputState::Applied) => (),
            Some(InputState::Failed { turn }) if activity.turn > turn => (),
            Some(InputState::Failed { .. }) => return Some(Reason::PickupMissed),
            Some(InputState::Pending { quiet_ms }) => {
                return Some(
                    if quiet_ms >= 1_000 * PICKUP_WINDOW_SECS
                        && elapsed(since, now, PICKUP_WINDOW_SECS)
                    {
                        Reason::PickupMissed
                    } else {
                        Reason::PickupPending
                    },
                );
            }
            // A new turn after a failed or unknown pickup can still owe work,
            // but an earlier settled turn is never evidence for this request.
            None if pickup.before_turn.is_some_and(|turn| activity.turn > turn) => (),
            None if pickup.rejected => return Some(Reason::PickupMissed),
            None => return None,
        }
    }
    activity.settled.then_some(Reason::Unfinished)
}
