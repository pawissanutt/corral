//! The sample workspace's `corral.toml`: `config.get` returns its text, comments included, and
//! its revision, and `config.put` checks a candidate as corrald's engine does for the sample's
//! keys, refusing with one problem per key (or a syntax error at its line and column) and
//! leaving the text unchanged, or replaces it and re-projects the settings and project rows
//! from it; `config.check` runs the same check on a draft and changes nothing.

use corral_protocol::config::{
    ConfigCheck, ConfigCheckProblem, ConfigCheckRequest, ConfigRoutePreview,
    ConfigRoutePreviewRequest,
};
use corral_protocol::rows::{ExtensionHealth, SettingsSnapshot};
use corral_types::{ConfigProblem, Refusal};
use serde_json::{Map, Value, json};

use crate::model::Id;
use crate::model::daemon::{Feed, Operation};
use crate::model::settings::document;

/// The sample's file. Every project, profile and device it names is sample data.
pub(super) fn sample(projects: bool) -> String {
    let mut text = String::from(WORKSPACE);
    if projects {
        text.push_str(PROJECTS);
    }
    text.push_str(DAEMON);
    text
}

const WORKSPACE: &str = r#"# corral.toml of the sample workspace: every project, task and device here is sample data.

[limits]
running = 8                  # tasks in Running, Blocked or Review at once

[defaults]
profile = "omp-sol"          # worker profile when nothing else names one
max_rounds = 2
auto_dispatch = false        # start Ready tasks when a slot is free
auto_land = false            # land after gate and review without the owner
branch_prefix = "corral/"

[runner]
mode = "herdr"
herdr_session = "corral"

[sync]
quiet_after_secs = 120
watch_secs = 5

[artifacts]
globs = ["docs/**/records/*", "**/*report*.html"]
max_bytes = 20000000

[harnesses.omp]
command = "omp {prompt_ref}"
model_flag = "--model"
effort_flag = "--thinking"

[harnesses.codex]
command = "codex exec {prompt_ref}"
model_flag = "-m"

[profiles.omp-sol]
harness = "omp"
model = "sol"
effort = "high"

[profiles.omp-sol-review]
harness = "omp"
model = "sol"
effort = "xhigh"

[profiles.codex-terra]
harness = "codex"
model = "terra"

[profiles.pi-luna]
harness = "pi"
model = "luna"
effort = "medium"
config = "coding"            # what its sessions use: [configs.coding]

[mcp.servers.docs]
command = "docs-mcp"

[configs.coding]
mcp = ["docs"]

[configs.coding.delegation]
children = ["pi-luna"]
review_child = "pi-luna"

[[configs.coding.delegation.routes]]
match = "Bounded read-only codebase exploration"
kind = "explore"
profile = "pi-luna"
strategy = "prefer_child"

[configs.scout]
extends = "coding"
mcp = []                     # no MCP server

# Sample automation: the preview never starts an agent.
[automation.agents.triage]
profile = "pi"
instructions = "Read each blocked task's history and comment with the next concrete action."

[automation.rules.on-block]
agent = "triage"
event = "blocked"
enabled = true

[automation.rules.weekday-review]
agent = "triage"
cron = "0 9 * * 1-5"
enabled = true

[automation.rules.monday-plan]
agent = "triage"
cron = "0 9 * * 1"
enabled = true

[automation.rules.board-sweep]
agent = "triage"
cron = "*/30 * * * *"
enabled = true
"#;

const PROJECTS: &str = r#"
[projects.corral]
path = "."
base = "main"
gate = ["just check"]        # each line runs with sh -c in the worktree
reviewer = "omp-sol-review"

[projects.site]
path = "site"
base = "release"
gate = ["bun test"]
reviewer = "omp-sol-review"
profile = "codex-terra"
running = 2

[extensions.codeindex]
projects = ["corral"]        # omit for every project
facts = "codeindex corral-facts"
[extensions.codeindex.tools]
context = { run = "codeindex corral-context", about = "Starting points for this task", record = true }

[extensions.notify]
on = ["blocked", "ready", "landed"]
run = "ntfy publish corral-sample"
"#;

/// What the sample's daemon reports of an extension: `notify` has been failing.
fn health(name: &str, block: &Value) -> ExtensionHealth {
    let shapes = [("tools", "tool"), ("facts", "ask"), ("run", "react")]
        .into_iter()
        .filter(|(key, _)| block.get(key).is_some_and(|value| !value.is_null()))
        .map(|(_, shape)| shape.to_owned())
        .collect();
    let failing = name == "notify";
    ExtensionHealth {
        name: name.to_owned(),
        shapes,
        enabled: block["enabled"].as_bool().unwrap_or(true),
        last_error: failing.then(|| "ntfy: connection refused (exit 1)".to_owned()),
        skipped: if failing { 2 } else { 0 },
    }
}

const DAEMON: &str = r#"
[daemon]                     # read when corrald starts; changing it needs a restart
listen = "127.0.0.1:7778"
web_origin = ["http://127.0.0.1:8080"]
"#;

/// The engine's built-in configuration, as corrald serializes `Config::default()` for the
/// sample's tables.
fn built_in() -> Map<String, Value> {
    let defaults = json!({
        "limits": { "running": 4 },
        "defaults": {
            "base": null, "branch_prefix": "corral/", "max_rounds": 2, "profile": "omp-sol",
            "auto_dispatch": false, "auto_land": false
        },
        "harnesses": {
            "pi": { "command": "corral-pi run {model_args} --prompt-file {prompt_file} --corral {corral}", "model_flag": "--model", "effort_flag": "--effort" },
            "claude": { "command": "claude {model_args} {prompt_ref}", "model_flag": "--model", "effort_flag": "--effort" },
            "omo": { "command": "omo -n {name} {model_args} {prompt_ref}", "model_flag": "--model", "effort_flag": "--effort" },
            "omp": { "command": "omp {model_args} {prompt_ref}", "model_flag": "--model", "effort_flag": "--effort" },
            "generic": { "command": "cat {prompt_file}", "model_flag": null, "effort_flag": null }
        },
        "profiles": {
            "omo": { "harness": "omo" },
            "omp": { "harness": "omp" },
            "claude": { "harness": "claude" },
            "pi": { "harness": "pi" },
            "generic": { "harness": "generic" },
            "omp-sol": { "harness": "omp", "model": "gpt-6.2-sol", "effort": "medium" }
        },
        "runner": { "mode": "herdr" },
        "sync": { "quiet_after_secs": 120, "watch_secs": 5 },
        "artifacts": { "globs": ["docs/**/records/*", "**/*report*.html"], "max_bytes": 20_000_000 }
    });
    match defaults {
        Value::Object(defaults) => defaults,
        _ => Map::new(),
    }
}

/// An unconfigured project resolved against the built-in workspace defaults.
fn project_defaults() -> Map<String, Value> {
    match json!({
        "path": "", "base": null, "gate": [], "reviewer": null, "profile": "omp-sol",
        "running": null, "env": {}, "auto_dispatch": false, "auto_land": false,
        "max_rounds": 2, "branch_prefix": "corral/"
    }) {
        Value::Object(project) => project,
        _ => Map::new(),
    }
}

/// The file's content fingerprint, as corrald states it beside the text.
fn revision(text: &str) -> String {
    super::sample::sha(text, 16)
}

/// The settings snapshot for `text`: the parsed configuration, its revision and the engine's
/// defaults, around the listener and devices `base` carries.
pub(super) fn snapshot(text: &str, base: SettingsSnapshot) -> SettingsSnapshot {
    let config = parsed(text);
    let extensions = config
        .get("extensions")
        .and_then(Value::as_object)
        .map(|blocks| {
            blocks
                .iter()
                .map(|(name, block)| health(name, block))
                .collect()
        })
        .unwrap_or_default();
    SettingsSnapshot {
        config,
        extensions,
        automations: Vec::new(),
        revision: Some(revision(text)),
        built_in_defaults: Some(built_in()),
        project_defaults: Some(project_defaults()),
        problem: None,
        ..base
    }
}

/// The parsed configuration the settings topic carries: the file's keys over the engine's
/// defaults, as corrald serializes its parsed `Config`.
fn parsed(text: &str) -> Map<String, Value> {
    let mut config = document::parse(text)
        .map(|doc| document::json(&doc))
        .unwrap_or_default();
    for (table, keys) in built_in() {
        let Value::Object(keys) = keys else {
            continue;
        };
        let entry = config
            .entry(table)
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(entry) = entry {
            for (key, value) in keys.into_iter().filter(|(_, value)| !value.is_null()) {
                entry.entry(key).or_insert(value);
            }
        }
    }
    config
}

/// Answers `config.get` (no `put`) or `config.put` under `key`, as corrald records a reply.
pub fn config(feed: &mut Feed, key: &Id, put: Option<&str>) {
    let (value, problems) = match put {
        None => (feed.sample_config.clone(), None),
        Some(text) => match check(text) {
            Ok(()) => {
                feed.sample_config = Some(text.to_owned());
                let base = feed.settings.take().unwrap_or_default();
                feed.settings = Some(snapshot(text, base));
                super::rollup::rebuild(feed);
                (Some(text.to_owned()), None)
            }
            Err(problems) => (None, Some(problems)),
        },
    };
    let refusal = problems.map(|problems| {
        let mut reason = String::from("configuration problems:");
        for problem in &problems {
            reason.push_str(&format!("\n{problem}"));
        }
        Refusal {
            reason,
            next: Vec::new(),
            problems: Some(problems),
        }
    });
    feed.operations.insert(
        key.clone(),
        Operation {
            method: if put.is_some() {
                "config.put"
            } else {
                "config.get"
            }
            .into(),
            loading: false,
            value: value.map(|toml| json!({ "revision": revision(&toml), "toml": toml })),
            error: refusal
                .as_ref()
                .map(|refusal| crate::model::daemon::ClientError {
                    code: "refused".into(),
                    message: refusal.reason.clone(),
                }),
            refusal,
        },
    );
}

/// Answers `config.check` under `key` with the check `config.put` runs (`check`), changing
/// nothing: every problem named by its key, a syntax error with its line and column in its
/// words. The sample set is corral.toml alone, so only its draft is checked.
pub fn config_check(feed: &mut Feed, key: &Id, request: &ConfigCheckRequest) {
    let problems: Vec<ConfigCheckProblem> = check(&request.toml)
        .err()
        .unwrap_or_default()
        .into_iter()
        .map(|problem| ConfigCheckProblem {
            message: match (problem.line, problem.column) {
                (Some(line), Some(column)) => {
                    format!("line {line}, column {column}: {}", problem.message)
                }
                _ => problem.message,
            },
            file: problem.file,
            key: problem.key,
        })
        .collect();
    let answer = ConfigCheck {
        ok: problems.is_empty(),
        problems,
    };
    feed.operations.insert(
        key.clone(),
        Operation {
            method: corral_protocol::config::CONFIG_CHECK.into(),
            loading: false,
            value: serde_json::to_value(answer).ok(),
            error: None,
            refusal: None,
        },
    );
}

/// Answers `config.route_preview` under `key` from the request's draft alone, as corrald
/// routes a sample task against the proposed set: the app's mirror of the engine's order
/// (`settings::routing::explain`) over the draft and its listed files, corral's built-in
/// profiles merged in. A draft that does not parse is refused with no steps, as corrald does.
pub fn config_route_preview(feed: &mut Feed, key: &Id, request: &ConfigRoutePreviewRequest) {
    let preview = match document::parse(&request.toml) {
        Err(error) => ConfigRoutePreview {
            steps: Vec::new(),
            profile: None,
            label: None,
            refusal: Some(error),
        },
        Ok(_) => {
            let mut config = parsed(&request.toml);
            for file in request.files.iter().filter(|file| !file.delete) {
                if let Ok(doc) = document::parse(&file.toml) {
                    merge(&mut config, document::json(&doc));
                }
            }
            crate::model::settings::routing::explain(&config, &request.task)
        }
    };
    feed.operations.insert(
        key.clone(),
        Operation {
            method: corral_protocol::config::CONFIG_ROUTE_PREVIEW.into(),
            loading: false,
            value: serde_json::to_value(preview).ok(),
            error: None,
            refusal: None,
        },
    );
}

/// `into` with every key of `from`: objects merge key by key, anything else replaces.
fn merge(into: &mut Map<String, Value>, from: Map<String, Value>) {
    for (key, value) in from {
        match (into.get_mut(&key), value) {
            (Some(Value::Object(inner)), Value::Object(more)) => merge(inner, more),
            (_, value) => {
                into.insert(key, value);
            }
        }
    }
}

const BUILT_IN_HARNESSES: [&str; 5] = ["omo", "omp", "claude", "pi", "generic"];

/// A problem the engine names by key.
fn keyed(key: impl Into<String>, message: impl Into<String>) -> ConfigProblem {
    ConfigProblem {
        key: Some(key.into()),
        message: message.into(),
        line: None,
        column: None,
        file: None,
    }
}

/// A syntax error at its 1-based line and column, as the engine reports one.
fn syntax(text: &str, error: &toml_edit::TomlError) -> ConfigProblem {
    let start = error.span().map_or(0, |span| span.start);
    let before = &text[..text.floor_char_boundary(start)];
    ConfigProblem {
        key: None,
        message: error.message().to_owned(),
        line: Some(before.matches('\n').count() + 1),
        column: Some(
            before
                .rsplit('\n')
                .next()
                .map_or(1, |s| s.chars().count() + 1),
        ),
        file: None,
    }
}

/// The engine's check of the sample's keys: every problem, each naming its key, or the one
/// syntax error.
fn check(text: &str) -> Result<(), Vec<ConfigProblem>> {
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| vec![syntax(text, &error)])?;
    let config = parsed(text);
    // Indexing a `Value` reads a missing key as null; a `Map` index would panic.
    let root = Value::Object(config.clone());
    let table = |key: &str| config.get(key).and_then(Value::as_object);
    let names = |key: &str| table(key).map(|t| t.keys().cloned().collect::<Vec<_>>());
    let profiles = names("profiles").unwrap_or_default();
    let projects = names("projects").unwrap_or_default();
    let harnesses = names("harnesses").unwrap_or_default();
    let mut problems = Vec::new();
    let profile = |name: &Value, field: String, problems: &mut Vec<ConfigProblem>| {
        let name = name.as_str().unwrap_or_default();
        if !profiles.iter().any(|known| known == name) {
            problems.push(keyed(field, format!("unknown profile {name:?}")));
        }
    };
    if root["limits"]["running"].as_u64() == Some(0) {
        problems.push(keyed("limits.running", "must be greater than zero"));
    }
    if !matches!(root["runner"]["mode"].as_str(), Some("process" | "herdr")) {
        problems.push(keyed("runner.mode", "must be process or herdr"));
    }
    if root["defaults"]["base"]
        .as_str()
        .is_some_and(|base| base.trim().is_empty())
    {
        problems.push(keyed("defaults.base", "must not be empty"));
    }
    if let Some(name) = root["defaults"].get("profile") {
        profile(name, "defaults.profile".into(), &mut problems);
    }
    for (name, harness) in table("harnesses").into_iter().flatten() {
        let argv = !harness["acp_argv"].is_null();
        match harness["kind"].as_str() {
            Some("acp") if !argv => problems.push(keyed(
                format!("harnesses.{name}.kind"),
                "kind \"acp\" requires acp_argv",
            )),
            Some(kind) if argv && kind != "acp" => problems.push(keyed(
                format!("harnesses.{name}.kind"),
                "a harness with acp_argv must use kind \"acp\"",
            )),
            _ => {}
        }
        if !argv
            && harness["command"]
                .as_str()
                .is_none_or(|command| command.trim().is_empty())
        {
            problems.push(keyed(
                format!("harnesses.{name}.command"),
                "must not be empty",
            ));
        }
    }
    for (name, entry) in table("profiles").into_iter().flatten() {
        if !entry["acp_mode"].is_null() {
            problems.push(keyed(
                format!("profiles.{name}.acp_mode"),
                format!(
                    "profiles.{name}.acp_mode was removed; run corral-next config migrate-profiles"
                ),
            ));
        }
        let parent = entry["extends"].as_str();
        if let Some(parent) = parent {
            let message = if parent == name {
                Some("cannot extend itself".to_owned())
            } else if !profiles.iter().any(|known| known == parent) {
                Some(format!("unknown profile {parent:?}"))
            } else if !root["profiles"][parent]["extends"].is_null() {
                Some(format!(
                    "cannot extend {parent:?}, which itself extends another profile"
                ))
            } else {
                None
            };
            if let Some(message) = message {
                problems.push(keyed(format!("profiles.{name}.extends"), message));
            }
        }
        let harness = entry["harness"]
            .as_str()
            .or_else(|| root["profiles"][parent.unwrap_or_default()]["harness"].as_str())
            .unwrap_or_default();
        if !harnesses.iter().any(|known| known == harness) && !BUILT_IN_HARNESSES.contains(&harness)
        {
            problems.push(keyed(
                format!("profiles.{name}.harness"),
                format!("unknown harness {harness:?}"),
            ));
        }
    }
    for (name, project) in table("projects").into_iter().flatten() {
        if project["path"].as_str().is_none_or(str::is_empty) {
            problems.push(keyed(format!("projects.{name}.path"), "must not be empty"));
        }
        if project["base"]
            .as_str()
            .is_some_and(|base| base.trim().is_empty())
        {
            problems.push(keyed(format!("projects.{name}.base"), "must not be empty"));
        }
        if project["running"].as_u64() == Some(0) {
            problems.push(keyed(
                format!("projects.{name}.running"),
                "must be greater than zero",
            ));
        }
        for key in ["profile", "reviewer"] {
            if let Some(named) = project.get(key) {
                profile(named, format!("projects.{name}.{key}"), &mut problems);
            }
        }
        let gate = document::lines(document::get(
            &doc,
            &document::Path::entry("projects", name, "gate"),
        ));
        if gate.iter().any(|line| line.trim().is_empty()) {
            problems.push(keyed(
                format!("projects.{name}.gate"),
                "contains an empty line or NUL",
            ));
        }
    }
    for (index, rule) in config
        .get("routing")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        profile(
            rule.get("profile").unwrap_or(&Value::Null),
            format!("routing[{index}].profile"),
            &mut problems,
        );
        if let Some(project) = rule["project"].as_str()
            && !projects.iter().any(|known| known == project)
        {
            problems.push(keyed(
                format!("routing[{index}].project"),
                format!("unknown project {project:?}"),
            ));
        }
    }
    problems.extend(crate::model::settings::automation::preview_problems(&root));
    problems.extend(crate::model::settings::configs::preview_problems(&root));
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automation_preview_reopens_saved_and_paused_rules_and_refuses_a_deleted_agent() {
        use crate::model::Effect;
        use crate::model::settings::{
            State,
            automation::{self, Change},
            editor::Edit,
        };

        let original = sample(true);
        let mut feed = Feed {
            sample_config: Some(original.clone()),
            ..Feed::default()
        };
        let mut state = State::default();
        let run = |state: &mut State, feed: &mut Feed, effects: Vec<Effect>| {
            let [Effect::Config { key, put, .. }] = effects.as_slice() else {
                panic!("expected one config request");
            };
            config(feed, key, put.as_deref());
            state.settle_config(feed);
        };
        let effects = state.open_config();
        run(&mut state, &mut feed, effects);
        state.edit_config(Edit::Automation(Change::AddAgent("helper".into())));
        state.edit_config(Edit::Text(
            automation::path("agents", "helper", "instructions"),
            "Inspect the evidence.\nSummarize it.".into(),
        ));
        state.edit_config(Edit::Automation(Change::AddRule(
            "follow-up".into(),
            "helper".into(),
        )));
        state.edit_config(Edit::Automation(Change::Trigger("follow-up".into(), true)));
        let enabled = automation::path("rules", "follow-up", "enabled");
        state.edit_config(Edit::Switch(enabled.clone(), Some(true)));
        let mut older = super::super::feed(1_800_000_000, String::new(), String::new(), None);
        older.capabilities.clear();
        assert!(older.ready());
        assert!(automation::save_blocked(
            automation::available(&older, false),
            Some(&original),
            &state.config.draft
        ));
        assert!(automation::save_blocked(
            automation::available(&feed, false),
            Some(&original),
            &state.config.draft
        ));
        assert!(!automation::save_blocked(
            automation::available(&feed, true),
            Some(&original),
            &state.config.draft
        ));
        let effects = state.save_config();
        run(&mut state, &mut feed, effects);
        assert!(!state.config.dirty());
        assert!(state.config.draft.contains("# read when corrald starts"));
        assert!(state.config.draft.contains("[extensions.notify]"));

        state = State::default();
        let effects = state.open_config();
        run(&mut state, &mut feed, effects);
        let doc = document::parse(&state.config.draft).unwrap();
        assert_eq!(
            document::get(&doc, &enabled).and_then(|item| item.as_bool()),
            Some(true)
        );
        state.edit_config(Edit::Switch(enabled.clone(), Some(false)));
        let effects = state.save_config();
        run(&mut state, &mut feed, effects);
        let paused = feed.sample_config.clone().unwrap();
        let doc = document::parse(&paused).unwrap();
        assert_eq!(
            document::get(&doc, &enabled).and_then(|item| item.as_bool()),
            Some(false)
        );
        assert!(feed.settings.as_ref().unwrap().automations.is_empty());

        state.edit_config(Edit::Automation(Change::Remove("agents", "helper".into())));
        let effects = state.save_config();
        run(&mut state, &mut feed, effects);
        assert!(state.config.dirty());
        assert!(
            state
                .config
                .reasons_at(&automation::path("rules", "follow-up", "agent"))
                .next()
                .is_some()
        );
        assert_eq!(feed.sample_config.as_deref(), Some(paused.as_str()));
    }

    #[test]
    fn built_in_routing_target_is_reported_and_accepted_without_a_profile_table() {
        let text = "[[routing]]\nprofile = 'omp'\n";
        let settings = snapshot(text, SettingsSnapshot::default());
        assert!(
            settings.built_in_defaults.unwrap()["profiles"]
                .get("omp")
                .is_some()
        );
        assert_eq!(check(text), Ok(()));
    }

    #[test]
    fn the_sample_file_passes_its_own_check_and_an_unknown_profile_is_refused_by_name() {
        assert!(check(&sample(true)).is_ok(), "{:?}", check(&sample(true)));
        let text = sample(true).replace("profile = \"codex-terra\"", "profile = \"nope\"");
        let refused = check(&text).unwrap_err();
        assert_eq!(
            refused,
            [keyed("projects.site.profile", "unknown profile \"nope\"")]
        );
    }
}
