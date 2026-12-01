//! The explicit fixture's configuration proposals: a dependency scout with an enabled 48-hour
//! rule, and a running limit. A sample chat asked about configuration "proposes" one of them;
//! the review and decision answer here as corrald's would, the first decision staying final.

use corral_protocol::config::{
    AutomationTrigger, ChangeDiff, ChangeEffects, ChangeField, ChangePreview, OwnerDecision,
    ProposalReview, ProposalState, ProposalStatus, RunningValue,
};
use serde_json::Value;

use crate::model::daemon::Feed;
use crate::model::proposal::Request;

pub(super) const SCOUT: &str = "5c07a1d2e3f40516273849aabbccddee";
pub(super) const LIMIT: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";

const EXPIRES: &str = "2026-12-01T13:00:00Z";
const BASE: &str = "sample-base-7d3e9a1c4b2f";
const CANDIDATE: &str = "sample-cand-0e5b8c2d1a47";

/// The shell call a sample chat makes to propose: its arguments and output lines.
pub(super) fn proposed(asked: &str) -> (String, Vec<String>) {
    let id = if asked.to_ascii_lowercase().contains("limit") {
        LIMIT
    } else {
        SCOUT
    };
    (
        // A shell call's arguments, as a host records them.
        serde_json::json!({"command": "corral-next config propose --file /tmp/corral-proposal.json"})
            .to_string(),
        vec![
            format!("{id}: pending (awaiting owner review)"),
            format!("  expires: {EXPIRES}"),
        ],
    )
}

pub(super) fn execute(feed: &mut Feed, request: &Request) -> Result<Value, String> {
    let value = match request {
        Request::Review { id } => serde_json::to_value(review(feed, id)?),
        Request::Decide { id, decision } => {
            review(feed, id)?;
            let state = feed
                .sample_proposals
                .entry(id.clone())
                .or_insert(match decision {
                    OwnerDecision::Apply => ProposalState::Saved,
                    OwnerDecision::Reject => ProposalState::Rejected,
                });
            serde_json::to_value(status(id, *state))
        }
    };
    value.map_err(|error| error.to_string())
}

fn status(id: &str, state: ProposalState) -> ProposalStatus {
    ProposalStatus {
        id: id.to_owned(),
        state,
        expires_at: EXPIRES.into(),
        saved_revision: (state == ProposalState::Saved).then(|| CANDIDATE.to_owned()),
    }
}

fn review(feed: &Feed, id: &str) -> Result<ProposalReview, String> {
    let state = feed
        .sample_proposals
        .get(id)
        .copied()
        .unwrap_or(ProposalState::Pending);
    let scout = match id {
        SCOUT => true,
        LIMIT => false,
        _ => return Err("No retained proposal has that ID.".into()),
    };
    let diff = if scout {
        vec![
            ChangeDiff::CreateAgent {
                field: ChangeField::AutomationAgents,
                id: "dep-scout".into(),
                profile: "pi".into(),
                instructions: "Sample instructions. Every run, check corral and site for upstream dependency updates.\n\n1. Compare each lockfile's direct dependencies with their latest releases.\n2. Search Backlog for an open task about the same update before filing; never file a duplicate.\n3. File one Backlog task per update worth taking, with the changelog link.\n4. Send one Inbox handoff summarising what you filed and what you skipped.\n\nDo not upgrade anything, open pull requests or change configuration.".into(),
            },
            ChangeDiff::CreateRule {
                field: ChangeField::AutomationRules,
                id: "dep-scout-48h".into(),
                agent: "dep-scout".into(),
                enabled: true,
                trigger: AutomationTrigger::UtcInterval {
                    every_hours: 48,
                    anchor: "2026-12-01T09:00:00Z".into(),
                },
                next_run_utc: Some("2026-12-03T09:00:00Z".into()),
            },
        ]
    } else {
        vec![ChangeDiff::LimitsRunning {
            field: ChangeField::LimitsRunning,
            before: RunningValue::Inherited { effective: 4 },
            after: RunningValue::Explicit { value: 6 },
        }]
    };
    Ok(ProposalReview {
        status: status(id, state),
        base_revision: BASE.into(),
        candidate_revision: CANDIDATE.into(),
        preview: ChangePreview {
            file: "corral.toml".into(),
            diff,
            effects: ChangeEffects {
                running_limit_before: 4,
                running_limit_after: if scout { 4 } else { 6 },
                automation_may_schedule_after_save: scout,
                automation_historical_catch_up: false,
                instruction_scope_enforced: false,
                sync_nudged_after_save: true,
                existing_facts_providers_may_run_after_save: true,
            },
        },
    })
}
