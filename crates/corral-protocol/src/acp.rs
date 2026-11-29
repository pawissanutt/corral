//! Public, additive ACP observations and controls. Raw agent messages, request IDs,
//! subprocess details and authentication material do not cross this boundary.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const HARNESS_ACP_PROBE: &str = "harness.acp.probe";
pub const SESSION_ACP_OPTION: &str = "session.acp.option";

/// Explicit owner probe of a configured ACP profile. No prompt is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HarnessAcpProbe {
    pub profile: String,
}

/// One profile's last explicit probe, not proof of a successful authenticated turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpProbe {
    pub profile: String,
    /// RFC 3339 timestamp.
    pub probed_at: String,
    pub outcome: AcpProbeOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AcpProbeOutcome {
    Ok {
        settings: AcpSessionSettings,
    },
    Error {
        reason: AcpProbeFailure,
    },
    #[serde(other)]
    Other,
}

/// Public, fixed failure codes. Never put provider error messages here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcpProbeFailure {
    InvalidSpec,
    StartupTimeout,
    StartupFailed,
    AgentRejected,
    ProtocolVersion,
    InvalidSessionIdentity,
    OptionNotAdvertised,
    OptionUnverified,
    TransportLost,
    CleanupUnconfirmed,
    HostUnavailable,
    HostTimeout,
    HostOutputInvalid,
    // The requested setting was offered at startup, but not once the profile's other
    // settings were applied (agy drops its effort selector for some models).
    ModeWithdrawn,
    ModelWithdrawn,
    EffortWithdrawn,
    #[serde(other)]
    Other,
}

impl AcpProbeFailure {
    pub fn description(self) -> &'static str {
        match self {
            Self::InvalidSpec => "Invalid ACP profile or harness settings.",
            Self::StartupTimeout => "The ACP agent did not finish startup in time.",
            Self::StartupFailed => {
                "The ACP agent could not start. Check the executable and its arguments."
            }
            Self::AgentRejected => {
                "The ACP agent rejected the probe. Check the agent's configuration or login outside Corral."
            }
            Self::ProtocolVersion => "The ACP agent reported an unsupported protocol version.",
            Self::InvalidSessionIdentity => "The ACP agent did not return a usable session ID.",
            Self::OptionNotAdvertised => {
                "The agent does not advertise a requested option. Check the profile's option IDs."
            }
            Self::OptionUnverified => "The agent did not confirm the requested option value.",
            Self::TransportLost => "The ACP agent connection was lost during the probe.",
            Self::CleanupUnconfirmed => {
                "The probe could not confirm that its scratch session closed."
            }
            Self::HostUnavailable => {
                "The ACP host is unavailable. Check the Corral host installation."
            }
            Self::HostTimeout => "The Corral ACP host did not finish the probe in time.",
            Self::HostOutputInvalid => {
                "The Corral ACP host returned an unusable probe result. Check its version."
            }
            Self::ModeWithdrawn => {
                "The agent does not offer the profile's mode once its other options are set. Clear the mode or change the other options."
            }
            Self::ModelWithdrawn => {
                "The agent does not offer the profile's model once its mode is set. Clear the model or choose another mode."
            }
            Self::EffortWithdrawn => {
                "The agent does not offer the profile's effort with its model. Clear Effort or choose another model."
            }
            Self::Other => "The ACP probe reported an unrecognized failure.",
        }
    }
}

/// Resolved startup requests: session override, then profile, then no setter.
/// This is not an effective value or evidence that an option was advertised.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpStartupOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// Startup requests and a bounded catalog of observed session settings, also
/// returned after an acknowledged option change. Changing a session value does
/// not change the startup requests or write the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpSessionSettings {
    pub requested: AcpStartupOptions,
    pub options: Vec<AcpConfigOption>,
}

/// One advertised select setting. IDs and values are exact, opaque, and scoped
/// to the agent/catalog. Names and descriptions are untrusted plain text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpConfigOption {
    pub id: String,
    pub name: String,
    /// Agent-supplied category, if known; never infer a category from an ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Effective value reported by the agent, not the profile request.
    pub current_value: String,
    pub values: Vec<AcpOptionValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpOptionValue {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// An idle-only compare-and-set against a single advertised ACP setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionAcpOption {
    pub id: String,
    pub config_id: String,
    pub value: String,
    pub expected_value: String,
}

/// Bounded, untrusted display data. Absent fields (or no paths) mean unknown.
/// The host must withhold grant when essential detail is missing or clipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpPermission {
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

/// Fixed Corral choices, never agent option IDs. Answer via `session.card.answer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpPermissionChoice {
    AllowOnce,
    Deny,
}

impl AcpPermissionChoice {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "allow_once" => Some(Self::AllowOnce),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow_once",
            Self::Deny => "deny",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AllowOnce => "Allow once",
            Self::Deny => "Deny",
        }
    }
}

/// Outcome of one permission request, not of the proposed action or the turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AcpPermissionReceipt {
    pub card_id: String,
    pub turn: u64,
    /// RFC 3339 timestamp.
    pub timestamp: String,
    pub decision: AcpPermissionDecision,
    pub reason: AcpPermissionReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcpPermissionDecision {
    AllowOnce,
    Denied,
    Expired,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcpPermissionReason {
    Owner,
    Unattended,
    DetailsUnavailable,
    RequestLimit,
    DuplicateRequest,
    Timeout,
    Cancelled,
    Shutdown,
    AgentLost,
    TurnEnded,
    #[serde(other)]
    Other,
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
