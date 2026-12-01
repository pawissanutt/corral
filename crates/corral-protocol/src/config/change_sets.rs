//! Allowlisted configuration proposals. Only owner review carries edit contents.
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de};

pub const CONFIG_CHANGE_SETS_V1: &str = "config.change_sets.v1";
pub const CONFIG_CHANGE_CATALOG: &str = "config.change_catalog";
pub const CONFIG_CHANGE_PREPARE: &str = "config.change_prepare";
pub const CONFIG_CHANGE_STATUS: &str = "config.change_status";
pub const CONFIG_CHANGE_REVIEW: &str = "config.change_review";
pub const CONFIG_CHANGE_DECIDE: &str = "config.change_decide";

pub const CHANGE_SET_VERSION: u8 = 1;
pub const CHANGE_SET_MAX_EDITS: usize = 16;
pub const CHANGE_SET_MAX_EDIT_BYTES: usize = 24 * 1024;
pub const CHANGE_SET_MAX_INSTRUCTIONS_BYTES: usize = 8192;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeCatalogRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeCatalog {
    pub version: u8,
    pub max_edits: usize,
    /// Maximum bytes in the compact JSON serialization of the edit array.
    pub max_edit_bytes: usize,
    pub max_instructions_bytes: usize,
    pub fields: Vec<ChangeCatalogField>,
}

impl ChangeCatalog {
    pub fn v1() -> Self {
        use ChangeField::*;
        use ChangeOperation::*;
        Self {
            version: CHANGE_SET_VERSION,
            max_edits: CHANGE_SET_MAX_EDITS,
            max_edit_bytes: CHANGE_SET_MAX_EDIT_BYTES,
            max_instructions_bytes: CHANGE_SET_MAX_INSTRUCTIONS_BYTES,
            fields: vec![
                ChangeCatalogField {
                    field: LimitsRunning,
                    operations: vec![Set, Remove],
                    description: "Set a positive workspace running limit; null removes the override (default 4).".into(),
                },
                ChangeCatalogField {
                    field: AutomationAgents,
                    operations: vec![Create],
                    description: "Create an agent with a new ID, an existing automation-capable profile, and full instructions.".into(),
                },
                ChangeCatalogField {
                    field: AutomationRules,
                    operations: vec![Create],
                    description: "Create a rule with a new ID, an agent created in this change set, an enabled flag, and a blocked-event, five-field numeric UTC cron, or anchored UTC hourly interval trigger.".into(),
                },
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeCatalogField {
    pub field: ChangeField,
    pub operations: Vec<ChangeOperation>,
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ChangeField {
    #[serde(rename = "limits.running")]
    LimitsRunning,
    #[serde(rename = "automation.agents")]
    AutomationAgents,
    #[serde(rename = "automation.rules")]
    AutomationRules,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeOperation {
    Set,
    Remove,
    Create,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrepareChangeSet {
    /// Client-supplied submission identifier, used for retrying the same proposal.
    pub submission: String,
    pub change_set: ChangeSet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeSet {
    #[serde(deserialize_with = "deserialize_version")]
    #[schemars(range(min = CHANGE_SET_VERSION, max = CHANGE_SET_VERSION))]
    pub version: u8,
    #[serde(deserialize_with = "deserialize_edits")]
    #[schemars(length(min = 1, max = CHANGE_SET_MAX_EDITS))]
    pub edits: Vec<ChangeEdit>,
}

fn deserialize_version<'de, D: Deserializer<'de>>(de: D) -> Result<u8, D::Error> {
    let version = u8::deserialize(de)?;
    if version == CHANGE_SET_VERSION {
        Ok(version)
    } else {
        Err(de::Error::custom(
            "unsupported configuration change set version",
        ))
    }
}

fn deserialize_edits<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<ChangeEdit>, D::Error> {
    let edits = Vec::deserialize(de)?;
    if !(1..=CHANGE_SET_MAX_EDITS).contains(&edits.len()) {
        return Err(de::Error::custom("expected 1 to 16 configuration edits"));
    }
    Ok(edits)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "field", deny_unknown_fields)]
pub enum ChangeEdit {
    #[serde(rename = "limits.running")]
    #[schemars(extend("required" = ["field", "value"]))]
    LimitsRunning {
        /// A positive running limit, or explicit null to remove the saved override.
        #[serde(deserialize_with = "Deserialize::deserialize")]
        value: Option<usize>,
    },
    #[serde(rename = "automation.agents")]
    CreateAgent {
        #[schemars(regex(pattern = "^[a-z][a-z0-9_-]{0,39}$"))]
        id: String,
        profile: String,
        /// Full instructions; rendered as text for owner review, not a policy boundary.
        #[schemars(length(min = 1, max = CHANGE_SET_MAX_INSTRUCTIONS_BYTES))]
        instructions: String,
    },
    #[serde(rename = "automation.rules")]
    CreateRule {
        #[schemars(regex(pattern = "^[a-z][a-z0-9_-]{0,39}$"))]
        id: String,
        #[schemars(regex(pattern = "^[a-z][a-z0-9_-]{0,39}$"))]
        agent: String,
        enabled: bool,
        trigger: AutomationTrigger,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AutomationTrigger {
    Blocked {},
    /// Numeric five-field cron using UTC, with no historical catch-up.
    UtcCron {
        expression: String,
    },
    /// A fixed interval in hours, starting at a UTC minute, with no historical catch-up.
    UtcInterval {
        #[schemars(range(min = 1, max = u32::MAX))]
        every_hours: u32,
        /// UTC minute in the exact form YYYY-MM-DDTHH:MM:00Z.
        #[schemars(regex(pattern = "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:00Z$"))]
        anchor: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalTarget {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecideChangeSet {
    pub id: String,
    pub decision: OwnerDecision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OwnerDecision {
    Apply,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Pending,
    Saved,
    Rejected,
    Stale,
    Expired,
}

/// The only proposal result exposed outside owner review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalStatus {
    pub id: String,
    pub state: ProposalState,
    pub expires_at: String,
    pub saved_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalReview {
    pub status: ProposalStatus,
    pub base_revision: String,
    pub candidate_revision: String,
    pub preview: ChangePreview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangePreview {
    /// The one file changed, relative to the saved configuration directory.
    pub file: String,
    pub diff: Vec<ChangeDiff>,
    pub effects: ChangeEffects,
}

/// The authored changes and any owner review estimate; an automation create has no previous entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChangeDiff {
    LimitsRunning {
        field: ChangeField,
        before: RunningValue,
        after: RunningValue,
    },
    CreateAgent {
        field: ChangeField,
        id: String,
        profile: String,
        instructions: String,
    },
    CreateRule {
        field: ChangeField,
        id: String,
        agent: String,
        enabled: bool,
        trigger: AutomationTrigger,
        /// For an enabled interval rule: while pending, the first nominal slot after
        /// the review minute if saved now; once saved, the first nominal slot after
        /// the recorded activation baseline, which may be in the past. Not a launch guarantee.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_run_utc: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum RunningValue {
    Inherited { effective: usize },
    Explicit { value: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeEffects {
    pub running_limit_before: usize,
    pub running_limit_after: usize,
    /// An enabled proposed rule can schedule, but only after saving.
    pub automation_may_schedule_after_save: bool,
    pub automation_historical_catch_up: bool,
    /// Instruction text does not enforce scope or permissions.
    pub instruction_scope_enforced: bool,
    pub sync_nudged_after_save: bool,
    /// The save can also cause already configured Facts providers to run.
    pub existing_facts_providers_may_run_after_save: bool,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn v1_requests_reject_unknown_fields_and_implicit_removal() {
        let set = |edit| json!({"version": 1, "edits": [edit]});
        assert!(
            serde_json::from_value::<ChangeSet>(set(json!({
                "field":"limits.running", "value": null
            })))
            .is_ok()
        );
        for edit in [
            json!({"field":"limits.running"}),
            json!({"field":"limits.running", "value":2, "toml":"untyped"}),
            json!({"field":"projects.demo.path", "value":"/tmp"}),
            json!({"field":"automation.agents", "id":"a", "profile":"pi", "instructions":"x", "tools":[]}),
            json!({"field":"automation.rules", "id":"r", "agent":"a", "enabled":true, "trigger":{"kind":"blocked", "cron":"0 0 * * *"}}),
            json!({"field":"automation.rules", "id":"r", "agent":"a", "enabled":true, "trigger":{"kind":"utc_interval", "every_hours":48, "anchor":"2026-02-27T09:00:00Z", "cron":"0 0 * * *"}}),
        ] {
            assert!(serde_json::from_value::<ChangeSet>(set(edit)).is_err());
        }
        assert!(serde_json::from_value::<ChangeCatalogRequest>(json!({"toml":"x"})).is_err());
        assert!(
            serde_json::from_value::<ProposalTarget>(json!({"id":"p","preview":true})).is_err()
        );
        assert!(serde_json::from_value::<DecideChangeSet>(json!({
            "id":"p", "decision":"apply", "change_set":set(json!({"field":"limits.running","value":3}))
        })).is_err());
    }

    #[test]
    fn v1_old_rule_diffs_round_trip_without_a_next_run() {
        for trigger in [
            json!({"kind":"blocked"}),
            json!({"kind":"utc_cron", "expression":"0 0 * * *"}),
        ] {
            let old = json!({
                "kind": "create_rule", "field": "automation.rules", "id": "r", "agent": "a",
                "enabled": true, "trigger": trigger,
            });
            let diff: ChangeDiff = serde_json::from_value(old.clone()).unwrap();
            assert_eq!(serde_json::to_value(diff).unwrap(), old);
        }
    }

    #[test]
    fn v1_wire_bounds_version_and_edit_count() {
        let edit = json!({"field":"limits.running","value":2});
        for (version, count) in [(2, 1), (1, 0), (1, CHANGE_SET_MAX_EDITS + 1)] {
            assert!(
                serde_json::from_value::<ChangeSet>(json!({
                    "version":version, "edits":vec![edit.clone(); count]
                }))
                .is_err()
            );
        }
    }
}
