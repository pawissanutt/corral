//! Capability sets' Skills switches and Hosted tools routes as draft edits: the keys
//! `config.pi_skill_toggle` and `config.pi_hosted_tools` write, made here instead and sent
//! with Save. A skill switched off is named in `configs.<set>.skills.disabled` (on: removed
//! from it); a hosted tool's route is `configs.<set>.hosted_tools.<web_search|image_gen>`, a
//! selector (`off` or `provider/model`) or unset. A set's own `skills` or `hosted_tools`
//! replaces the one it inherits whole, so a set that inherits one gets a copy of it first, as
//! corrald does; a cleared route keeps the set's (possibly empty) table, which still masks the
//! inherited one.

use toml_edit::{DocumentMut, Item, Table, Value};

use super::super::configs;
use super::super::document::{self, Path};
use super::super::resolved::config_item;

/// The skills policy table and the hosted tools table of a set.
pub const SKILLS: &str = "skills";
pub const HOSTED_TOOLS: &str = "hosted_tools";

/// One change to a set's skills or hosted tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Turns the skill `name` on or off in `set`.
    Skill {
        set: String,
        name: String,
        enabled: bool,
    },
    /// Sets a hosted tool's route (`tool` is `web_search` or `image_gen`); none clears it.
    Hosted {
        set: String,
        tool: &'static str,
        selector: Option<String>,
    },
}

impl Change {
    /// The key the change writes: what a refusal names, and where the set's file is found.
    pub fn key(&self) -> Path {
        match self {
            Self::Skill { set, .. } => configs::path(set, &[SKILLS, "disabled"]),
            Self::Hosted { set, tool, .. } => configs::path(set, &[HOSTED_TOOLS, tool]),
        }
    }
}

pub(super) fn apply(doc: &mut DocumentMut, change: &Change) {
    match change {
        Change::Skill { set, name, enabled } => {
            own(doc, set, SKILLS);
            let key = change.key();
            let mut disabled = document::lines(document::get(doc, &key));
            disabled.retain(|held| held != name);
            if !enabled {
                disabled.push(name.clone());
            }
            let mut list = toml_edit::Array::new();
            for name in disabled {
                list.push(name);
            }
            document::set(doc, &key, Value::Array(list));
        }
        Change::Hosted { set, selector, .. } => {
            own(doc, set, HOSTED_TOOLS);
            let key = change.key();
            match selector {
                Some(selector) => document::set(doc, &key, Value::from(selector.as_str())),
                None => document::remove(doc, &key),
            }
        }
    }
}

/// Gives `set` its own `section` table: a copy of the one it inherits, else an empty one, shown
/// with its header even while empty.
fn own(doc: &mut DocumentMut, set: &str, section: &str) {
    if document::get(doc, &configs::path(set, &[section])).is_some() {
        return;
    }
    let mut item = config_item(doc, set, section)
        .filter(|(origin, _)| *origin != set)
        .map(|(_, item)| item.clone())
        .unwrap_or_else(|| Item::Table(Table::new()));
    if let Item::Table(table) = &mut item {
        table.set_position(None);
        table.set_implicit(false);
    }
    let at = configs::path(set, &[]);
    if let Some(table) = document::table_mut(doc.as_table_mut(), &at.0, true) {
        table.insert(section, item);
    }
}
