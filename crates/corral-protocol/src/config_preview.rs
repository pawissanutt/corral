//! Read-only validation and routing against a proposed configuration.
use corral_types::TaskDifficulty;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ConfigFileDocument;

pub const CONFIG_CHECK: &str = "config.check";
pub const CONFIG_CHECK_V1: &str = "config.check.v1";
pub const CONFIG_ROUTE_PREVIEW: &str = "config.route_preview";
pub const CONFIG_ROUTE_PREVIEW_V1: &str = "config.route_preview.v1";

/// Check the same proposed file changes as `config.put`, without a revision precondition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigCheckRequest {
    pub toml: String,
    /// Unlisted saved files are unchanged; `delete` removes a file from the draft.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ConfigFileDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigCheck {
    pub ok: bool,
    pub problems: Vec<ConfigCheckProblem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigCheckProblem {
    pub file: Option<String>,
    /// Dotted engine notation, including zero-based array indices (e.g. `routing[0].profile`).
    pub key: Option<String>,
    pub message: String,
}

/// Predict worker routing against the draft, not the saved config or a past run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigRoutePreviewRequest {
    /// The saved file set the draft was based on, as returned by `config.get`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub toml: String,
    /// As in `config.put`, only listed files change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ConfigFileDocument>,
    pub task: ConfigRouteTask,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigRouteTask {
    pub title: String,
    pub kind: Option<String>,
    pub size: Option<String>,
    #[schemars(with = "Option<crate::schema_types::TaskDifficulty>")]
    pub difficulty: Option<TaskDifficulty>,
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The profile saved on the task, if any.
    pub profile: Option<String>,
    /// The profile chosen for this particular dispatch, if any.
    pub dispatch_profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigRoutePreview {
    /// Decision order. Empty when the saved revision is stale or the draft cannot be parsed.
    pub steps: Vec<ConfigRouteStep>,
    pub profile: Option<String>,
    /// Canonical label selected from the tags, even when no worker rule matches it.
    pub label: Option<String>,
    /// A saved revision, draft or routing problem. This does not check other dispatch prerequisites.
    pub refusal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigRouteStep {
    #[serde(flatten)]
    pub step: ConfigRouteStepKind,
    pub outcome: ConfigRouteOutcome,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum ConfigRouteStepKind {
    Dispatch,
    Task,
    Label,
    Rule { index: usize },
    Project,
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigRouteOutcome {
    Matched,
    NotMatched,
    Skipped,
    /// An earlier rule decided this task's route; this rule was not evaluated.
    NeverReached,
}
