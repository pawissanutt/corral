//! The edits Who runs what makes that a plain text edit cannot: Build (app)'s explicit No
//! default, the literal `startup.build_profile = ""` (an empty text edit removes the key, which
//! means inherit `startup.profile`), and the Build profile's set's `review_child`, which the
//! engine accepts only when the set lists it among its `children`.

use toml_edit::{Array, Value};

use super::super::configs;
use super::super::document::{self, Path};
use super::Editor;

/// One startup change, applied to the draft as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Writes the empty string at the key, which is not the same as removing it.
    Empty(Path),
    /// Names the set's Build review profile (none: remove it, so Build reviews with `default`),
    /// listing a named one among the set's children. A set whose delegation it inherits from
    /// the set it extends gets a copy of that table first: a set's own `delegation` replaces
    /// its parent's whole.
    ReviewChild {
        set: String,
        profile: Option<String>,
    },
}

impl Change {
    /// The key the change is about: what a refusal names, and where the set's file is found.
    pub fn key(&self) -> Path {
        match self {
            Self::Empty(path) => path.clone(),
            Self::ReviewChild { set, .. } => configs::path(set, &["delegation", "review_child"]),
        }
    }
}

pub(super) fn review_child(
    editor: &mut Editor,
    set: &str,
    profile: Option<&str>,
) -> Result<(), String> {
    editor.edit_section(set, "delegation", |delegation| {
        let Some(profile) = profile else {
            return if delegation.is_some_and(|table| table.contains_key("review_child")) {
                vec![("review_child", None)]
            } else {
                Vec::new()
            };
        };
        let mut edits = vec![("review_child", Some(Value::from(profile)))];
        let mut listed = document::lines(delegation.and_then(|table| table.get("children")));
        if !listed.iter().any(|child| child == profile) {
            listed.push(profile.to_owned());
            let children: Array = listed.into_iter().collect();
            edits.push(("children", Some(Value::Array(children))));
        }
        edits
    })
}
