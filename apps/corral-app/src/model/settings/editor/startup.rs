//! The edits Who runs what makes that a plain text edit cannot: Build (app)'s explicit No
//! default, the literal `startup.build_profile = ""` (an empty text edit removes the key, which
//! means inherit `startup.profile`), and the Build profile's set's `review_child`, which the
//! engine accepts only when the set lists it among its `children`.

use toml_edit::{DocumentMut, Item, Value};

use super::super::configs;
use super::super::document::{self, Path};
use super::super::resolved::config_item;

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

pub(super) fn apply(doc: &mut DocumentMut, change: &Change) {
    match change {
        Change::Empty(path) => document::set(doc, path, Value::from("")),
        Change::ReviewChild { set, profile } => review_child(doc, set, profile.as_deref()),
    }
}

fn review_child(doc: &mut DocumentMut, set: &str, profile: Option<&str>) {
    let delegation = configs::path(set, &["delegation"]);
    let key = configs::path(set, &["delegation", "review_child"]);
    if document::get(doc, &delegation).is_none() {
        let inherited = config_item(doc, set, "delegation")
            .filter(|(origin, _)| *origin != set)
            .map(|(_, item)| item.clone());
        let needed = profile.is_some()
            || inherited
                .as_ref()
                .and_then(Item::as_table_like)
                .is_some_and(|table| table.contains_key("review_child"));
        if let Some(item) = inherited.filter(|_| needed) {
            copy(doc, set, item);
        }
    }
    let Some(profile) = profile else {
        document::remove(doc, &key);
        return;
    };
    document::set(doc, &key, Value::from(profile));
    let children = configs::path(set, &["delegation", "children"]);
    let mut listed = document::lines(document::get(doc, &children));
    if !listed.iter().any(|child| child == profile) {
        listed.push(profile.to_owned());
        let mut array = toml_edit::Array::new();
        for child in listed {
            array.push(child);
        }
        document::set(doc, &children, Value::Array(array));
    }
}

/// Gives `set` a copy of another set's delegation table, printed after the tables already there.
fn copy(doc: &mut DocumentMut, set: &str, mut item: Item) {
    if let Item::Table(table) = &mut item {
        table.set_position(None);
    }
    let at = configs::path(set, &[]);
    if let Some(table) = document::table_mut(doc.as_table_mut(), &at.0, true) {
        table.insert("delegation", item);
    }
}
