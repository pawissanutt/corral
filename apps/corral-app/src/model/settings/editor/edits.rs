//! Applies form and file edits to the shared Workspace draft.

use toml_edit::{DocumentMut, Value};

use super::super::State;
use super::super::{
    automation,
    document::{self, ListEdit, Path, Seg},
    harnesses,
};
use super::{Edit, Editor, Part, UNPARSED, caps, entry_first_key, startup};
use crate::model::effect::Effect;

impl Editor {
    pub(super) fn apply(&mut self, edit: &Edit) -> Result<(), String> {
        self.focus_path = None;
        match edit {
            Edit::Caps(change) => return caps::apply(self, change),
            Edit::Startup(startup::Change::ReviewChild { set, profile }) => {
                return startup::review_child(self, set, profile.as_deref());
            }
            _ => {}
        }
        let target = self.target(edit);
        if let Edit::File(text) = edit {
            self.text_mut(target).clone_from(text);
            self.raw.clear();
            self.invalid.clear();
            self.added = None;
            self.open_rule = None;
            return Ok(());
        }
        // The form offers no trigger switch for an interval rule; this keeps a stale or scripted
        // one from rewriting a trigger it cannot show, whichever file of the set holds the key.
        if let Edit::Automation(automation::Change::Trigger(id, _)) = edit
            && document::parse(&self.view()).is_ok_and(|doc| automation::has_interval(&doc, id))
        {
            return Ok(());
        }
        let mut doc = document::parse(self.text(target))?;
        self.added = None;
        match edit {
            Edit::Text(path, text) if text.is_empty() => document::remove(&mut doc, path),
            Edit::Text(path, text) => document::set(&mut doc, path, Value::from(text.as_str())),
            Edit::Typed(path, typed, text) => self.typed(&mut doc, path, *typed, text),
            Edit::Switch(path, None) => document::remove(&mut doc, path),
            Edit::Switch(path, Some(on)) => document::set(&mut doc, path, Value::from(*on)),
            Edit::List(path, edit) => {
                document::edit_list(&mut doc, path, edit);
                let count = document::lines(document::get(&doc, path)).len();
                let focused = match edit {
                    ListEdit::Add => count.checked_sub(1),
                    ListEdit::Remove(index) => (count > 0).then(|| (*index).min(count - 1)),
                    _ => None,
                };
                if let Some(at) = focused {
                    let mut line = path.clone();
                    line.0.push(Seg::Index(at));
                    self.added = Some(line);
                }
            }
            Edit::Pair(path, name, value) => {
                let names = |doc: &DocumentMut| {
                    document::pairs(document::get(doc, path))
                        .into_iter()
                        .map(|(name, _)| name)
                        .collect::<Vec<_>>()
                };
                let at = names(&doc).iter().position(|held| held == name);
                document::set_pair(&mut doc, path, name, value.as_deref());
                if let (None, Some(at)) = (value, at) {
                    // The value of the pair now in its place, else the new name's field (the
                    // pairs' own path).
                    let left = names(&doc);
                    let mut focus = path.clone();
                    if let Some(next) = left.get(at.min(left.len().saturating_sub(1))) {
                        focus.0.push(Seg::Key(next.clone()));
                    }
                    self.added = Some(focus);
                }
            }
            Edit::AddEntry(part, name) => {
                let name = name.trim();
                let Some(root) = part.root().filter(|_| !name.is_empty()) else {
                    return Ok(());
                };
                if *part == Part::Harnesses
                    && (harnesses::builtin(name).is_some()
                        || document::get(&doc, &Path::of(&[root, name])).is_some())
                {
                    return Ok(());
                }
                document::add_entry(&mut doc, root, name);
                self.chosen.insert(*part, name.to_owned());
                self.added = Some(Path::entry(root, name, entry_first_key(*part)));
                if *part == Part::Profiles {
                    self.profile_focus = true;
                }
            }
            Edit::OverrideHarness(name, template) => {
                if template.create_override(&mut doc, name) {
                    self.chosen.insert(Part::Harnesses, name.clone());
                    self.added = Some(Path::entry("harnesses", name, "command"));
                }
            }
            Edit::DuplicateProfile { from, name } => {
                let name = name.trim();
                if !name.is_empty() && document::duplicate_entry(&mut doc, "profiles", from, name) {
                    self.chosen.insert(Part::Profiles, name.to_owned());
                    self.profile_focus = true;
                    self.added = Some(Path::entry("profiles", name, "harness"));
                }
            }
            Edit::RemoveEntry(part, name) => {
                if let Some(root) = part.root() {
                    let removed = Path::of(&[root, name]);
                    self.reasons.retain(|reason| {
                        !reason
                            .at
                            .as_ref()
                            .is_some_and(|path| path.0.starts_with(&removed.0))
                    });
                    if *part == Part::Profiles {
                        self.profile_focus = false;
                    }
                    document::remove_entry(&mut doc, root, name);
                    self.chosen.remove(part);
                    if *part == Part::Harnesses && harnesses::builtin(name).is_some() {
                        self.chosen.insert(*part, name.clone());
                    } else if let Some(next) = document::names(&doc, root).into_iter().next() {
                        self.added = Some(Path::entry(root, &next, entry_first_key(*part)));
                        self.chosen.insert(*part, next);
                    }
                }
            }
            Edit::Rules(edit) => {
                let before = document::rule_count(&doc);
                document::edit_rules(&mut doc, edit);
                self.rule_layout(edit, before, document::rule_count(&doc));
            }
            Edit::Route(name, edit) => self.route(&mut doc, name, edit),
            Edit::Automation(change) => automation::apply(&mut doc, change),
            Edit::Startup(startup::Change::Empty(path)) => {
                document::set(&mut doc, path, Value::from(""));
            }
            Edit::Caps(_) | Edit::Startup(startup::Change::ReviewChild { .. }) | Edit::File(_) => {}
        }
        *self.text_mut(target) = doc.to_string();
        Ok(())
    }
}

impl State {
    /// Applies one change to the draft; the reasons on the changed key are now out of date.
    pub fn edit_config(&mut self, edit: Edit) -> Vec<Effect> {
        if self.config.saved.is_none() {
            return Vec::new();
        }
        match self.config.apply(&edit) {
            Ok(()) => {
                let changed = match &edit {
                    Edit::Text(path, _)
                    | Edit::Typed(path, ..)
                    | Edit::Switch(path, _)
                    | Edit::List(path, _)
                    | Edit::Pair(path, ..) => Some(path.clone()),
                    Edit::Startup(change) => Some(change.key()),
                    Edit::Caps(change) => Some(change.key()),
                    _ => None,
                };
                if let Some(path) = changed {
                    self.config
                        .reasons
                        .retain(|reason| reason.live || reason.at.as_ref() != Some(&path));
                }
                self.config.problem = None;
            }
            Err(error) => self.config.problem = Some(format!("{UNPARSED} {error}")),
        }
        self.sync_live_check();
        Vec::new()
    }
}
