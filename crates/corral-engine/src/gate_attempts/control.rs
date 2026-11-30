use std::{fs::File, io::ErrorKind, path::Path};

use anyhow::{Context, Result};
use corral_types::{GateAttempt, GateAttemptState};
use jiff::Timestamp;
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::{StoredAttempt, lease_held};
use crate::{Actor, Check, CheckResult, Engine, Run, Store, refuse, store::encode};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Decision {
    Complete,
    TimedOut(Timestamp),
    Cancelled(Timestamp),
}

impl Decision {
    pub(super) fn stop(self) -> Option<(GateAttemptState, Timestamp)> {
        match self {
            Self::Complete => None,
            Self::TimedOut(at) => Some((GateAttemptState::TimedOut, at)),
            Self::Cancelled(at) => Some((GateAttemptState::Cancelled, at)),
        }
    }
}

#[derive(Debug)]
pub(crate) struct GateStopped(String);

impl GateStopped {
    pub(super) fn new(state: GateAttemptState, id: &str, log: Option<&str>) -> Self {
        let reason = match state {
            GateAttemptState::TimedOut => "timed out",
            GateAttemptState::Cancelled => "was cancelled by the owner",
            _ => "was interrupted before a result could be recorded",
        };
        let log = log.map_or_else(String::new, |id| format!("; partial log: {id}"));
        Self(format!("gate attempt {id} {reason}{log}"))
    }
}

impl std::fmt::Display for GateStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GateStopped {}

impl Engine {
    /// Never replace an interrupted attempt or treat a stop as an ordinary
    /// failure eligible for automatic rework.
    pub(crate) fn check_unattended_gate(&self, run: &Run, sha: &str) -> Result<()> {
        if let Some(stored) = self.store.optional_document::<StoredAttempt>(
            "SELECT document FROM gate_attempts WHERE task=?1
                AND json_extract(document, '$.run')=?2 AND json_extract(document, '$.sha')=?3
                ORDER BY seq DESC LIMIT 1",
            params![run.task, run.id, sha],
        )? {
            let attempt = self.observe_gate(stored)?.attempt;
            self.require_gate_log_idle(&attempt)?;
            return require_not_stopped(&attempt);
        }
        Ok(())
    }

    /// The check selected for reuse may predate the latest attempt or worker.
    /// Identify the exact attempt by its unique gate-log artifact, not notes.
    pub(crate) fn check_reused_gate(&self, check: &Check) -> Result<()> {
        if check.result == CheckResult::Fail
            && let Some(log) = &check.log
            && let Some(attempt) = self.store.optional_document::<GateAttempt>(
                "SELECT document FROM gate_attempts WHERE task=?1 AND json_extract(document, '$.check.log')=?2",
                params![check.task, log],
            )?
        {
            require_not_stopped(&attempt)?;
        }
        Ok(())
    }

    pub(crate) fn cancel_gate(&self, task: &str, id: &str) -> Result<()> {
        if self.actor != Actor::Owner {
            return Err(refuse("only the owner can cancel a gate attempt", vec![]));
        }
        if !cfg!(target_os = "linux") {
            return Err(refuse(
                "active gate cancellation requires Linux process supervision",
                vec![],
            ));
        }
        // Never form a filesystem path from an unregistered selector.
        self.store
            .gate_attempt(task, id)?
            .ok_or_else(not_cancellable)?;
        let Some(_launch) = lock_launch(&self.gate_path(task, id))? else {
            return Err(not_cancellable());
        };
        // Do not take the pipeline or landing lock. Serialize with completion and
        // timeout by updating the exact (task, attempt) row, never a process ID.
        self.store.transaction(|store| {
            let mut stored = store.gate_attempt(task, id)?.ok_or_else(not_cancellable)?;
            if stored.attempt.finished.is_some()
                || stored.decision.is_some()
                || lease_held(&self.gate_path(task, id)) != Some(true)
            {
                return Err(not_cancellable());
            }
            stored.decision = Some(Decision::Cancelled(Timestamp::now()));
            store
                .connection
                .execute(
                    "UPDATE gate_attempts SET document=?3 WHERE task=?1 AND id=?2",
                    params![task, id, encode(&stored)?],
                )
                .context("persist gate cancellation request")?;
            Ok(())
        })
    }
}

fn require_not_stopped(attempt: &GateAttempt) -> Result<()> {
    if matches!(
        attempt.state,
        GateAttemptState::TimedOut | GateAttemptState::Cancelled | GateAttemptState::Interrupted
    ) {
        let log = attempt
            .check
            .as_ref()
            .and_then(|check| check.log.as_deref());
        return Err(GateStopped::new(attempt.state, &attempt.id, log).into());
    }
    Ok(())
}

/// Serialize cancellation admission with the brief check-and-spawn interval, not
/// with the running command. The descriptor is never inherited by the gate.
pub(super) fn lock_launch(path: &Path) -> Result<Option<File>> {
    let file = match File::open(path.join("launch.lock")) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("open gate launch lock"),
    };
    file.lock()
        .context("serialize gate launch with cancellation")?;
    Ok(Some(file))
}

fn not_cancellable() -> anyhow::Error {
    refuse(
        "that gate attempt is no longer accepting cancellation",
        vec![],
    )
}

impl Store {
    pub(super) fn gate_decision(&self, attempt: &GateAttempt) -> Result<Option<Decision>> {
        Ok(self
            .gate_attempt(&attempt.task, &attempt.id)?
            .context("gate attempt disappeared")?
            .decision)
    }

    /// First decision wins, including final command completion versus owner cancel.
    pub(super) fn decide_gate(
        &self,
        attempt: &GateAttempt,
        decision: Decision,
    ) -> Result<Decision> {
        self.transaction(|store| {
            let mut stored = store
                .gate_attempt(&attempt.task, &attempt.id)?
                .context("gate attempt disappeared")?;
            if let Some(decision) = stored.decision {
                return Ok(decision);
            }
            stored.decision = Some(decision);
            store
                .connection
                .execute(
                    "UPDATE gate_attempts SET document=?3 WHERE task=?1 AND id=?2",
                    params![attempt.task, attempt.id, encode(&stored)?],
                )
                .context("settle gate attempt decision")?;
            Ok(decision)
        })
    }
}
