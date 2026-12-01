//! Capability sets' Skills switches and Hosted tools routes as draft edits: the keys
//! `config.pi_skill_toggle` and `config.pi_hosted_tools` write, made here instead and sent
//! with Save. A skill switched off is named in `configs.<set>.skills.disabled` (on: removed
//! from it); a hosted tool's route is `configs.<set>.hosted_tools.<web_search|image_gen>`, a
//! selector (`off` or `provider/model`) or unset. A set's own `skills` or `hosted_tools`
//! replaces the one it inherits whole, so a set that inherits one gets a copy of it first, as
//! corrald does; a cleared route keeps the set's (possibly empty) table, which still masks the
//! inherited one.

use toml_edit::{Array, Value};

use super::super::configs;
use super::super::document::{self, Path};
use super::Editor;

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

pub(super) fn apply(editor: &mut Editor, change: &Change) -> Result<(), String> {
    match change {
        Change::Skill { set, name, enabled } => editor.edit_section(set, SKILLS, |skills| {
            let mut disabled = document::lines(skills.and_then(|table| table.get("disabled")));
            disabled.retain(|held| held != name);
            if !enabled {
                disabled.push(name.clone());
            }
            let list: Array = disabled.into_iter().collect();
            vec![("disabled", Some(Value::Array(list)))]
        }),
        Change::Hosted {
            set,
            tool,
            selector,
        } => editor.edit_section(set, HOSTED_TOOLS, |_| {
            vec![(*tool, selector.as_deref().map(Value::from))]
        }),
    }
}
