//! Observed gate-runner state and bounded views of its attempt log.
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::Check;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateAttempt {
    pub id: String,
    pub task: String,
    pub run: String,
    pub sha: String,
    pub round: u32,
    pub started: Timestamp,
    pub heartbeat: Option<Timestamp>,
    pub last_output: Option<Timestamp>,
    pub command: Option<String>,
    /// When the current (or last) command started, not when the attempt was reserved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_started: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_deadline: Option<Timestamp>,
    /// Command cleanup has not been confirmed, even if the runner is gone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleanup_pending: bool,
    /// The daemon observes a runner that can accept an exact cancellation request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_cancel: bool,
    pub step: Option<u32>,
    pub steps: u32,
    pub state: GateAttemptState,
    pub finished: Option<Timestamp>,
    pub check: Option<Check>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateAttemptState {
    Running,
    Stale,
    Interrupted,
    Passed,
    Failed,
    Error,
    TimedOut,
    Cancelled,
}

impl GateAttemptState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stale => "stale",
            Self::Interrupted => "interrupted",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Error => "error",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateAttemptPage {
    pub attempt: GateAttempt,
    /// Byte offsets into the raw log; `text` may be a lossy UTF-8 rendering.
    pub start: u64,
    pub end: u64,
    pub total: u64,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_gate_records_default_and_omit_supervision_fields() {
        let legacy = serde_json::json!({
            "id": "exact", "task": "T-1", "run": "R1", "sha": "c0ffee", "round": 0,
            "started": "1970-01-01T00:00:00Z", "heartbeat": null, "last_output": null,
            "command": null, "step": null, "steps": 1, "state": "stale",
            "finished": null, "check": null,
        });
        let attempt: GateAttempt = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(attempt.command_started, None);
        assert_eq!(attempt.command_deadline, None);
        assert!(!attempt.cleanup_pending);
        assert!(!attempt.can_cancel);
        assert_eq!(serde_json::to_value(attempt).unwrap(), legacy);
    }
}
