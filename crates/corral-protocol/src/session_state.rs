//! Bounded replacement state for a live session.
use crate::{
    acp::{AcpPermissionReceipt, AcpSessionSettings},
    detail::session_parts::CardKind,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionState {
    pub mode: SessionMode,
    pub turn: u64,
    pub open: bool,
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<Activity>,
    /// At most 512 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// `<provider>/<model>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effort_levels: Vec<String>,
    /// ACP-only: requested startup settings and the agent's effective option catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<AcpSessionSettings>,
    /// Latest ACP permission outcomes, at most eight in host order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acp_permission_receipts: Vec<AcpPermissionReceipt>,
    /// ACP-only, `acp.workbench.v1` clients: what the harness last reported about itself.
    /// Not billable usage; never folded into `usage` or workspace Usage rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_observation: Option<AcpObservation>,
    pub usage: UsageBrief,
    /// First 12 in host order. `queue_total` includes omitted items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<QueuedInput>,
    pub queue_total: u32,
    /// At most eight open cards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<CardBrief>,
    /// Build only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<ExitBrief>,
    pub children: Counts,
    pub jobs: Counts,
    /// Changed files in the default comparison; absent until read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<BoardBrief>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanBrief>,
    /// Absent while plan mode is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_mode: Option<PlanModeBrief>,
    /// The owner's session goal; absent while there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalBrief>,
    /// At most four notices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<HostNotice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub can: Vec<Capability>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// A terminal is attached.
    Interactive,
    Headless,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Activity {
    /// At most 96 bytes.
    pub phase: String,
    pub since: String,
    /// When a retry's backoff ends, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<String>,
}

/// The latest harness-reported session facts (`session_info_update`, `usage_update`).
/// Each field is absent when unknown; none is a Corral measurement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AcpObservation {
    /// Harness title, at most 512 bytes, subordinate to the owner's session name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Context tokens in use, as reported; requires `context_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_used: Option<u64>,
    /// Positive context window size, as reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
    /// Finite nonnegative reported cost; present only with `cost_currency`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_amount: Option<f64>,
    /// ISO-4217-like currency code, 1 to 8 ASCII letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_currency: Option<String>,
}

impl AcpObservation {
    /// Whether every present field is within its bound and paired as documented.
    pub fn is_valid(&self) -> bool {
        let title = self.title.as_ref().is_none_or(|title| {
            !title.is_empty() && title.len() <= 512 && !title.chars().any(char::is_control)
        });
        let context = match (self.context_used, self.context_size) {
            (None, None) | (None, Some(1..)) => true,
            (Some(used), Some(size)) => size > 0 && used <= u64::MAX / 2,
            _ => false,
        };
        let cost = match (self.cost_amount, &self.cost_currency) {
            (None, None) => true,
            (Some(amount), Some(currency)) => {
                amount.is_finite()
                    && amount >= 0.0
                    && (1..=8).contains(&currency.len())
                    && currency.bytes().all(|b| b.is_ascii_alphabetic())
            }
            _ => false,
        };
        title && context && cost
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageBrief {
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub cost_partial: bool,
    pub context_tokens: u64,
    pub context_window: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_percent: Option<f32>,
    /// Explicit `false` means usage is unavailable and the required counts are placeholders.
    /// Omitted by legacy hosts, whose figures retain their usual meaning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<bool>,
}

impl UsageBrief {
    /// Whether these figures can be used, including those from legacy hosts.
    pub fn is_reported(&self) -> bool {
        self.reported != Some(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QueuedInput {
    pub key: String,
    pub policy: SendPolicy,
    pub origin: InputOrigin,
    /// UTF-8 prefix of at most 200 bytes.
    pub text: String,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SendPolicy {
    Steer,
    FollowUp,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputOrigin {
    Owner,
    Auto,
    Pane,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CardBrief {
    pub id: String,
    pub kind: CardKind,
    /// At most 160 bytes.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExitBrief {
    pub phase: ExitPhase,
    /// At most 512 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<ExitChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<Repair>,
    /// The current round of Land, from its first step until the next exit choice opens.
    /// Absent from a host that does not report it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub land: Option<LandBrief>,
    /// The candidate the host prepared for Land: the session's commits rebased onto the base tip
    /// and checked there. Land only fast-forwards the base from `base_tip` to `head`. Absent from
    /// a host that does not prepare one, or before it began to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<LandCandidate>,
}

/// A prepared Land candidate and what holds it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LandCandidate {
    pub state: LandCandidateState,
    /// The base branch's name. At most 256 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The base commit the candidate sits on: where the fast-forward starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_tip: Option<String>,
    /// The candidate's commit: where the fast-forward ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The session's head the candidate was prepared from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Paths that conflicted while rebasing: at most 20 of at most 240 bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// The gate attempt that passed or failed on `head`: `G4`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_attempt: Option<String>,
    /// The base's new tip, once it moved past `base_tip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// The host's one-line reason. At most 512 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LandCandidateState {
    /// Being rebased and checked.
    Preparing,
    /// Land may fast-forward the base to it.
    Ready,
    /// Rebasing onto the base conflicted; the branch is unchanged.
    Conflicts,
    /// No approving review covers it.
    NeedsReview,
    /// No passing gate covers it.
    NeedsGate,
    GateFailed,
    /// The base moved past the tip it was prepared on.
    BaseMoved,
    Failed,
    #[serde(other)]
    Other,
}

/// One round of Land as its host runs it. A repair starts a new round.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LandBrief {
    /// In the order they run: rebase, gate (absent when the session has no gate), land.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<LandStep>,
    /// The gate this round runs or last ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<LandGate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LandStep {
    pub id: LandStepId,
    pub state: LandStepState,
    /// A short fact: the rebased head, the gate attempt, what stopped it. At most 160 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LandStepId {
    Rebase,
    Gate,
    Land,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LandStepState {
    Waiting,
    Running,
    Done,
    Failed,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LandGate {
    /// `G3`, once the attempt is recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<String>,
    /// Absolute path of the gate's log on the host. At most 512 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// The command running, or the one that failed. At most 240 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// 1-based place of `command` among the gate's `of` commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
    /// The log's last lines, oldest first, without terminal sequences: at most 8 lines of at
    /// most 200 bytes. Empty once the gate passed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tail: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExitPhase {
    None,
    Pending,
    Rebasing,
    Verifying,
    Repairing,
    Landing,
    Kept,
    Landed,
    Failed,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExitChoice {
    Keep,
    Land,
    Iterate,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Repair {
    pub round: u32,
    pub of: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Counts {
    pub live: u32,
    pub waiting: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BoardBrief {
    pub open: u32,
    pub blocked: u32,
    pub failed: u32,
    pub proposed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanBrief {
    pub done: u32,
    pub total: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanModeBrief {
    pub phase: PlanModePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// Context preparation is underway; execution has not yet been admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparing: Option<String>,
    /// A monotonically increasing answer-attempt counter within the host instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_epoch: Option<String>,
    /// Identifies the host instance that issued the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_host: Option<String>,
    /// An approval is still being prepared or admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_pending: Option<bool>,
    /// The current review's most recent approval failure, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_error: Option<String>,
    /// Recent failed answers to this review, keyed by the host-local epoch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_failures: Vec<PlanApprovalFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanApprovalFailure {
    pub epoch: String,
    pub error: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanModePhase {
    Planning,
    Review,
    #[serde(other)]
    Other,
}

/// The owner's goal as its host reports it; the app shows it and never judges it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GoalBrief {
    pub state: GoalState,
    /// The owner's words, at most 512 bytes.
    pub objective: String,
    /// Why it waits, paused or stands as it does; at most 256 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Met only: verified by matching evidence, or accepted by the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<GoalCompletion>,
    /// Automatic turns started under the current allowance.
    pub attempts: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalState {
    Active,
    Waiting,
    Paused,
    Met,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalCompletion {
    Verified,
    OwnerAccepted,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostNotice {
    pub id: String,
    pub tone: String,
    /// At most 240 bytes.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// An absent ID means unsupported for this role. A reason means supported but unavailable now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capability {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscription::{BoardCursor, SessionLiveEvent, SessionLiveGap, SubDelta, Topic};
    use serde_json::json;

    // This reader intentionally does not know about the state field.
    #[derive(Debug, PartialEq, Deserialize)]
    struct LegacyPage {
        topic: Topic,
        scope: String,
        epoch: u64,
        generation: Option<u32>,
        events: Vec<SessionLiveEvent>,
        cursor: BoardCursor,
        more: bool,
        gap: Option<SessionLiveGap>,
    }

    #[test]
    fn state_usage_keeps_legacy_wire_fields_and_carries_explicit_unavailability() {
        // A pre-reporting reader only knows the required numeric fields and partial flag;
        // unknown JSON fields are ignored, just as in the previous wire type.
        #[derive(Deserialize)]
        struct LegacyUsage {
            tokens: u64,
            cost_partial: bool,
            context_tokens: u64,
            context_window: u64,
        }

        let mut legacy = json!({
            "mode": "headless", "turn": 7, "open": false, "paused": false,
            "usage": {"tokens": 12000, "cost_usd": 0.09, "cost_partial": true,
                "context_tokens": 28000, "context_window": 200000, "context_percent": 14},
            "queue_total": 0, "children": {"live": 0, "waiting": 0, "total": 0},
            "jobs": {"live": 0, "waiting": 0, "total": 0}
        });
        let mut state: SessionState = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(state.usage.reported, None);
        assert!(state.usage.is_reported());
        // The fixture represents the percentage as an integer; the codec emits a float.
        legacy["usage"]["context_percent"] = json!(14.0);
        assert_eq!(serde_json::to_value(&state).unwrap(), legacy);

        state.usage = UsageBrief {
            reported: Some(false),
            ..UsageBrief::default()
        };
        let wire = serde_json::to_value(&state).unwrap();
        assert_eq!(wire["usage"]["reported"], false);
        let read: SessionState = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(read.usage.reported, Some(false));
        assert!(!read.usage.is_reported());
        let old: LegacyUsage = serde_json::from_value(wire["usage"].clone()).unwrap();
        assert_eq!(
            (old.tokens, old.context_tokens, old.context_window),
            (0, 0, 0)
        );
        assert!(!old.cost_partial);
    }

    #[test]
    fn a_page_without_state_reads_as_unchanged_for_old_and_new_clients() {
        let old = json!({
            "topic": "session", "scope": "A-1", "epoch": 7, "generation": 2,
            "events": [], "cursor": {"rev": 18, "after": null}, "more": false, "gap": null
        });
        let mut page: SubDelta = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&page).unwrap(), old);
        let replacement = SessionState {
            mode: SessionMode::Headless,
            turn: 3,
            open: true,
            ..SessionState::default()
        };
        let SubDelta::Session { state, .. } = &mut page else {
            panic!("expected a live session page");
        };
        assert_eq!(*state, None);
        *state = Some(Box::new(replacement.clone()));
        let current = serde_json::to_value(&page).unwrap();
        assert_eq!(
            serde_json::from_value::<LegacyPage>(old).unwrap(),
            serde_json::from_value::<LegacyPage>(current.clone()).unwrap(),
        );
        let SubDelta::Session { state, .. } = serde_json::from_value(current).unwrap() else {
            panic!("expected a live session page");
        };
        assert_eq!(state, Some(Box::new(replacement)));
    }
}
