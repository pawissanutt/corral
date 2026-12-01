//! The owner reads and edits the TOML file set; the daemon validates it before writing.
mod change_sets;
#[path = "config_preview.rs"]
mod preview;
mod skills;
pub use change_sets::*;
pub use preview::*;
pub use skills::*;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const CONFIG_GET: &str = "config.get";
pub const CONFIG_PUT: &str = "config.put";
pub const CONFIG_CONFIGS_V1: &str = "config.configs.v1";
pub const CONFIG_FILES_V1: &str = "config.files.v1";
pub const PROJECT_ADD: &str = "project.add";
pub const PI_STARTUP_V2: &str = "config.pi_startup.v2";
pub const PI_STARTUP: &str = "config.pi_startup";
pub const PI_APP_STARTUP_V2: &str = "config.pi_app_startup.v2";
pub const PI_APP_STARTUP: &str = "config.pi_app_startup";
pub const PI_HOSTED_TOOLS_V1: &str = "config.pi_hosted_tools.v1";
pub const PI_HOSTED_TOOLS: &str = "config.pi_hosted_tools";
pub const PI_HOSTED_TOOL_MODELS_V1: &str = "config.pi_hosted_tool_models.v1";
pub const PI_HOSTED_TOOL_MODELS: &str = "config.pi_hosted_tool_models";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigGet {}

/// The `config.get` result and `config.put` parameters. Raw TOML preserves comments and formatting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(extend("required" = ["revision", "toml"]))]
pub struct ConfigDocument {
    /// The primary corral.toml file.
    pub toml: String,
    /// Additional files; a put does not change files it omits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ConfigFileDocument>,
    /// Saved set revision from `config.get`; required as a precondition for `config.put`.
    #[schemars(required)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigFileDocument {
    pub name: String,
    pub toml: String,
    /// Remove this file on put instead of replacing its contents.
    #[serde(default)]
    pub delete: bool,
}

/// Register one existing Git checkout on the workspace bound to the local owner socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectAdd {
    pub key: String,
    /// Absolute checkout path, or a path relative to the workspace root.
    pub path: String,
    pub base: Option<String>,
    #[serde(default)]
    pub gate: Vec<String>,
    pub reviewer: Option<String>,
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRegistrationStatus {
    Added,
    AlreadyRegistered,
}

/// The saved project and effective settings relevant to onboarding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRegistration {
    pub status: ProjectRegistrationStatus,
    pub key: String,
    pub path: String,
    /// Validated local base; can be absent for an existing registration.
    pub base: Option<String>,
    pub gate: Vec<String>,
    pub reviewer: Option<String>,
    pub profile: Option<String>,
    pub auto_dispatch: bool,
    pub auto_land: bool,
}

/// Read the startup setting, or update the single key without exposing raw TOML.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiStartupRequest {
    pub change: Option<PiStartupChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiStartupChange {
    pub revision: String,
    /// Null clears the workspace override.
    pub profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PiStartupConfig {
    pub revision: String,
    pub profile: Option<String>,
}

/// Read the app-managed startup settings or change just one of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiAppStartupRequest {
    pub change: Option<PiAppStartupChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiAppStartupChange {
    pub revision: String,
    pub selection: PiAppStartupSelection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PiAppStartupSelection {
    /// Null restores the legacy app Ask/Chat profile resolution.
    #[schemars(extend("required" = ["kind", "profile"]))]
    AskProfile {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        profile: Option<String>,
    },
    /// Null selects no saved Build profile, even if the terminal profile is set.
    #[schemars(extend("required" = ["kind", "profile"]))]
    BuildProfile {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        profile: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PiAppStartupConfig {
    pub revision: String,
    /// The saved app Ask/Chat profile, if set.
    pub ask_profile: Option<String>,
    /// The effective saved Build profile (including the terminal profile if inherited).
    pub build_profile: Option<String>,
    /// No app Build override has been saved; the terminal preference still applies.
    pub build_inherited: bool,
    /// A malformed saved value affects its own setting only and is never echoed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_problem: Option<String>,
}

/// Read or replace both hosted tool overrides without exposing raw Pi TOML.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("required" = ["config"]))]
pub struct PiHostedToolsRequest {
    #[serde(default)]
    pub config: String,
    pub change: Option<PiHostedToolsChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("required" = ["revision", "web_search", "image_gen"]))]
pub struct PiHostedToolsChange {
    pub revision: String,
    /// Null restores legacy web search selection; omission is not a clear request.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub web_search: Option<String>,
    /// Null removes the override (image generation defaults to disabled).
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub image_gen: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PiHostedToolsConfig {
    pub revision: String,
    pub web_search: Option<String>,
    pub image_gen: Option<String>,
}

/// Read the selected provider's model metadata without changing Pi preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("required" = ["config", "tool", "provider"]))]
pub struct PiHostedToolModelsRequest {
    #[serde(default)]
    pub config: String,
    pub tool: PiHostedTool,
    pub provider: PiHostedToolProvider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PiHostedTool {
    WebSearch,
    ImageGen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PiHostedToolProvider {
    #[serde(rename = "openai")]
    OpenAi,
    #[serde(rename = "openai-codex")]
    OpenAiCodex,
    Anthropic,
    AnthropicApi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PiHostedToolModels {
    pub status: PiHostedToolModelsStatus,
    /// Provider model IDs, not qualified selectors. Empty on failure or no matches.
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PiHostedToolModelsStatus {
    Live,
    Unsupported,
    MissingLogin,
    Failed,
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn pi_hosted_tools_wire_distinguishes_null_and_off() {
        let read = json!({"config":"main","change": null});
        let request = serde_json::from_value::<PiHostedToolsRequest>(read.clone()).unwrap();
        assert!(request.change.is_none());
        assert_eq!(serde_json::to_value(request).unwrap(), read);

        let update = json!({"revision": "current", "web_search": null, "image_gen": "off"});
        let request_json = json!({"config":"main","change": update.clone()});
        let request = serde_json::from_value::<PiHostedToolsRequest>(request_json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&request).unwrap(), request_json);
        let change = request.change.unwrap();
        assert_eq!(change.web_search, None);
        assert_eq!(change.image_gen.as_deref(), Some("off"));
        let response = PiHostedToolsConfig {
            revision: change.revision,
            web_search: change.web_search,
            image_gen: change.image_gen,
        };
        assert_eq!(serde_json::to_value(response).unwrap(), update);

        for field in ["web_search", "image_gen"] {
            let mut partial = update.clone();
            partial.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<PiHostedToolsRequest>(
                    json!({"config":"main","change": partial})
                )
                .is_err()
            );
        }
        let mut extra = update;
        extra["unexpected"] = Value::Null;
        assert!(
            serde_json::from_value::<PiHostedToolsRequest>(
                json!({"config":"main","change": extra})
            )
            .is_err()
        );
    }
}
