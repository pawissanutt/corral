//! Renaming a profile in the draft in one step, from the plan `used_by::rename` made: each
//! setting that names the profile is rewritten in every file of the set that holds it, then the
//! profile's table is renamed in place in every file that holds a part of it, so its comments,
//! its place among the other profiles and its split across files survive. Uses the editor only
//! infers (Build following `startup.profile`) are not in the plan and keep following their
//! source. A file that does not parse changes nothing.

use toml_edit::{DocumentMut, InlineTable, Item, Key, Table, Value};

use super::super::State;
use super::super::document::{self, Path, Seg};
use super::super::used_by::Rename;
use super::{Editor, Part, UNPARSED};
use crate::model::effect::Effect;

const ROOT: &str = "profiles";

impl Editor {
    /// Applies `plan` to the draft: the reference writes first, each in the files that set its
    /// key, then the profile's table renamed in each file holding it. Every other place the
    /// editor keeps a key of the old profile (the choice, typed text, reasons, focus) follows it.
    pub fn rename_profile(&mut self, plan: &Rename) -> Result<(), String> {
        let (Some(from), Some(to)) = (entry(&plan.from), entry(&plan.to)) else {
            return Err("not a profile's table".into());
        };
        let count = self.files.len() + 1;
        let mut docs = (0..count)
            .map(|at| document::parse(self.text(file(at))))
            .collect::<Result<Vec<_>, _>>()?;
        if docs.iter().any(|doc| holds(doc, to)) {
            return Err(format!("profiles.{to} is already set in the set's files"));
        }
        let mut touched = vec![false; count];
        for (path, value) in &plan.writes {
            // The plan's keys come from the merged view, so some file sets each; where several
            // do, each is rewritten, or the later file's old name would still win the merge.
            let holding: Vec<usize> = (0..count)
                .filter(|at| {
                    docs.get(*at)
                        .is_some_and(|doc| document::get(doc, path).is_some())
                })
                .collect();
            for at in holding {
                if let Some(doc) = docs.get_mut(at) {
                    document::set(doc, path, value.clone());
                    touched[at] = true;
                }
            }
        }
        for (at, doc) in docs.iter_mut().enumerate() {
            if rename_entry(doc, from, to) {
                touched[at] = true;
            }
        }
        for (at, doc) in docs.into_iter().enumerate() {
            if touched[at] {
                *self.text_mut(file(at)) = doc.to_string();
            }
        }
        self.follow(&plan.from, &plan.to);
        self.chosen.insert(Part::Profiles, to.to_owned());
        Ok(())
    }

    /// Moves what the editor keeps under the old profile's keys to the new one's.
    fn follow(&mut self, from: &Path, to: &Path) {
        let moved = |path: &Path| -> Path {
            match path.0.strip_prefix(from.0.as_slice()) {
                Some(rest) => Path(to.0.iter().chain(rest).cloned().collect()),
                None => path.clone(),
            }
        };
        self.raw = std::mem::take(&mut self.raw)
            .into_iter()
            .map(|(path, text)| (moved(&path), text))
            .collect();
        self.invalid = std::mem::take(&mut self.invalid)
            .iter()
            .map(moved)
            .collect();
        for reason in &mut self.reasons {
            if let Some(at) = &reason.at {
                reason.at = Some(moved(at));
            }
        }
        self.added = self.added.as_ref().map(moved);
        self.focus_path = None;
    }
}

/// The file at `at` among corral.toml (0) and the set's other files.
fn file(at: usize) -> Option<usize> {
    at.checked_sub(1)
}

/// The profile a `profiles.<name>` path names.
fn entry(path: &Path) -> Option<&str> {
    match path.0.as_slice() {
        [Seg::Key(root), Seg::Key(name)] if root == ROOT => Some(name),
        _ => None,
    }
}

fn holds(doc: &DocumentMut, name: &str) -> bool {
    doc.get(ROOT)
        .and_then(Item::as_table_like)
        .is_some_and(|profiles| profiles.contains_key(name))
}

/// Renames `[profiles.<from>]` in this file, keeping its key's comments and the order of the
/// keys around it; whether the file held it.
fn rename_entry(doc: &mut DocumentMut, from: &str, to: &str) -> bool {
    match doc.get_mut(ROOT) {
        Some(Item::Table(table)) => rename_in_table(table, from, to),
        Some(Item::Value(Value::InlineTable(table))) => rename_in_inline(table, from, to),
        _ => false,
    }
}

/// The new key, with the old one's decor.
fn renamed(held: &Key, to: &str) -> Key {
    Key::new(to)
        .with_leaf_decor(held.leaf_decor().clone())
        .with_dotted_decor(held.dotted_decor().clone())
}

// toml_edit cannot rename a key in place: every key is taken out and put back in order, the
// renamed one under its new name. Tables keep their own place in the file (`position`).
fn rename_in_table(table: &mut Table, from: &str, to: &str) -> bool {
    if !table.contains_key(from) {
        return false;
    }
    let keys: Vec<String> = table.iter().map(|(key, _)| key.to_owned()).collect();
    for key in keys {
        if let Some((held, item)) = table.remove_entry(&key) {
            let held = if key == from {
                renamed(&held, to)
            } else {
                held
            };
            table.insert_formatted(&held, item);
        }
    }
    true
}

fn rename_in_inline(table: &mut InlineTable, from: &str, to: &str) -> bool {
    if !table.contains_key(from) {
        return false;
    }
    let keys: Vec<String> = table.iter().map(|(key, _)| key.to_owned()).collect();
    for key in keys {
        if let Some((held, value)) = table.remove_entry(&key) {
            let held = if key == from {
                renamed(&held, to)
            } else {
                held
            };
            table.insert_formatted(&held, value);
        }
    }
    true
}

impl State {
    /// Renames a profile and the settings that name it, in the draft, as one change.
    pub fn rename_profile(&mut self, plan: &Rename) -> Vec<Effect> {
        if self.config.saved.is_none() {
            return Vec::new();
        }
        match self.config.rename_profile(plan) {
            Ok(()) => {
                self.sync_live_check();
                self.config.problem = None;
                vec![Effect::Toast(renamed_words(plan))]
            }
            Err(error) => {
                self.config.problem = Some(format!("{UNPARSED} {error}"));
                Vec::new()
            }
        }
    }
}

/// The toast after a rename.
fn renamed_words(plan: &Rename) -> String {
    let (from, to) = (
        entry(&plan.from).unwrap_or_default(),
        entry(&plan.to).unwrap_or_default(),
    );
    match plan.writes.len() {
        0 => format!("Renamed {from} to {to} in the draft."),
        1 => format!("Renamed {from} to {to} and updated 1 reference in the draft."),
        n => format!("Renamed {from} to {to} and updated {n} references in the draft."),
    }
}

#[cfg(test)]
#[path = "rename_tests.rs"]
mod tests;
