//! Build one checked, byte-preserving file replacement without publishing it.
use std::{collections::BTreeSet, fmt::Write as _, path::Path};

use anyhow::{Context, Result, ensure};
use corral_engine::{
    Config,
    config::{
        Slot, automation,
        set::{self, ConfigFile, FileChange},
    },
    refuse,
};
use corral_protocol::config::{
    AutomationTrigger, CHANGE_SET_MAX_EDIT_BYTES, CHANGE_SET_MAX_EDITS,
    CHANGE_SET_MAX_INSTRUCTIONS_BYTES, CHANGE_SET_VERSION, ChangeDiff, ChangeEdit, ChangeEffects,
    ChangeField, ChangePreview, ChangeSet, RunningValue,
};
use toml_edit::{Document, Item, Value};

const MAX_PROFILE_BYTES: usize = 256;
const MAX_CRON_BYTES: usize = 256;

pub(super) fn validate(change_set: &ChangeSet) -> Result<()> {
    ensure!(
        change_set.version == CHANGE_SET_VERSION,
        "invalid: only version {CHANGE_SET_VERSION} change sets are supported"
    );
    ensure!(
        (1..=CHANGE_SET_MAX_EDITS).contains(&change_set.edits.len()),
        "invalid: propose between 1 and {CHANGE_SET_MAX_EDITS} edits"
    );
    let mut running = false;
    let mut agents = BTreeSet::new();
    let mut rules = BTreeSet::new();
    for (index, edit) in change_set.edits.iter().enumerate() {
        let n = index + 1;
        match edit {
            ChangeEdit::LimitsRunning { value } => {
                ensure!(!running, "invalid: limits.running is edited more than once");
                running = true;
                ensure!(
                    value.is_none_or(|value| value > 0 && i64::try_from(value).is_ok()),
                    "invalid: limits.running must be a positive TOML integer or null"
                );
            }
            ChangeEdit::CreateAgent {
                id,
                profile,
                instructions,
            } => {
                ensure!(
                    valid_id(id),
                    "invalid: edit {n} agent ID must match [a-z][a-z0-9_-]{{0,39}}"
                );
                ensure!(
                    agents.insert(id.as_str()),
                    "invalid: edit {n} repeats a proposed agent ID"
                );
                ensure!(
                    !profile.trim().is_empty()
                        && profile.len() <= MAX_PROFILE_BYTES
                        && !profile.chars().any(review_control),
                    "invalid: edit {n} needs a display-safe profile name of at most {MAX_PROFILE_BYTES} bytes"
                );
                ensure!(
                    !instructions.trim().is_empty()
                        && instructions.len() <= CHANGE_SET_MAX_INSTRUCTIONS_BYTES
                        && !instructions
                            .chars()
                            .any(|c| !matches!(c, '\n' | '\t') && review_control(c)),
                    "invalid: edit {n} needs nonblank instructions of at most {CHANGE_SET_MAX_INSTRUCTIONS_BYTES} bytes, without control characters other than LF and tab"
                );
            }
            ChangeEdit::CreateRule {
                id, agent, trigger, ..
            } => {
                ensure!(
                    valid_id(id) && valid_id(agent),
                    "invalid: edit {n} rule and agent IDs must match [a-z][a-z0-9_-]{{0,39}}"
                );
                ensure!(
                    rules.insert(id.as_str()),
                    "invalid: edit {n} repeats a proposed rule ID"
                );
                match trigger {
                    AutomationTrigger::Blocked {} => {}
                    AutomationTrigger::UtcCron { expression } => {
                        ensure!(
                            expression.len() <= MAX_CRON_BYTES
                                && expression.bytes().all(|byte| matches!(byte, b' '..=b'~'))
                                && automation::matches_minute(expression, 0).is_ok(),
                            "invalid: edit {n} cron needs five numeric UTC fields and at most {MAX_CRON_BYTES} bytes"
                        );
                    }
                    AutomationTrigger::UtcInterval {
                        every_hours,
                        anchor,
                    } => {
                        ensure!(
                            (automation::Interval {
                                every_hours: *every_hours,
                                anchor: anchor.clone(),
                            })
                            .schedule()
                            .is_ok(),
                            "invalid: edit {n} needs positive every_hours and a UTC anchor as YYYY-MM-DDTHH:MM:00Z"
                        );
                    }
                }
            }
        }
    }
    for (index, edit) in change_set.edits.iter().enumerate() {
        if let ChangeEdit::CreateRule { agent, .. } = edit {
            ensure!(
                agents.contains(agent.as_str()),
                "invalid: edit {} must reference an agent created in the same proposal",
                index + 1
            );
        }
    }
    let bytes =
        serde_json::to_vec(&change_set.edits).context("encode typed configuration edits")?;
    ensure!(
        bytes.len() <= CHANGE_SET_MAX_EDIT_BYTES,
        "invalid: serialized edits must fit in {CHANGE_SET_MAX_EDIT_BYTES} bytes"
    );
    Ok(())
}

fn valid_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    id.len() <= 40
        && bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

// In addition to ordinary control characters, reject bidi overrides, isolates,
// and separators that can hide or rearrange text in an owner review surface.
fn review_control(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

pub(super) fn build(
    root: &Path,
    files: &[ConfigFile],
    change_set: &ChangeSet,
) -> Result<(FileChange, ChangePreview)> {
    validate(change_set)?;
    let main = files
        .iter()
        .find(|file| file.name == super::MAIN)
        .ok_or_else(existing_invalid)?;
    // Check the base before additions, so a new agent cannot activate an old
    // orphaned rule (even if the combined candidate would otherwise be valid).
    let before = Config::check_files(root, files).map_err(|_| existing_invalid())?;
    let running = change_set.edits.iter().find_map(|edit| match edit {
        ChangeEdit::LimitsRunning { value } => Some(*value),
        _ => None,
    });
    let mut authored = None;
    if let Some(value) = running {
        authored = set::lookup(files, "limits.running")
            .map_err(|_| existing_invalid())?
            .map(|located| located.file);
        ensure!(
            authored.map(|_| before.limits.running) != value,
            "invalid: the requested limits.running override is unchanged"
        );
    }
    // A proposal has exactly one write destination, even when it mixes edits.
    let file = match authored {
        Some(name) => files
            .iter()
            .find(|file| file.name == name)
            .ok_or_else(existing_invalid)?,
        None => main,
    };
    let doc = Document::parse(file.text.as_str()).map_err(|_| unsafe_layout())?;
    let mut text = file.text.clone();
    let newline = newline_style(&text);
    if let Some(value) = running {
        edit_running(&mut text, &doc, value, newline)?;
    }
    let mut diff = Vec::with_capacity(change_set.edits.len());
    let mut rule_enabled = false;
    for (index, edit) in change_set.edits.iter().enumerate() {
        let n = index + 1;
        match edit {
            ChangeEdit::LimitsRunning { value } => {
                diff.push(ChangeDiff::LimitsRunning {
                    field: ChangeField::LimitsRunning,
                    before: running_value(authored.map(|_| before.limits.running)),
                    after: running_value(*value),
                });
            }
            ChangeEdit::CreateAgent {
                id,
                profile,
                instructions,
            } => {
                ensure!(
                    !before.automation.agents.contains_key(id),
                    "invalid: edit {n} agent ID already exists; choose a new ID"
                );
                ensure!(
                    automation::profile_refusal(&before, profile).is_none(),
                    "invalid: edit {n} must choose an existing profile that supports automation"
                );
                check_automation_layout(&doc, "agents")?;
                append_section(
                    &mut text,
                    newline,
                    &format!(
                        "[automation.agents.{id}]{newline}profile = {}{newline}instructions = {}{newline}",
                        Value::from(profile),
                        Value::from(instructions)
                    ),
                );
                diff.push(ChangeDiff::CreateAgent {
                    field: ChangeField::AutomationAgents,
                    id: id.clone(),
                    profile: profile.clone(),
                    instructions: instructions.clone(),
                });
            }
            ChangeEdit::CreateRule {
                id,
                agent,
                enabled,
                trigger,
            } => {
                ensure!(
                    !before.automation.rules.contains_key(id),
                    "invalid: edit {n} rule ID already exists; choose a new ID"
                );
                check_automation_layout(&doc, "rules")?;
                let trigger_assignment = match trigger {
                    AutomationTrigger::Blocked {} => {
                        format!("event = {}", Value::from("blocked"))
                    }
                    AutomationTrigger::UtcCron { expression } => {
                        format!("cron = {}", Value::from(expression.as_str()))
                    }
                    AutomationTrigger::UtcInterval {
                        every_hours,
                        anchor,
                    } => format!(
                        "interval = {{ every_hours = {every_hours}, anchor = {} }}",
                        Value::from(anchor)
                    ),
                };
                append_section(
                    &mut text,
                    newline,
                    &format!(
                        "[automation.rules.{id}]{newline}agent = {}{newline}enabled = {enabled}{newline}{trigger_assignment}{newline}",
                        Value::from(agent)
                    ),
                );
                rule_enabled |= enabled;
                diff.push(ChangeDiff::CreateRule {
                    field: ChangeField::AutomationRules,
                    id: id.clone(),
                    agent: agent.clone(),
                    enabled: *enabled,
                    trigger: trigger.clone(),
                    next_run_utc: None,
                });
            }
        }
    }
    let change = FileChange {
        name: file.name.clone(),
        text: Some(text),
    };
    let candidate = set::apply_changes(files, std::slice::from_ref(&change)).map_err(|_| {
        refuse("The proposal would exceed the saved TOML file size limit. Reduce the edits or use the owner configuration editor.", vec![])
    })?;
    let after = Config::check_files(root, &candidate).map_err(|_| {
        refuse("The candidate did not pass configuration validation. Check the requested edits or use the owner configuration editor.", vec![])
    })?;
    let preview = ChangePreview {
        file: file.name.clone(),
        diff,
        effects: ChangeEffects {
            running_limit_before: before.limits.running,
            running_limit_after: after.limits.running,
            automation_may_schedule_after_save: rule_enabled,
            automation_historical_catch_up: false,
            instruction_scope_enforced: false,
            sync_nudged_after_save: true,
            existing_facts_providers_may_run_after_save: before
                .projects
                .keys()
                .any(|project| before.extension_for_slot(project, Slot::Facts).is_some()),
        },
    };
    Ok((change, preview))
}

/// Enrich a copy for owner review without touching the persisted or approval-bound diff.
pub(super) fn preview_for_review(
    preview: &ChangePreview,
    after_minute: impl Fn(&str) -> Option<i64>,
) -> ChangePreview {
    let mut preview = preview.clone();
    for diff in &mut preview.diff {
        let ChangeDiff::CreateRule {
            id,
            enabled: true,
            trigger:
                AutomationTrigger::UtcInterval {
                    every_hours,
                    anchor,
                },
            next_run_utc,
            ..
        } = diff
        else {
            continue;
        };
        *next_run_utc = after_minute(id).and_then(|minute| {
            automation::Interval {
                every_hours: *every_hours,
                anchor: anchor.clone(),
            }
            .schedule()
            .ok()?
            .next_after(minute)
            .map(|slot| slot.to_string())
        });
    }
    preview
}

fn running_value(authored: Option<usize>) -> RunningValue {
    match authored {
        Some(value) => RunningValue::Explicit { value },
        None => RunningValue::Inherited {
            effective: corral_engine::config::Limits::default().running,
        },
    }
}

fn existing_invalid() -> anyhow::Error {
    refuse(
        "Fix the saved configuration in the owner configuration editor before preparing a proposal.",
        vec![],
    )
}

fn unsafe_layout() -> anyhow::Error {
    refuse(
        "The saved TOML layout cannot be edited safely by this proposal. Use the owner configuration editor.",
        vec![],
    )
}

fn newline_style(text: &str) -> &'static str {
    match text.find('\n') {
        Some(end) if text[..end].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

fn append_section(text: &mut String, newline: &str, section: &str) {
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push_str(newline);
        }
        text.push_str(newline);
    }
    text.push_str(section);
}

fn check_automation_layout(doc: &Document<&str>, collection: &str) -> Result<()> {
    if let Some(item) = doc.get("automation")
        && (item.is_inline_table()
            || item
                .as_table()
                .and_then(|table| table.get(collection))
                .is_some_and(Item::is_inline_table))
    {
        // A separate header cannot extend an inline table in the same file.
        // Explicitly refuse rather than rewriting it or picking a second file.
        return Err(unsafe_layout());
    }
    Ok(())
}

fn edit_running(
    text: &mut String,
    doc: &Document<&str>,
    value: Option<usize>,
    newline: &str,
) -> Result<()> {
    if let Some(limits) = doc.get("limits") {
        let table = limits.as_table_like().ok_or_else(unsafe_layout)?;
        let inline = limits.as_inline_table();
        if let Some(old) = table.get("running") {
            let span = old
                .as_value()
                .and_then(Value::span)
                .ok_or_else(unsafe_layout)?;
            if let Some(value) = value {
                // Even in a quoted, dotted, or inline assignment, preserve
                // everything except the authored integer token.
                text.replace_range(span, &value.to_string());
            } else {
                let first_key = if limits.as_table().is_some_and(|table| table.is_dotted()) {
                    doc.key("limits")
                } else {
                    table.key("running")
                };
                let start = first_key
                    .and_then(|key| key.span())
                    .ok_or_else(unsafe_layout)?
                    .start;
                let assignment = text.get(start..span.end).ok_or_else(unsafe_layout)?;
                if assignment.contains('\n') {
                    return Err(unsafe_layout());
                }
                if let Some(inline) = inline {
                    let braces = inline.span().ok_or_else(unsafe_layout)?;
                    // The only supported item in [limits] is running. Refuse
                    // any unfamiliar inline form rather than guessing separators.
                    let suffix = text
                        .get(span.end..braces.end - 1)
                        .ok_or_else(unsafe_layout)?;
                    if suffix.bytes().any(|byte| !matches!(byte, b' ' | b'\t')) {
                        return Err(unsafe_layout());
                    }
                }
                text.replace_range(start..span.end, "");
            }
        } else if let Some(value) = value {
            if let Some(inline) = inline {
                let opening = inline.span().ok_or_else(unsafe_layout)?.start;
                text.insert_str(opening + 1, &format!(" running = {value} "));
            } else {
                let header = limits
                    .as_table()
                    .filter(|table| !table.is_dotted() && !table.is_implicit())
                    .and_then(|table| table.span())
                    .ok_or_else(unsafe_layout)?;
                if let Some(end) = text[header.end..].find('\n') {
                    text.insert_str(header.end + end + 1, &format!("running = {value}{newline}"));
                } else {
                    write!(text, "{newline}running = {value}{newline}")
                        .context("append running limit")?;
                }
            }
        }
    } else if let Some(value) = value {
        append_section(
            text,
            newline,
            &format!("[limits]{newline}running = {value}{newline}"),
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "proposal_candidate_tests.rs"]
mod tests;
