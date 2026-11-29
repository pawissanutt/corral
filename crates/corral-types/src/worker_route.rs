use serde::{Deserialize, Serialize};

/// Routing for a fresh worker under current config, without a per-dispatch override.
/// It neither records a run's actual profile nor checks other dispatch prerequisites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WorkerRoutePreview {
    Resolved {
        profile: String,
        /// Canonical routing label, if routing selected one.
        label: Option<String>,
        reason: String,
    },
    Blocked {
        /// Actionable routing failure, separate from a task's lifecycle blockage.
        reason: String,
    },
}
