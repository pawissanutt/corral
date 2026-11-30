use std::{
    fs::File,
    io::{ErrorKind, Read as _},
    path::Path,
};

use anyhow::{Context, Result};
use corral_types::{GateAttempt, GateAttemptState};
use jiff::Timestamp;
use rusqlite::{Error, ErrorCode, params};
use serde::{Deserialize, Serialize};

use super::{StoredAttempt, lease_held};
use crate::{Actor, Check, CheckResult, Engine, Run, refuse};

const DECISION_FILE: &str = "decision.json";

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
    pub(super) fn reconcile_stopped_gate(
        &self,
        stored: &mut StoredAttempt,
        path: &Path,
        (state, requested): (GateAttemptState, Timestamp),
        now: Timestamp,
    ) -> Result<()> {
        let mut finished = stored.attempt.clone();
        finished.state = state;
        finished.finished = Some(now);
        finished.cleanup_pending = false;
        let actor = if state == GateAttemptState::Cancelled {
            Actor::Owner
        } else {
            stored.by.unwrap_or(Actor::Auto)
        };
        let notes = GateStopped::new(state, &finished.id, None).to_string();
        let blob = self.snapshot_gate_log(path, || {})?;
        match self.store_gate_result(&finished, blob, Some(notes), actor, Some(requested)) {
            Ok(check) => {
                finished.check = Some(check);
                stored.attempt = finished;
            }
            Err(error) if sqlite_busy(&error) => (), // Keep the durable intent pending.
            Err(error) => return Err(error),
        }
        Ok(())
    }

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
        let stored = self
            .store
            .gate_attempt(task, id)?
            .ok_or_else(not_cancellable)?;
        let path = self.gate_path(task, id);
        let Some(_launch) = lock_launch(&path)? else {
            return Err(not_cancellable());
        };
        if stored.attempt.finished.is_some()
            || stored.decision.is_some()
            || lease_held(&path) != Some(true)
            // Do not accept a request an older live runner cannot read.
            || !path.join(DECISION_FILE).try_exists().context("probe gate decision file")?
            || read_decision(&path)?.is_some()
        {
            return Err(not_cancellable());
        }
        write_decision(&path, Some(Decision::Cancelled(Timestamp::now())))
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

fn sqlite_busy(error: &anyhow::Error) -> bool {
    matches!(error.downcast_ref::<Error>(), Some(Error::SqliteFailure(error, _))
        if matches!(error.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked))
}

pub(super) fn read_decision(path: &Path) -> Result<Option<Decision>> {
    let file = match File::open(path.join(DECISION_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("open gate decision"),
    };
    serde_json::from_reader(file.take(1024)).context("read gate decision")
}

// After initialization, callers hold launch.lock. Atomic publication keeps
// lock-free readers from seeing a half-written decision after runner loss.
pub(super) fn write_decision(path: &Path, decision: Option<Decision>) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path).context("stage gate decision")?;
    serde_json::to_writer(&mut file, &decision).context("encode gate decision")?;
    file.persist(path.join(DECISION_FILE))
        .map_err(|error| error.error)
        .context("publish gate decision")?;
    Ok(())
}

/// The owner, timeout and normal completion all arbitrate on the same exact
/// attempt without entering a SQLite write transaction.
pub(super) fn decide_gate(path: &Path, proposed: Decision) -> Result<Decision> {
    let _launch = lock_launch(path)?.context("gate launch lock disappeared")?;
    if let Some(decision) = read_decision(path)? {
        return Ok(decision);
    }
    write_decision(path, Some(proposed))?;
    Ok(proposed)
}
