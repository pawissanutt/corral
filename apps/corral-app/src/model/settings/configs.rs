//! Settings › Agents › Capability sets: the `[configs.<name>]` tables, each what a Pi profile
//! can use (MCP servers, skills, hosted tools, children), applied only through a profile whose
//! `config` names it. The form edits a set's keys in place in the engine's notation
//! (`configs.main.delegation.children`, `configs.main.delegation.routes[0].profile`); the
//! listing says which profiles use each set, what it extends, its MCP servers, children and
//! delegation hints (the `delegation.routes`, which the parent agent reads: guidance, not
//! rules). Skills switches and hosted tools routes are draft edits of the set's `skills` and
//! `hosted_tools` keys (`editor/caps.rs`), sent with Save, under `config.configs.v1`; listing
//! the skills and a route's models still asks corrald, naming a saved config
//! (`skills_listing`, `models_listing`). A set without delegation gets one with
//! `RouteEdit::AddDelegation`.

use corral_protocol::config::CONFIG_CONFIGS_V1;
use corral_types::ConfigProblem;
use serde_json::Value as Json;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value};

use super::document::{self, Path, Seg};
use super::editor::caps::{HOSTED_TOOLS, SKILLS};
use super::editor::{Editor, Part};
use super::form::{Field, Group, Kind};
use crate::model::daemon::Feed;

pub const ROOT: &str = "configs";
pub const NOTE: &str = "A capability set is which MCP servers, skills, hosted tools and children a Pi profile gets. A profile without one gets none of them.";
pub const EMPTY: &str =
    "No capability sets: no profile uses MCP servers, user skills, hosted tools or children.";
/// Under a set whose skills cannot be listed yet: no saved config has its skill folders.
pub const UNLISTED: &str = "Skills list once this set is saved: no saved capability set has its skill folders (skills.user_dirs) yet. Its switches still edit the draft.";
/// Above a set's delegation hints, which are not matched by the engine.
pub const HINTS: &str = "Delegation hints";
pub const HINTS_NOTE: &str = "The parent agent reads these in order; they are guidance, not rules.";
/// Where a set has no `delegation` table.
pub const NO_DELEGATION: &str = "No delegation table: sessions with this set get no task tool.";
/// The button beside it, which adds an empty one.
pub const ADD_DELEGATION: &str = "Add delegation";
pub const TOO_OLD: &str =
    "This daemon is too old for per-config skills and hosted tools. Update corrald.";

/// Why the per-config panels cannot show: a connected daemon without `config.configs.v1`.
pub fn too_old(feed: &Feed) -> Option<&'static str> {
    (feed.ready() && !feed.capable(CONFIG_CONFIGS_V1)).then_some(TOO_OLD)
}

const KEYS: [&str; 2] = ["extends", "mcp"];
const DELEGATION_KEYS: [&str; 4] = ["children", "default_child", "review_child", "mode"];
const ROUTE_KEYS: [&str; 4] = ["match", "kind", "profile", "strategy"];

fn label(key: &str) -> &'static str {
    match key {
        "extends" => "Extends",
        "mcp" => "MCP servers",
        "children" => "Child profiles",
        "default_child" => "Default child",
        "review_child" => "Reviewer child",
        "mode" => "Delegation style",
        "skills" => "Skills",
        "disabled" => "Switched-off skills",
        "hosted_tools" => "Hosted tools",
        "web_search" => "Web search",
        "image_gen" => "Image generation",
        "match" => "Hint: when",
        "kind" => "Hint kind",
        "profile" => "Hint profile",
        "strategy" => "Hint strategy",
        _ => "Value",
    }
}

/// `configs.<name>.<keys…>`.
pub fn path(name: &str, keys: &[&str]) -> Path {
    let mut path = Path::of(&[ROOT, name]);
    path.0
        .extend(keys.iter().map(|key| Seg::Key((*key).to_owned())));
    path
}

/// The routes array: `configs.<name>.delegation.routes`.
fn routes_path(name: &str) -> Path {
    path(name, &["delegation", "routes"])
}

/// `configs.<name>.delegation.routes[index].<key>`.
pub fn route(name: &str, index: usize, key: &str) -> Path {
    let mut path = routes_path(name);
    path.0.push(Seg::Index(index));
    path.0.push(Seg::Key(key.to_owned()));
    path
}

/// Whether the set has a `delegation` table, its own or the one it extends (inherited whole);
/// without one its sessions get no `task` tool.
pub fn has_delegation(doc: &DocumentMut, name: &str) -> bool {
    super::resolved::config_item(doc, name, "delegation")
        .is_some_and(|(_, item)| item.is_table_like())
}

pub fn route_count(doc: &DocumentMut, name: &str) -> usize {
    match document::get(doc, &routes_path(name)) {
        Some(Item::ArrayOfTables(routes)) => routes.len(),
        Some(Item::Value(Value::Array(routes))) => routes.len(),
        _ => 0,
    }
}

/// One change to a config's delegation routes, which match in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteEdit {
    /// A route after the others: an explore route to the default child, its text still blank.
    Add,
    Remove(usize),
    /// An empty `delegation` table for a set that has none (its header shown though empty), so
    /// its sessions get the `task` tool.
    AddDelegation,
}

pub fn edit_routes(doc: &mut DocumentMut, name: &str, edit: &RouteEdit) {
    if *edit == RouteEdit::AddDelegation {
        if document::get(doc, &path(name, &["delegation"])).is_none()
            && let Some(set) = document::table_mut(doc.as_table_mut(), &path(name, &[]).0, true)
        {
            set.insert("delegation", Item::Table(Table::new()));
        }
        return;
    }
    let Some(delegation) =
        document::table_mut(doc.as_table_mut(), &path(name, &["delegation"]).0, true)
    else {
        return;
    };
    match edit {
        RouteEdit::Add => {
            let mut route = Table::new();
            for (key, value) in [
                ("match", ""),
                ("kind", "explore"),
                ("profile", "default"),
                ("strategy", "when_delegating"),
            ] {
                route.insert(key, toml_edit::value(value));
            }
            match delegation.get_mut("routes") {
                Some(Item::ArrayOfTables(routes)) => routes.push(route),
                Some(Item::Value(Value::Array(routes))) => {
                    routes.push(Value::InlineTable(route.into_inline_table()));
                }
                _ => {
                    let mut routes = ArrayOfTables::new();
                    routes.push(route);
                    delegation.insert("routes", Item::ArrayOfTables(routes));
                }
            }
        }
        RouteEdit::Remove(index) => match delegation.get_mut("routes") {
            Some(Item::ArrayOfTables(routes)) if *index < routes.len() => {
                routes.remove(*index);
            }
            Some(Item::Value(Value::Array(routes))) if *index < routes.len() => {
                routes.remove(*index);
            }
            _ => {}
        },
        RouteEdit::AddDelegation => {}
    }
}

fn text(path: Path, key: &str, note: &'static str) -> Field {
    Field {
        path,
        label: label(key),
        kind: Kind::Text,
        note: Some(note),
        offers: Vec::new(),
        caption: "",
    }
}

fn lines(doc: &DocumentMut, path: Path, key: &str, add: &'static str, note: &'static str) -> Field {
    let count = document::lines(document::get(doc, &path)).len();
    Field {
        kind: Kind::Lines { count, add },
        ..text(path, key, note)
    }
}

fn offer(mut field: Field, caption: &'static str, offers: Vec<String>) -> Field {
    field.caption = caption;
    field.offers = offers;
    field
}

/// The chosen config's fields: what it extends and its MCP servers, its delegation, then one
/// group per route (`rule` its place, for Remove).
pub fn groups(doc: &DocumentMut, name: &str) -> Vec<Group> {
    let others = document::names(doc, ROOT)
        .into_iter()
        .filter(|other| other != name)
        .collect();
    let children = document::lines(document::get(doc, &path(name, &["delegation", "children"])));
    let mut targets = children.clone();
    targets.push("default".into());
    let mut groups = vec![
        Group {
            title: None,
            rule: None,
            fields: vec![
                offer(
                    text(
                        path(name, &["extends"]),
                        "extends",
                        "One config that extends no other: each key it sets applies where this config sets none, replaced whole.",
                    ),
                    "Configs",
                    others,
                ),
                lines(
                    doc,
                    path(name, &["mcp"]),
                    "mcp",
                    "Add server",
                    "Names from [mcp.servers]. Empty means no server.",
                ),
            ],
        },
        Group {
            title: Some("Delegation".into()),
            rule: None,
            fields: vec![
                lines(
                    doc,
                    path(name, &["delegation", "children"]),
                    "children",
                    "Add child",
                    "Pi profiles a session of this config can start as children.",
                ),
                offer(
                    text(
                        path(name, &["delegation", "default_child"]),
                        "default_child",
                        "One of the children; unset, a route or the parent names one.",
                    ),
                    "Child profiles",
                    children.clone(),
                ),
                offer(
                    text(
                        path(name, &["delegation", "review_child"]),
                        "review_child",
                        "One of the children, asked for reviews.",
                    ),
                    "Child profiles",
                    children,
                ),
                offer(
                    text(
                        path(name, &["delegation", "mode"]),
                        "mode",
                        "standard or proactive.",
                    ),
                    "Modes",
                    vec!["standard".into(), "proactive".into()],
                ),
            ],
        },
    ];
    for index in 0..route_count(doc, name) {
        let at = |key| route(name, index, key);
        groups.push(Group {
            title: Some(format!("Hint {}", index + 1)),
            rule: Some(index),
            fields: vec![
                text(
                    at("match"),
                    "match",
                    "What work this route is for, in words; not blank.",
                ),
                offer(
                    text(at("kind"), "kind", "explore or slice."),
                    "Kinds",
                    vec!["explore".into(), "slice".into()],
                ),
                offer(
                    text(at("profile"), "profile", "One of the children, or default."),
                    "Child profiles",
                    targets.clone(),
                ),
                offer(
                    text(
                        at("strategy"),
                        "strategy",
                        "when_delegating or prefer_child.",
                    ),
                    "Strategies",
                    vec!["when_delegating".into(), "prefer_child".into()],
                ),
            ],
        });
    }
    groups
}

/// Every key of every config a refusal can name.
pub fn anchors(doc: &DocumentMut) -> Vec<Path> {
    let mut anchors = Vec::new();
    for name in document::names(doc, ROOT) {
        anchors.push(path(&name, &[]));
        anchors.extend(KEYS.iter().map(|key| path(&name, &[key])));
        anchors.push(path(&name, &[SKILLS, "disabled"]));
        anchors.extend(
            ["web_search", "image_gen"]
                .iter()
                .map(|key| path(&name, &[HOSTED_TOOLS, key])),
        );
        anchors.extend(
            DELEGATION_KEYS
                .iter()
                .map(|key| path(&name, &["delegation", key])),
        );
        for index in 0..route_count(doc, &name) {
            let mut at = routes_path(&name);
            at.0.push(Seg::Index(index));
            anchors.push(at);
            anchors.extend(ROUTE_KEYS.iter().map(|key| route(&name, index, key)));
        }
    }
    anchors
}

/// Where a key under `configs` shows: the Configs part, its config and the field's label.
pub fn locate(keys: &[&Seg]) -> Option<(Part, Option<String>, Option<&'static str>)> {
    let [_, Seg::Key(name), rest @ ..] = keys else {
        return None;
    };
    let key = match rest {
        [] => None,
        [Seg::Key(key)] | [Seg::Key(_), Seg::Key(key)] => Some(label(key)),
        [.., Seg::Index(_)] => Some("Hint"),
        [.., Seg::Key(key)] => Some(label(key)),
    };
    Some((Part::Configs, Some(name.clone()), key))
}

/// The config the Configs part shows: the one chosen, else the first.
pub fn chosen(editor: &Editor) -> Option<String> {
    let names = names(&editor.view());
    editor
        .chosen
        .get(&Part::Configs)
        .filter(|name| names.contains(name))
        .or_else(|| names.first())
        .cloned()
}

/// The chosen config once corrald has it saved: skills and hosted tools act only on a config
/// the daemon knows, and refuse any other.
pub fn saved_choice(editor: &Editor) -> Option<String> {
    let name = chosen(editor)?;
    let saved = editor.saved_view()?;
    names(&saved).contains(&name).then_some(name)
}

/// The value `set` has at `section.key`, its own section or the one it inherits whole.
fn effective<'a>(doc: &'a DocumentMut, set: &'a str, section: &str, key: &str) -> Option<&'a Item> {
    super::resolved::config_item(doc, set, section)?
        .1
        .as_table_like()?
        .get(key)
}

/// The skills `set` turns off in the draft (`skills.disabled`, its own or inherited).
pub fn disabled_skills(doc: &DocumentMut, set: &str) -> Vec<String> {
    document::lines(effective(doc, set, SKILLS, "disabled"))
}

/// A hosted tool's route in the draft (`hosted_tools.<tool>`, its own or inherited).
pub fn hosted_route(doc: &DocumentMut, set: &str, tool: &str) -> Option<String> {
    effective(doc, set, HOSTED_TOOLS, tool)
        .and_then(Item::as_str)
        .map(str::to_owned)
}

/// The skill folders `set` adds (`skills.user_dirs`), which with the project decide what the
/// catalog lists.
fn user_dirs(doc: &DocumentMut, set: &str) -> Vec<String> {
    document::lines(effective(doc, set, SKILLS, "user_dirs"))
}

/// The saved configs, the one `set` extends first, then the rest in order.
fn saved_candidates(
    editor: &Editor,
    set: &str,
    draft: &DocumentMut,
) -> Option<(DocumentMut, Vec<String>)> {
    let saved = document::parse(&editor.saved_view()?).ok()?;
    let mut names = document::names(&saved, ROOT);
    let parent = document::get(draft, &path(set, &["extends"])).and_then(Item::as_str);
    for first in [parent, Some(set)].into_iter().flatten() {
        if let Some(at) = names.iter().position(|name| name == first) {
            let name = names.remove(at);
            names.insert(0, name);
        }
    }
    Some((saved, names))
}

/// The saved config to list `set`'s skills against: corrald lists only a config it has saved,
/// and the list depends on nothing of it but its skill folders, so the set itself when saved
/// with the folders it has in the draft, else a saved config with the same folders (the one it
/// extends first); none when no saved config has them. Which skills are on is read from the
/// draft, not the list.
pub fn skills_listing(editor: &Editor, set: &str) -> Option<String> {
    let draft = document::parse(&editor.view()).ok()?;
    let wanted = user_dirs(&draft, set);
    let (saved, names) = saved_candidates(editor, set, &draft)?;
    names
        .into_iter()
        .find(|name| user_dirs(&saved, name) == wanted)
}

/// The saved config to list a hosted tool's models under: the list depends only on the host's
/// provider login, and corrald asks for a config it knows; the set itself when saved, else the
/// one it extends, else the first saved.
pub fn models_listing(editor: &Editor, set: &str) -> Option<String> {
    let draft = document::parse(&editor.view()).ok()?;
    saved_candidates(editor, set, &draft)?.1.into_iter().next()
}

fn names(text: &str) -> Vec<String> {
    document::parse(text)
        .map(|doc| document::names(&doc, ROOT))
        .unwrap_or_default()
}

/// One config as the listing says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub name: String,
    pub used_by: Vec<String>,
    pub extends: Option<String>,
    pub mcp: Vec<String>,
    pub children: Vec<String>,
    pub routes: usize,
}

impl Summary {
    pub fn line(&self) -> String {
        let mut parts = vec![if self.used_by.is_empty() {
            "Used by no profile".to_owned()
        } else {
            format!("Used by {}", self.used_by.join(", "))
        }];
        if let Some(parent) = &self.extends {
            parts.push(format!("extends {parent}"));
        }
        parts.push(match self.mcp.as_slice() {
            [] => "no MCP server".into(),
            servers => format!("MCP {}", servers.join(", ")),
        });
        parts.push(match self.children.as_slice() {
            [] => "no children".into(),
            children => format!("children {}", children.join(", ")),
        });
        parts.push(match self.routes {
            0 => "no delegation hints".into(),
            1 => "1 delegation hint".into(),
            n => format!("{n} delegation hints"),
        });
        parts.join(" · ")
    }
}

/// Every config with the profiles that use it (their own `config`, or the one of the profile
/// they extend when they set none).
pub fn summaries(doc: &DocumentMut) -> Vec<Summary> {
    let profile = |name: &str, key: &str| {
        document::get(doc, &Path::entry("profiles", name, key))
            .and_then(Item::as_str)
            .map(str::to_owned)
    };
    let profiles = document::names(doc, "profiles");
    let uses = |profile_name: &str| {
        profile(profile_name, "config").or_else(|| {
            let parent = profile(profile_name, "extends")?;
            profile(&parent, "extends")
                .is_none()
                .then(|| profile(&parent, "config"))?
        })
    };
    document::names(doc, ROOT)
        .into_iter()
        .map(|name| Summary {
            used_by: profiles
                .iter()
                .filter(|profile| uses(profile).as_deref() == Some(name.as_str()))
                .cloned()
                .collect(),
            extends: document::get(doc, &path(&name, &["extends"]))
                .and_then(Item::as_str)
                .map(str::to_owned),
            mcp: document::lines(document::get(doc, &path(&name, &["mcp"]))),
            children: document::lines(document::get(
                doc,
                &path(&name, &["delegation", "children"]),
            )),
            routes: route_count(doc, &name),
            name,
        })
        .collect()
}

fn keyed(key: String, message: String) -> ConfigProblem {
    ConfigProblem {
        file: None,
        key: Some(key),
        message,
        line: None,
        column: None,
    }
}

/// The engine's checks of config names, for the sample preview: a profile's config, a config's
/// parent and MCP servers, and its children and routes.
pub fn preview_problems(root: &Json) -> Vec<ConfigProblem> {
    let names = |value: &Json| -> Vec<String> {
        value
            .as_object()
            .map(|table| table.keys().cloned().collect())
            .unwrap_or_default()
    };
    let words = |value: &Json| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
    };
    let configs = names(&root[ROOT]);
    let servers = names(&root["mcp"]["servers"]);
    let profiles = names(&root["profiles"]);
    let mut problems = Vec::new();
    for profile in &profiles {
        if let Some(config) = root["profiles"][profile]["config"].as_str()
            && !configs.iter().any(|known| known == config)
        {
            problems.push(keyed(
                format!("profiles.{profile}.config"),
                format!("unknown config {config:?}"),
            ));
        }
    }
    for name in &configs {
        let entry = &root[ROOT][name];
        let at = |key: &str| format!("configs.{name}.{key}");
        if let Some(parent) = entry["extends"].as_str()
            && !configs.iter().any(|known| known == parent)
        {
            problems.push(keyed(at("extends"), format!("unknown config {parent:?}")));
        }
        for server in words(&entry["mcp"]) {
            if !servers.contains(&server) {
                problems.push(keyed(at("mcp"), format!("unknown MCP server {server:?}")));
            }
        }
        let delegation = &entry["delegation"];
        let children = words(&delegation["children"]);
        for child in &children {
            if !profiles.contains(child) {
                problems.push(keyed(
                    at("delegation.children"),
                    format!("unknown profile {child:?}"),
                ));
            }
        }
        let mut named: Vec<(String, &str)> = ["default_child", "review_child"]
            .into_iter()
            .filter_map(|key| Some((at(&format!("delegation.{key}")), delegation[key].as_str()?)))
            .collect();
        for (index, route) in delegation["routes"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(profile) = route["profile"].as_str().filter(|p| *p != "default") {
                named.push((at(&format!("delegation.routes[{index}].profile")), profile));
            }
        }
        for (key, child) in named {
            if !children.iter().any(|known| known == child) {
                problems.push(keyed(key, format!("{child:?} is not in children")));
            }
        }
    }
    problems
}

#[cfg(test)]
#[path = "configs_tests.rs"]
mod tests;
