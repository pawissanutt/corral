//! Effective profile fields and what a Pi capability set supplies, read from the draft.

use serde_json::Value as Json;
use toml_edit::{DocumentMut, Item, TableLike};

use super::document::{self, Path};
use super::editor::{Editor, MAIN};
use super::kinds::{Catalog, Kind};
use super::{configs, form};
use crate::model::daemon::Feed;

const FIELDS: [&str; 10] = [
    "harness",
    "args",
    "model",
    "effort",
    "mode",
    "fallback",
    "service_tier",
    "config",
    "description",
    "extends",
];

/// Where a profile's effective value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Own { file: String },
    Extends(String),
    BuiltIn,
    Unset,
}

/// Profile strings and lists stay distinct, including a list that overrides its parent with [].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Lines(Vec<String>),
}

/// One field of the selected profile, with its key even when the value lives elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub key: Path,
    pub value: Option<Value>,
    pub source: Source,
}

/// Resolves one level of `extends`. A table with a built-in name replaces that profile, it
/// does not merge with it. Unset model or effort is not a claim about what the host launches.
pub fn resolve(editor: &Editor, feed: &Feed, profile: &str) -> Vec<Resolved> {
    let Ok(view) = document::parse(&editor.view()) else {
        return Vec::new();
    };
    let Some(row) = Profile::find(&view, Some(feed), profile) else {
        return Vec::new();
    };
    // The later file wins in the merged draft if a key is temporarily defined twice.
    let files: Vec<_> = editor
        .files
        .iter()
        .rev()
        .map(|file| (file.name.as_str(), file.draft.as_str()))
        .chain([(MAIN, editor.draft.as_str())])
        .filter_map(|(name, text)| Some((name, document::parse(text).ok()?)))
        .collect();
    FIELDS
        .into_iter()
        .map(|field| {
            let key = Path::entry("profiles", profile, field);
            let (value, source) = match row.field(field) {
                Some((value, Origin::Own)) => {
                    let file = files
                        .iter()
                        .find(|(_, doc)| document::get(doc, &key).is_some())
                        .map_or(MAIN, |(name, _)| *name);
                    (Some(value), Source::Own { file: file.into() })
                }
                Some((value, Origin::Extends(parent))) => {
                    (Some(value), Source::Extends(parent.into()))
                }
                Some((value, Origin::BuiltIn)) => (Some(value), Source::BuiltIn),
                None => (None, Source::Unset),
            };
            Resolved { key, value, source }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Table<'a> {
    Draft(&'a dyn TableLike),
    BuiltIn(&'a Json),
}

impl<'a> Table<'a> {
    fn text(self, key: &str) -> Option<&'a str> {
        match self {
            Self::Draft(table) => table.get(key)?.as_str(),
            Self::BuiltIn(row) => row.get(key)?.as_str(),
        }
    }

    fn has(self, key: &str) -> bool {
        match self {
            Self::Draft(table) => table.get(key).is_some_and(|item| !item.is_none()),
            Self::BuiltIn(row) => row.get(key).is_some_and(|value| !value.is_null()),
        }
    }

    fn lines(self, key: &str) -> Option<Vec<String>> {
        let strings = match self {
            Self::Draft(table) => table
                .get(key)?
                .as_array()?
                .iter()
                .map(|value| value.as_str())
                .collect::<Option<Vec<_>>>()?,
            Self::BuiltIn(row) => row
                .get(key)?
                .as_array()?
                .iter()
                .map(Json::as_str)
                .collect::<Option<Vec<_>>>()?,
        };
        Some(strings.into_iter().map(str::to_owned).collect())
    }
}

enum Origin<'a> {
    Own,
    Extends(&'a str),
    BuiltIn,
}

/// One profile and its allowed parent. Who runs what and Capabilities read the same fields.
pub(super) struct Profile<'a> {
    own: Table<'a>,
    parent: Option<(&'a str, Table<'a>)>,
}

impl<'a> Profile<'a> {
    pub(super) fn find(view: &'a DocumentMut, feed: Option<&'a Feed>, name: &str) -> Option<Self> {
        let drafted = view.get("profiles").and_then(Item::as_table_like);
        let built_in = feed.and_then(|feed| form::built_in_table(feed, "profiles"));
        let table = |name: &str| match drafted.and_then(|table| table.get(name)) {
            Some(item) => item.as_table_like().map(Table::Draft),
            None => built_in?
                .get(name)
                .filter(|row| row.is_object())
                .map(Table::BuiltIn),
        };
        let own = table(name)?;
        let parent = own
            .text("extends")
            .filter(|parent| *parent != name)
            .and_then(|name| {
                let parent = table(name)?;
                (!parent.has("extends")).then_some((name, parent))
            });
        Some(Self { own, parent })
    }

    fn effective<T>(
        &self,
        key: &str,
        value: impl Fn(Table<'a>) -> Option<T>,
        empty: impl Fn(&T) -> bool,
    ) -> Option<(T, Origin<'a>)> {
        let own = value(self.own);
        let empty_inherits = matches!(key, "harness" | "args");
        let can_inherit = !matches!(key, "description" | "extends")
            && (!self.own.has(key) || (empty_inherits && own.as_ref().is_some_and(empty)));
        if can_inherit
            && let Some((parent, table)) = self.parent
            && let Some(value) = value(table)
        {
            return Some((value, Origin::Extends(parent)));
        }
        Some((
            own?,
            match self.own {
                Table::Draft(_) => Origin::Own,
                Table::BuiltIn(_) => Origin::BuiltIn,
            },
        ))
    }

    pub(super) fn text(&self, key: &str) -> Option<&'a str> {
        self.effective(key, |table| table.text(key), |text| text.is_empty())
            .map(|(text, _)| text)
    }

    fn field(&self, key: &str) -> Option<(Value, Origin<'a>)> {
        match key {
            "args" | "fallback" => self
                .effective(key, |table| table.lines(key), Vec::is_empty)
                .map(|(value, source)| (Value::Lines(value), source)),
            _ => self
                .effective(key, |table| table.text(key), |text| text.is_empty())
                .map(|(value, source)| (Value::Text(value.into()), source)),
        }
    }
}

/// What a configured Pi profile can use. A non-Pi or unconfigured profile has no set here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Capabilities {
    pub config: Option<String>,
    pub mcp: Vec<String>,
    pub skills: bool,
    /// Tool names enabled by a hosted model route, not a claim about providers or login.
    pub hosted_tools: Vec<String>,
    pub web: bool,
    pub children: Vec<String>,
    pub has_task_tool: bool,
}

/// The profile's Pi capability set. Each settings table, including delegation, replaces its
/// parent's whole table. Without a set, only bundled skills and the host's fixed tools apply.
pub fn capabilities(view: &DocumentMut, profile: &str) -> Capabilities {
    if Catalog::of(Some(view), None).profile(profile) != Some(Kind::Pi) {
        return Capabilities::default();
    }
    let Some(name) = Profile::find(view, None, profile).and_then(|row| row.text("config")) else {
        return Capabilities::default();
    };
    let get = |key| config_item(view, name, key).map(|(_, item)| item);
    let table = |key| get(key).and_then(Item::as_table_like);
    let delegation = table("delegation");
    Capabilities {
        config: Some(name.into()),
        mcp: document::lines(get("mcp")),
        skills: table("skills")
            .is_some_and(|skills| skills.get("enabled").and_then(Item::as_bool) != Some(false)),
        hosted_tools: table("hosted_tools")
            .into_iter()
            .flat_map(TableLike::iter)
            .filter(|(_, item)| {
                item.as_str()
                    .is_some_and(|route| !route.is_empty() && route != "off")
            })
            .map(|(tool, _)| tool.to_owned())
            .collect(),
        web: table("web").is_some(),
        children: document::lines(delegation.and_then(|table| table.get("children"))),
        has_task_tool: delegation.is_some(),
    }
}

/// The config that supplies the whole value at `key`, and the value, with one level of extends.
pub(super) fn config_item<'a>(
    view: &'a DocumentMut,
    config: &'a str,
    key: &str,
) -> Option<(&'a str, &'a Item)> {
    let get = |name, key| document::get(view, &configs::path(name, &[key]));
    if let Some(item) = get(config, key) {
        return Some((config, item));
    }
    let parent = get(config, "extends")?.as_str()?;
    if parent == config || get(parent, "extends").is_some() {
        return None;
    }
    Some((parent, get(parent, key)?))
}

#[cfg(test)]
#[path = "resolved_tests.rs"]
mod tests;
