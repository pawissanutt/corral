//! What the review sheet and a conversation's dock line say about one proposal, read only from
//! the daemon's review and this device's decision: the state, a bounded summary, every change
//! whole (an agent's full instructions included), the effects of saving, what the instructions
//! ask as against what is enforced, the projects they name, and the saved receipt.

use corral_protocol::config::{
    AutomationTrigger, ChangeDiff, ChangeEffects, OwnerDecision, ProposalReview, ProposalState,
    RunningValue,
};

use crate::model::daemon::Feed;
use crate::model::hue::Hue;

use super::{State, decidable, decided, review, state_word};

/// Summary lines past this many fold into `+n more` (the changes below list every one).
const SUMMARY_MAX: usize = 4;

/// A conversation's dock line for one proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub id: String,
    pub text: String,
    pub hue: Hue,
}

/// The review sheet of the open proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub id: String,
    pub body: SheetBody,
    pub decide: Decide,
    /// Where this device's decision stands, once one was sent.
    pub decision: Option<(String, Hue)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetBody {
    Loading,
    Failed(String),
    Shown(Box<Shown>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub state: (String, Hue),
    pub summary: Vec<String>,
    pub file: String,
    pub changes: Vec<Change>,
    pub effects: Vec<String>,
    /// What the instructions ask, as against what is enforced.
    pub scope: Vec<String>,
    pub receipt: Vec<String>,
    pub revisions: String,
}

/// One change, whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub title: String,
    pub facts: Vec<(String, String)>,
    /// An agent's full instructions, drawn as text.
    pub instructions: Option<String>,
}

/// Whether Apply and Reject are offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decide {
    Offered,
    /// A decision is on its way.
    Sending,
    /// The proposal is not pending (or not read yet): nothing to decide.
    Closed,
}

pub fn sheet(state: &State, feed: &Feed) -> Option<Sheet> {
    let id = state.open.clone()?;
    let read = review(state, feed, &id);
    let decision = decided(state, feed, &id);
    let sending = matches!(decision, Some((_, None)));
    let body = match &read {
        None => SheetBody::Loading,
        Some(Err(why)) => SheetBody::Failed(why.clone()),
        Some(Ok(review)) => SheetBody::Shown(Box::new(shown(review, feed))),
    };
    let decide = if sending {
        Decide::Sending
    } else if decidable(state, feed, &id) {
        Decide::Offered
    } else {
        Decide::Closed
    };
    // Once a decision answered, the state line read afresh says where the proposal stands.
    let decision = decision.and_then(|(decision, outcome)| {
        let verb = match decision {
            OwnerDecision::Apply => "Apply",
            OwnerDecision::Reject => "Reject",
        };
        match outcome {
            None => Some((format!("{verb} sent…"), Hue::Worker)),
            Some(Err(why)) => Some((format!("{verb} did not go through: {why}"), Hue::Fail)),
            Some(Ok(_)) => None,
        }
    });
    Some(Sheet {
        id,
        body,
        decide,
        decision,
    })
}

/// The dock line of proposal `id`.
pub fn line(state: &State, feed: &Feed, id: &str) -> Line {
    let short = id.get(..8).unwrap_or(id);
    let (text, hue) = match review(state, feed, id) {
        None => (
            format!("Configuration proposal {short} · reading…"),
            Hue::Neutral,
        ),
        Some(Err(why)) => (format!("Configuration proposal {short} · {why}"), Hue::Held),
        // The line says only where the proposal stands; what it changes shows in the sheet alone.
        Some(Ok(review)) => {
            let changes = match review.preview.diff.len() {
                1 => "1 change".to_owned(),
                n => format!("{n} changes"),
            };
            (
                format!(
                    "Configuration proposal {short} · {} · {changes}",
                    state_word(review.status.state)
                ),
                state_hue(review.status.state),
            )
        }
    };
    Line {
        id: id.to_owned(),
        text,
        hue,
    }
}

fn state_hue(state: ProposalState) -> Hue {
    match state {
        ProposalState::Pending => Hue::You,
        ProposalState::Saved => Hue::Ok,
        ProposalState::Stale => Hue::Held,
        ProposalState::Rejected | ProposalState::Expired => Hue::Neutral,
    }
}

fn shown(review: &ProposalReview, feed: &Feed) -> Shown {
    let status = &review.status;
    let state = match status.state {
        ProposalState::Pending => format!(
            "Waiting for your review · expires {}",
            utc(&status.expires_at)
        ),
        ProposalState::Saved => "Saved".to_owned(),
        ProposalState::Rejected => "Rejected · nothing was saved".to_owned(),
        ProposalState::Expired => "Expired · nothing was saved".to_owned(),
        ProposalState::Stale => "Stale · the configuration changed after this was proposed, so it cannot apply. Ask the assistant for a fresh proposal.".to_owned(),
    };
    let diff = &review.preview.diff;
    let projects = mentioned(
        diff.iter().filter_map(|change| match change {
            ChangeDiff::CreateAgent { instructions, .. } => Some(instructions.as_str()),
            _ => None,
        }),
        feed,
    );
    Shown {
        state: (state, state_hue(status.state)),
        summary: summary(diff),
        file: review.preview.file.clone(),
        changes: diff
            .iter()
            .map(|change| describe(change, status.state, feed))
            .collect(),
        effects: effects(&review.preview.effects),
        scope: scope(diff, &review.preview.effects, &projects),
        receipt: receipt(review),
        revisions: format!(
            "Base revision {} → candidate {}",
            short(&review.base_revision),
            short(&review.candidate_revision)
        ),
    }
}

fn summary(diff: &[ChangeDiff]) -> Vec<String> {
    let mut lines: Vec<String> = diff.iter().map(one_line).collect();
    if lines.len() > SUMMARY_MAX {
        let more = lines.len() - (SUMMARY_MAX - 1);
        lines.truncate(SUMMARY_MAX - 1);
        lines.push(format!("+{more} more changes, each listed below"));
    }
    lines
}

fn one_line(change: &ChangeDiff) -> String {
    match change {
        ChangeDiff::LimitsRunning { before, after, .. } => match after {
            RunningValue::Explicit { value } => {
                format!("Set the running limit {} → {value}", running(before))
            }
            RunningValue::Inherited { effective } => format!(
                "Remove the running limit override {} (back to the default {effective})",
                running(before)
            ),
        },
        ChangeDiff::CreateAgent { id, profile, .. } => {
            format!("Create agent {id} on profile {profile}")
        }
        ChangeDiff::CreateRule {
            id,
            agent,
            enabled,
            trigger,
            ..
        } => format!(
            "Create rule {id} for {agent}, {}, {}",
            if *enabled { "enabled" } else { "disabled" },
            schedule(trigger)
        ),
    }
}

fn describe(change: &ChangeDiff, state: ProposalState, feed: &Feed) -> Change {
    let fact = |label: &str, value: String| (label.to_owned(), value);
    match change {
        ChangeDiff::LimitsRunning { before, after, .. } => Change {
            title: "limits.running".into(),
            facts: vec![
                fact("Before", running(before)),
                fact("After", running(after)),
                fact("Projects", "every project in this workspace".into()),
            ],
            instructions: None,
        },
        ChangeDiff::CreateAgent {
            id,
            profile,
            instructions,
            ..
        } => Change {
            title: format!("New automation agent {id}"),
            facts: vec![
                fact("Profile", profile.clone()),
                fact("Instructions mention", {
                    let named = mentioned(std::iter::once(instructions.as_str()), feed);
                    if named.is_empty() {
                        "no known project ID (detected by name only)".into()
                    } else {
                        format!("{} (detected by name only)", named.join(", "))
                    }
                }),
            ],
            instructions: Some(instructions.clone()),
        },
        ChangeDiff::CreateRule {
            id,
            agent,
            enabled,
            trigger,
            next_run_utc,
            ..
        } => {
            let mut facts = vec![
                fact("Agent", agent.clone()),
                fact(
                    "Enabled",
                    if *enabled {
                        "yes".into()
                    } else {
                        "no (saved off; nothing runs until it is enabled)".into()
                    },
                ),
                fact("Schedule", schedule(trigger)),
            ];
            if *enabled {
                let label = if state == ProposalState::Saved {
                    "First slot after the save"
                } else {
                    "Next run if applied now"
                };
                let value = next_run_utc
                    .as_deref()
                    .map_or_else(|| "not known".to_owned(), utc);
                facts.push(fact(label, value));
            }
            facts.push(fact(
                "Projects",
                "not limited by the rule: the agent works in the workspace".into(),
            ));
            Change {
                title: format!("New automation rule {id}"),
                facts,
                instructions: None,
            }
        }
    }
}

fn effects(effects: &ChangeEffects) -> Vec<String> {
    let mut lines = Vec::new();
    if effects.running_limit_before != effects.running_limit_after {
        lines.push(format!(
            "Up to {} runs at once instead of {}.",
            effects.running_limit_after, effects.running_limit_before
        ));
    }
    if effects.automation_may_schedule_after_save {
        lines.push(if effects.automation_historical_catch_up {
            "After the save an enabled rule can start agent runs on its schedule, including slots it missed.".to_owned()
        } else {
            "After the save an enabled rule can start agent runs on its schedule; slots before the save are not caught up.".to_owned()
        });
    }
    if effects.sync_nudged_after_save {
        lines.push("Saving nudges sync.".into());
    }
    if effects.existing_facts_providers_may_run_after_save {
        lines.push("Facts providers already configured may run after the save.".into());
    }
    lines
}

fn scope(diff: &[ChangeDiff], effects: &ChangeEffects, projects: &[String]) -> Vec<String> {
    let profiles: Vec<&str> = diff
        .iter()
        .filter_map(|change| match change {
            ChangeDiff::CreateAgent { profile, .. } => Some(profile.as_str()),
            _ => None,
        })
        .collect();
    if profiles.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    if !effects.instruction_scope_enforced {
        lines.push(format!(
            "Instructed: what the instructions ask, including any projects they mention ({}). The agent is told this; nothing enforces it.",
            if projects.is_empty() {
                "none".to_owned()
            } else {
                projects.join(", ")
            }
        ));
    }
    lines.push(format!(
        "Enforced: the {} profile's own shell and file permissions and approvals, which this proposal does not change.",
        profiles.join(", ")
    ));
    lines
}

fn receipt(review: &ProposalReview) -> Vec<String> {
    if review.status.state != ProposalState::Saved {
        return Vec::new();
    }
    let mut lines = vec![match &review.status.saved_revision {
        Some(revision) => format!("Saved as revision {}.", short(revision)),
        None => "Saved.".to_owned(),
    }];
    for change in &review.preview.diff {
        if let ChangeDiff::CreateRule {
            id,
            enabled,
            next_run_utc,
            ..
        } = change
        {
            lines.push(match (enabled, next_run_utc) {
                (true, Some(next)) => format!(
                    "Rule {id} is enabled; its first slot after the save is {}. A slot is not a promise that a run starts.",
                    utc(next)
                ),
                (true, None) => format!("Rule {id} is enabled."),
                (false, _) => format!("Rule {id} is saved disabled."),
            });
        }
    }
    lines
}

/// Workspace project IDs `texts` mention as words: a detected mention, not a scope.
fn mentioned<'a>(texts: impl Iterator<Item = &'a str>, feed: &Feed) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for instructions in texts {
        for word in instructions
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
            .filter(|word| !word.is_empty())
        {
            if feed.projects.contains_key(word) && !named.iter().any(|known| known == word) {
                named.push(word.to_owned());
            }
        }
    }
    named
}

fn running(value: &RunningValue) -> String {
    match value {
        RunningValue::Inherited { effective } => format!("{effective} (default)"),
        RunningValue::Explicit { value } => value.to_string(),
    }
}

fn schedule(trigger: &AutomationTrigger) -> String {
    match trigger {
        AutomationTrigger::Blocked {} => "when a task becomes blocked".into(),
        AutomationTrigger::UtcCron { expression } => format!("UTC cron {expression}"),
        AutomationTrigger::UtcInterval {
            every_hours,
            anchor,
        } => format!("every {every_hours} hours from {}", utc(anchor)),
    }
}

/// `2026-02-27T09:00:00Z` as `2026-02-27 09:00 UTC`; anything else as given.
fn utc(at: &str) -> String {
    match at.strip_suffix(":00Z").or_else(|| at.strip_suffix('Z')) {
        Some(rest) if rest.len() >= 16 => format!("{} UTC", rest.replacen('T', " ", 1)),
        _ => at.to_owned(),
    }
}

fn short(revision: &str) -> &str {
    revision.get(..12).unwrap_or(revision)
}
