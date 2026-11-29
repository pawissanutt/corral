use serde::{Deserialize, Serialize};

use crate::TaskDifficulty;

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

/// The most one menu entry may take as JSON readback (label, description and aliases), so every
/// client can read it back whole within one bounded reply. Workspace config enforces it.
pub const ROUTING_ENTRY_BYTES: usize = 24 * 1024;
/// The longest worker profile name, which every route readback carries whole.
pub const PROFILE_NAME_BYTES: usize = 256;

/// One entry of a workspace's opt-in routing-label menu, in the engine's order.
/// A filer chooses exactly one by the task's primary acceptance criterion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingMenuEntry {
    /// Canonical label stored in task tags.
    pub label: String,
    /// When to choose this label, as the workspace describes it.
    pub description: String,
    /// Exact tags that select the same label.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// The routing-relevant metadata of a task that may not be filed yet. Previewing a
/// draft predicts a fresh worker's route; it is not a record of any launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteDraft {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<TaskDifficulty>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Saved worker profile override, if the draft sets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// The workspace menu with the engine's prediction for one draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteReadback {
    /// `None` when the workspace has not opted into routing labels.
    pub labels: Option<Vec<RoutingMenuEntry>>,
    /// Present when a draft was previewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<WorkerRoutePreview>,
}
