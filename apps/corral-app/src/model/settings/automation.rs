//! Automation entries in the shared configuration draft.
use corral_protocol::app::AUTOMATION_V1;
use corral_types::ConfigProblem;
use jiff::Timestamp;
use serde_json::Value as Json;
use toml_edit::{DocumentMut, Item, Table, Value};

use super::document::{self, Path};
use super::editor::Editor;
use super::form::{Field, Kind as FieldKind};
use super::kinds::{Catalog, Job, Kind};
use crate::model::daemon::{Feed, Link};

pub const UNAVAILABLE: &str =
    "Automation editing needs a connected daemon that supports automation.v1.";
pub const PREVIEW: &str = "Preview: changes only the local sample config. No host execution.";
pub const AUTHORITY: &str = "These agents have your normal PM authority. Firings are not queued: busy, rate-limited and missed firings are skipped.";
pub const AGENT_KEYS: [&str; 2] = ["profile", "instructions"];
pub const RULE_KEYS: [&str; 5] = ["agent", "event", "cron", "interval", "enabled"];
pub const WEEKDAYS: &str = "0 9 * * 1-5";
pub const INTERVAL_HELP: &str = "Interval triggers are read-only here. To create or change one, edit this rule in File; Enabled and Agent still work.";
const INTERVAL_KEYS: [&str; 2] = ["every_hours", "anchor"];
const TRIGGER_KEYS: [&str; 3] = ["event", "cron", "interval"];

pub fn available(feed: &Feed, preview: bool) -> bool {
    preview || (feed.ready() && feed.capabilities.contains(AUTOMATION_V1))
}

pub fn save_blocked(available: bool, saved: Option<&str>, draft: &str) -> bool {
    !available && saved.is_some_and(|saved| changed(saved, draft))
}

fn changed(saved: &str, draft: &str) -> bool {
    if saved == draft {
        return false;
    }
    let subtree = |doc| document::json(&doc).remove("automation");
    match (document::parse(saved), document::parse(draft)) {
        (Ok(saved), Ok(draft)) => subtree(saved) != subtree(draft),
        _ => saved.contains("automation") || draft.contains("automation"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    AddAgent(String),
    AddRule(String, String),
    Remove(&'static str, String),
    Trigger(String, bool),
}

impl Change {
    /// The table the change reads or writes, so a set of files sends it to the file that holds it.
    pub fn scope(&self) -> Path {
        match self {
            Change::AddAgent(_) => Path::of(&["automation", "agents"]),
            Change::AddRule(..) => Path::of(&["automation", "rules"]),
            Change::Remove(section, id) => Path::of(&["automation", section, id]),
            Change::Trigger(id, _) => Path::of(&["automation", "rules", id]),
        }
    }
}

pub fn path(section: &str, id: &str, key: &str) -> Path {
    Path::of(&["automation", section, id, key])
}

/// Whether the rule has an `interval` key of any shape, even a malformed one. The check reads the
/// whole set merged, so a fragment's `interval` counts beside another file's `cron`.
pub fn has_interval(doc: &DocumentMut, id: &str) -> bool {
    document::get(doc, &path("rules", id, "interval")).is_some()
}

/// A rule's interval trigger as the file states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interval {
    pub every_hours: i64,
    pub anchor: String,
}

impl Interval {
    pub fn words(&self) -> String {
        let every = match self.every_hours {
            1 => "hour".to_owned(),
            hours => format!("{hours} hours"),
        };
        format!("Every {every} from {}", self.anchor)
    }
}

/// Checks the supported shape: a positive whole `every_hours` and an `anchor` in the form
/// `YYYY-MM-DDTHH:MM:00Z`, nothing else. The host owns the schedule.
fn interval(
    hours: Option<i64>,
    anchor: Option<&str>,
    unknown: bool,
) -> Result<Interval, &'static str> {
    match (hours, anchor) {
        _ if unknown => Err("An interval holds only every_hours and anchor"),
        (Some(every_hours), Some(anchor))
            if (1..=i64::from(u32::MAX)).contains(&every_hours) && is_utc_minute(anchor) =>
        {
            Ok(Interval {
                every_hours,
                anchor: anchor.to_owned(),
            })
        }
        (Some(every_hours), _) if !(1..=i64::from(u32::MAX)).contains(&every_hours) => {
            Err("every_hours must be a whole number of at least 1")
        }
        (None, _) => Err("every_hours must be a whole number of at least 1"),
        _ => Err("anchor must be a UTC time on a whole minute, such as 2026-02-27T09:00:00Z"),
    }
}

pub(super) fn read_interval(item: &Item) -> Result<Interval, &'static str> {
    let Some(table) = item.as_table_like() else {
        return Err("An interval is a table with every_hours and anchor");
    };
    interval(
        table.get("every_hours").and_then(Item::as_integer),
        table.get("anchor").and_then(Item::as_str),
        table.iter().any(|(key, _)| !INTERVAL_KEYS.contains(&key)),
    )
}

/// A rule's trigger keys that are set; more than one is ambiguous.
fn triggers(doc: &DocumentMut, id: &str) -> Vec<&'static str> {
    TRIGGER_KEYS
        .into_iter()
        .filter(|key| document::get(doc, &path("rules", id, key)).is_some())
        .collect()
}

/// What is wrong with an interval rule's triggers, for the rule's card.
pub fn interval_problem(doc: &DocumentMut, id: &str) -> Option<String> {
    if triggers(doc, id).len() > 1 {
        return Some(
            "This rule sets more than one of event, cron and interval. Use File to keep one."
                .into(),
        );
    }
    let item = document::get(doc, &path("rules", id, "interval"))?;
    read_interval(item)
        .err()
        .map(|why| format!("{why}. Use File to fix it."))
}

fn is_utc_minute(text: &str) -> bool {
    text.len() == 20
        && text.ends_with(":00Z")
        && text
            .parse::<Timestamp>()
            .is_ok_and(|utc| utc.to_string() == text)
}

/// The host's next scheduled slot for `id`, only while it is about the rule as saved: the rule's
/// schedule and enabled state in the draft are the saved ones, and the health snapshot was taken
/// from this live revision. A retained Settings snapshot cannot describe the current next slot.
pub fn next_run(editor: &Editor, feed: &Feed, id: &str) -> Option<String> {
    if feed.link != Link::Up || super::live::standing(feed) != super::live::Standing::Ready {
        return None;
    }
    let settings = feed.settings.as_ref()?;
    if settings.revision.is_none() || settings.revision != editor.revision {
        return None;
    }
    let next = settings
        .automations
        .iter()
        .find(|health| health.rule == id)?
        .next_run_utc
        .as_deref()
        .filter(|next| is_utc_minute(next))?;
    let saved = document::parse(&editor.saved_view()?).ok()?;
    let draft = document::parse(&editor.view()).ok()?;
    let schedule = |doc: &DocumentMut| {
        let get = |key| document::get(doc, &path("rules", id, key));
        if get("enabled").and_then(Item::as_bool) != Some(true)
            || get("event").is_some()
            || get("cron").is_some()
        {
            return None;
        }
        read_interval(get("interval")?).ok()
    };
    (schedule(&saved)? == schedule(&draft)?).then(|| next.to_owned())
}

pub fn names(doc: &DocumentMut, section: &str) -> Vec<String> {
    document::table(doc.as_table(), &Path::of(&["automation", section]).0)
        .into_iter()
        .flat_map(|table| table.iter())
        .filter(|(_, item)| item.is_table_like())
        .map(|(id, _)| id.to_owned())
        .collect()
}

pub fn valid_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    id.len() <= 40
        && bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

pub fn apply(doc: &mut DocumentMut, change: &Change) {
    let (section, id) = match change {
        Change::AddAgent(id) => ("agents", id),
        Change::AddRule(id, _) | Change::Trigger(id, _) => ("rules", id),
        Change::Remove(section, id) => (*section, id),
    };
    let adding = matches!(change, Change::AddAgent(_) | Change::AddRule(..));
    let Some(parent) = document::table_mut(
        doc.as_table_mut(),
        &Path::of(&["automation", section]).0,
        adding,
    ) else {
        return;
    };
    match change {
        Change::Remove(..) => {
            parent.remove(id);
        }
        Change::Trigger(_, cron) if parent.contains_key(id) => {
            let (removed, key, value) = if *cron {
                ("event", "cron", WEEKDAYS)
            } else {
                ("cron", "event", "blocked")
            };
            document::remove(doc, &path(section, id, removed));
            if document::get(doc, &path(section, id, key)).is_none() {
                document::set(doc, &path(section, id, key), Value::from(value));
            }
        }
        _ if adding && valid_id(id) && !parent.contains_key(id) => {
            let mut entry = Table::new();
            match change {
                Change::AddAgent(_) => {
                    entry.insert("profile", toml_edit::value("pi"));
                    entry.insert("instructions", toml_edit::value(""));
                }
                Change::AddRule(_, agent) => {
                    entry.insert("agent", toml_edit::value(agent.as_str()));
                    entry.insert("event", toml_edit::value("blocked"));
                    entry.insert("enabled", toml_edit::value(false));
                }
                _ => return,
            }
            parent.insert(id, Item::Table(entry));
        }
        _ => {}
    }
}

/// The profiles whose harness kind runs automation agents, built-ins included.
pub fn profiles(doc: &DocumentMut, feed: &Feed) -> Vec<String> {
    Catalog::drafted(Some(doc), feed).running(Job::Automation)
}

pub fn field(
    section: &str,
    id: &str,
    key: &str,
    label: &'static str,
    kind: FieldKind,
    note: Option<&'static str>,
) -> Field {
    Field {
        path: path(section, id, key),
        label,
        kind,
        note,
        offers: Vec::new(),
        caption: "",
    }
}

pub fn summary(doc: &DocumentMut, id: &str) -> String {
    let get = |key| document::get(doc, &path("rules", id, key));
    let enabled = get("enabled").and_then(Item::as_bool).unwrap_or(false);
    let agent = get("agent").and_then(Item::as_str).unwrap_or("(no agent)");
    let when = match get("cron").and_then(Item::as_str) {
        _ if triggers(doc, id).len() > 1 => "More than one trigger is set".into(),
        _ if has_interval(doc, id) => match get("interval").map(read_interval) {
            Some(Ok(interval)) => interval.words(),
            _ => "An interval trigger that needs fixing".into(),
        },
        Some(WEEKDAYS) => "At 09:00 UTC on weekdays".into(),
        Some(cron) => format!("When {cron} matches the UTC clock"),
        None if get("event").and_then(Item::as_str) == Some("blocked") => {
            "When a task becomes blocked".into()
        }
        None => "No trigger configured".into(),
    };
    format!(
        "{when}, ask {agent}.{}",
        if enabled { "" } else { " Paused." }
    )
}

/// The live daemon validates the full schema, including cron ranges.
pub fn preview_problems(root: &Json) -> Vec<ConfigProblem> {
    let mut problems = Vec::new();
    let mut problem = |key: String, message: &str| {
        problems.push(ConfigProblem {
            key: Some(key),
            message: message.into(),
            line: None,
            column: None,
            file: None,
        })
    };
    let catalog = Catalog::json(root.as_object().unwrap_or(&serde_json::Map::new()), None);
    let agents = root["automation"]["agents"].as_object();
    for (id, agent) in agents.into_iter().flatten() {
        let profile = agent["profile"].as_str().unwrap_or_default();
        let kind = catalog.profile(profile);
        if kind == Some(Kind::Acp) {
            problem(
                format!("automation.agents.{id}.profile"),
                "ACP automation is unavailable: this host does not provide isolated rule execution and verified activation receipts.",
            );
        } else if !kind.is_some_and(|kind| kind.runs(Job::Automation)) {
            problem(
                format!("automation.agents.{id}.profile"),
                "Choose a named Pi profile",
            );
        }
        if !agent["instructions"]
            .as_str()
            .is_some_and(|s| (1..=8192).contains(&s.trim().len()))
        {
            problem(
                format!("automation.agents.{id}.instructions"),
                "Enter 1–8192 bytes of instructions",
            );
        }
    }
    for (id, rule) in root["automation"]["rules"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if !rule["agent"]
            .as_str()
            .is_some_and(|name| agents.is_some_and(|a| a.contains_key(name)))
        {
            problem(
                format!("automation.rules.{id}.agent"),
                "Choose an existing agent or remove this rule",
            );
        }
        let set = TRIGGER_KEYS.map(|key| !rule[key].is_null());
        if set.into_iter().filter(|set| *set).count() > 1 {
            problem(
                format!("automation.rules.{id}.cron"),
                "Choose one trigger: event, cron or interval",
            );
        } else if let Some(interval_value) = rule.get("interval") {
            let table = interval_value.as_object();
            let read = interval(
                interval_value["every_hours"].as_i64(),
                interval_value["anchor"].as_str(),
                table.is_none_or(|table| {
                    table
                        .keys()
                        .any(|key| !INTERVAL_KEYS.contains(&key.as_str()))
                }),
            );
            if let Err(why) = read {
                problem(format!("automation.rules.{id}.interval"), why);
            }
        } else if !matches!(
            (rule["event"].as_str(), rule["cron"].as_str()),
            (Some("blocked"), None)
        ) && !(rule["event"].is_null()
            && rule["cron"]
                .as_str()
                .is_some_and(|cron| cron.split_whitespace().count() == 5))
        {
            problem(
                format!("automation.rules.{id}.cron"),
                "Choose Task blocked or enter a five-field UTC cron expression",
            );
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule_problems(rule: serde_json::Value) -> Vec<String> {
        let mut rule = rule;
        rule["agent"] = "ops".into();
        preview_problems(&serde_json::json!({
            "automation": {
                "agents": {"ops": {"profile": "pi", "instructions": "Inspect"}},
                "rules": {"sweep": rule},
            }
        }))
        .into_iter()
        .map(|problem| problem.message)
        .collect()
    }

    #[test]
    fn the_supported_interval_is_accepted_and_ambiguous_triggers_are_not() {
        let good = serde_json::json!({"every_hours": 48, "anchor": "2026-02-27T09:00:00Z"});
        assert!(rule_problems(serde_json::json!({"interval": good})).is_empty());
        for rule in [
            serde_json::json!({"interval": good, "cron": "0 9 * * 1-5"}),
            serde_json::json!({"interval": good, "event": "blocked"}),
            serde_json::json!({"event": "blocked", "cron": "0 9 * * 1-5"}),
            serde_json::json!({"interval": {"every_hours": 0, "anchor": "2026-02-27T09:00:00Z"}}),
            serde_json::json!({"interval": {"every_hours": 48, "anchor": "2026-02-30T09:00:00Z"}}),
            serde_json::json!({"interval": {"every_hours": 48, "anchor": "2026-02-27 09:00:00"}}),
            serde_json::json!({"interval": {"every_hours": 48}}),
            serde_json::json!({"interval": {"every_hours": 48, "anchor": "2026-02-27T09:00:00Z", "x": 1}}),
            serde_json::json!({"interval": 48}),
        ] {
            assert_eq!(rule_problems(rule.clone()).len(), 1, "{rule}");
        }
    }

    fn scheduled(draft: &str, revision: &str, next: &str, stale: bool) -> Option<String> {
        use corral_protocol::rows::{AutomationHealth, SettingsSnapshot};
        const SAVED: &str = "[automation.rules.sweep]\nagent = 'ops'\nenabled = true\ninterval = { every_hours = 48, anchor = '2026-02-27T09:00:00Z' }\n";
        let editor = Editor {
            saved: Some(SAVED.into()),
            draft: draft.into(),
            revision: Some("r1".into()),
            ..Editor::default()
        };
        let feed = Feed {
            link: Link::Up,
            topics: [(
                "settings".into(),
                crate::model::daemon::TopicState {
                    stale,
                    ..Default::default()
                },
            )]
            .into(),
            settings: Some(SettingsSnapshot {
                revision: Some(revision.into()),
                automations: vec![AutomationHealth {
                    rule: "sweep".into(),
                    last_at: None,
                    outcome: None,
                    error: None,
                    chat: None,
                    next_run_utc: Some(next.into()),
                }],
                ..SettingsSnapshot::default()
            }),
            ..Feed::default()
        };
        next_run(&editor, &feed, "sweep")
    }

    #[test]
    fn the_next_slot_belongs_only_to_the_saved_matching_rule() {
        let saved = "[automation.rules.sweep]\nagent = 'ops'\nenabled = true # keep enabled\ninterval = { every_hours = 48, anchor = '2026-02-27T09:00:00Z' }\n";
        let next = "2026-03-01T09:00:00Z";
        assert_eq!(scheduled(saved, "r1", next, false).as_deref(), Some(next));
        assert_eq!(
            scheduled(&saved.replace("48", "24"), "r1", next, false),
            None
        );
        assert_eq!(
            scheduled(&saved.replace("true", "false"), "r1", next, false),
            None
        );
        assert_eq!(scheduled(saved, "r2", next, false), None);
        assert_eq!(scheduled(saved, "r1", "tomorrow", false), None);
        assert_eq!(scheduled(saved, "r1", next, true), None);
        let agent = saved.replace("'ops'", "'other'");
        assert_eq!(scheduled(&agent, "r1", next, false).as_deref(), Some(next));
    }

    #[test]
    fn acp_override_named_pi_is_not_an_automation_profile() {
        let doc = "[harnesses.pi]\nacp_argv = ['agy','acp']\n[profiles.triage]\nharness = 'pi'"
            .parse()
            .unwrap();
        assert!(profiles(&doc, &Feed::default()).is_empty());
        let problems = preview_problems(&serde_json::json!({
            "profiles":{"triage":{"harness":"pi"}}, "harnesses":{"pi":{"acp_argv":["agy","acp"]}},
            "automation":{"agents":{"ops":{"profile":"triage","instructions":"Inspect the board"}}}
        }));
        assert_eq!(problems.len(), 1);
        assert_eq!(
            problems[0].key.as_deref(),
            Some("automation.agents.ops.profile")
        );
    }

    /// Only a profile on the harness named `pi` was offered, so a user harness wrapping
    /// corral-pi with `kind = "pi"` could not run an automation agent.
    #[test]
    fn a_profile_on_a_user_pi_kind_harness_is_offered_for_automation() {
        let doc = "[harnesses.wrapped]\nkind = 'pi'\ncommand = 'corral-pi run {model_args}'\n[profiles.triage]\nharness = 'wrapped'\n[profiles.shell]\nharness = 'claude'"
            .parse()
            .unwrap();
        assert_eq!(profiles(&doc, &Feed::default()), ["pi", "triage"]);
    }
}
