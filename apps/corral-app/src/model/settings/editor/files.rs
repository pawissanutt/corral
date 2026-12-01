//! The configuration set beyond corral.toml: the `config/<name>.toml` files corrald serves under
//! `config.files.v1`. The form reads the whole set as one document, merged key by key; an edit
//! goes to the file that holds the deepest table of its key (corral.toml when none does), and a
//! save lists only the files whose drafts changed. Without the capability the set is corral.toml
//! alone and every edit stays in it, as before.

use corral_protocol::config::ConfigFileDocument;
use toml_edit::{Item, TableLike};

use super::super::State;
use super::super::document::{self, Path, Seg};
use super::{Edit, Editor};
use crate::model::effect::Effect;

/// The main file's name in the set.
pub const MAIN: &str = "corral.toml";

/// One file of the set besides corral.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetFile {
    pub name: String,
    pub saved: String,
    pub draft: String,
}

/// `into` with every key of `from` merged in: tables merge key by key, anything else replaces.
fn merge(into: &mut dyn TableLike, from: &dyn TableLike) {
    for (key, item) in from.iter() {
        if let Some(inner) = into.get_mut(key).and_then(Item::as_table_like_mut)
            && let Some(more) = item.as_table_like()
        {
            merge(inner, more);
            continue;
        }
        into.insert(key, item.clone());
    }
}

/// The set as one document's text; corral.toml's text as it is when it is the only file, or
/// when it does not parse (the form then says so).
fn merged<'a>(main: &str, rest: impl IntoIterator<Item = &'a str>) -> String {
    let mut rest = rest.into_iter().peekable();
    if rest.peek().is_none() {
        return main.to_owned();
    }
    let Ok(mut doc) = document::parse(main) else {
        return main.to_owned();
    };
    for text in rest {
        if let Ok(other) = document::parse(text) {
            merge(doc.as_table_mut(), other.as_table());
        }
    }
    doc.to_string()
}

impl Editor {
    /// The draft set as one document, which the form reads.
    pub fn view(&self) -> String {
        merged(
            &self.draft,
            self.files.iter().map(|file| file.draft.as_str()),
        )
    }

    /// The saved set as one document.
    pub fn saved_view(&self) -> Option<String> {
        let saved = self.saved.as_deref()?;
        Some(merged(
            saved,
            self.files.iter().map(|file| file.saved.as_str()),
        ))
    }

    /// Every file of the set, corral.toml first.
    pub fn file_names(&self) -> Vec<String> {
        std::iter::once(MAIN.to_owned())
            .chain(self.files.iter().map(|file| file.name.clone()))
            .collect()
    }

    /// The file the File part shows: its index among the other files, none for corral.toml.
    fn shown(&self) -> Option<usize> {
        let name = self.file.as_deref()?;
        self.files.iter().position(|file| file.name == name)
    }

    /// The text the File part shows and edits.
    pub fn shown_text(&self) -> &str {
        self.text(self.shown())
    }

    /// The name of the file the File part shows.
    pub fn shown_name(&self) -> &str {
        self.shown()
            .and_then(|at| self.files.get(at))
            .map_or(MAIN, |file| file.name.as_str())
    }

    pub(in crate::model::settings) fn text(&self, at: Option<usize>) -> &str {
        at.and_then(|at| self.files.get(at))
            .map_or(self.draft.as_str(), |file| file.draft.as_str())
    }

    pub(in crate::model::settings) fn text_mut(&mut self, at: Option<usize>) -> &mut String {
        match at.and_then(|at| self.files.get_mut(at)) {
            Some(file) => &mut file.draft,
            None => &mut self.draft,
        }
    }

    /// The file holding the deepest table along `path`; corral.toml on a tie or when none does.
    pub(super) fn holder(&self, path: &[Seg]) -> Option<usize> {
        let depth = |text: &str| {
            let Ok(doc) = document::parse(text) else {
                return 0;
            };
            (1..=path.len())
                .rev()
                .find(|len| document::get(&doc, &Path(path[..*len].to_vec())).is_some())
                .unwrap_or(0)
        };
        let main = depth(&self.draft);
        self.files
            .iter()
            .enumerate()
            .map(|(at, file)| (at, depth(&file.draft)))
            .filter(|(_, held)| *held > main)
            .fold(None::<(usize, usize)>, |best, (at, held)| match best {
                Some((_, most)) if most >= held => best,
                _ => Some((at, held)),
            })
            .map(|(at, _)| at)
    }

    /// The file an edit changes.
    pub(super) fn target(&self, edit: &Edit) -> Option<usize> {
        if self.files.is_empty() {
            return None;
        }
        let key = |keys: &[&str]| Path::of(keys).0;
        let path = match edit {
            Edit::File(_) => return self.shown(),
            Edit::Text(path, _)
            | Edit::Typed(path, ..)
            | Edit::Switch(path, _)
            | Edit::List(path, _)
            | Edit::Pair(path, ..) => path.0.clone(),
            Edit::AddEntry(part, _) => key(&[part.root().unwrap_or_default()]),
            Edit::OverrideHarness(..) => key(&["harnesses"]),
            Edit::DuplicateProfile { from, .. } => key(&["profiles", from]),
            Edit::RemoveEntry(part, name) => key(&[part.root().unwrap_or_default(), name]),
            Edit::Rules(_) => key(&["routing"]),
            Edit::Route(name, _) => key(&["configs", name, "delegation"]),
            Edit::Startup(change) => change.key().0,
            Edit::Caps(change) => change.key().0,
            Edit::Automation(change) => change.scope().0,
        };
        self.holder(&path)
    }

    /// The file a new table under `root` goes to.
    pub fn holder_of(&self, root: &str) -> Option<usize> {
        self.holder(&Path::of(&[root]).0)
    }

    pub(in crate::model::settings) fn files_dirty(&self) -> bool {
        self.files.iter().any(|file| file.saved != file.draft)
    }

    /// The other files a save sends: those whose drafts changed.
    pub fn changed_files(&self) -> Vec<ConfigFileDocument> {
        self.files
            .iter()
            .filter(|file| file.saved != file.draft)
            .map(|file| ConfigFileDocument {
                name: file.name.clone(),
                toml: file.draft.clone(),
                delete: false,
            })
            .collect()
    }

    /// Takes the files corrald returned. `replace` takes their text as the drafts too; else a
    /// file keeps its unsaved draft.
    pub(super) fn take_files(&mut self, served: Vec<ConfigFileDocument>, replace: bool) {
        let held = std::mem::take(&mut self.files);
        self.files = served
            .into_iter()
            .filter(|file| !file.delete)
            .map(|file| {
                let kept = held
                    .iter()
                    .find(|old| old.name == file.name && !replace)
                    .map(|old| old.draft.clone());
                SetFile {
                    draft: kept.unwrap_or_else(|| file.toml.clone()),
                    name: file.name,
                    saved: file.toml,
                }
            })
            .collect();
    }

    pub(super) fn discard_files(&mut self) {
        for file in &mut self.files {
            file.draft.clone_from(&file.saved);
        }
    }
}

impl State {
    /// Shows one file of the set in the File part.
    pub fn show_file(&mut self, name: String) -> Vec<Effect> {
        self.config.file = (name != MAIN).then_some(name);
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::settings::automation::{self, Change};

    const RULE: &str = "[automation.agents.ops]\nprofile = 'pi'\ninstructions = 'Look'\n[automation.rules.sweep]\nagent = 'ops'\nenabled = true\ninterval = { every_hours = 48, anchor = \"2026-02-27T09:00:00Z\" }\n";
    const INTERVAL: &str = "interval = { every_hours = 48, anchor = \"2026-02-27T09:00:00Z\" }";

    fn editor(main: &str, fragment: Option<&str>) -> Editor {
        Editor {
            saved: Some(main.to_owned()),
            draft: main.to_owned(),
            files: fragment
                .map(|text| SetFile {
                    name: "automation.toml".into(),
                    saved: text.to_owned(),
                    draft: text.to_owned(),
                })
                .into_iter()
                .collect(),
            ..Editor::default()
        }
    }

    #[test]
    fn a_rule_edit_preserves_its_interval_and_a_trigger_rewrite_is_ignored() {
        let mut editor = editor(RULE, None);
        editor
            .apply(&Edit::Automation(Change::Trigger("sweep".into(), true)))
            .unwrap();
        assert_eq!(editor.draft, RULE);
        let enabled = automation::path("rules", "sweep", "enabled");
        editor.apply(&Edit::Switch(enabled, Some(false))).unwrap();
        assert!(editor.draft.contains(INTERVAL), "{}", editor.draft);
        assert!(editor.draft.contains("enabled = false"));
    }

    #[test]
    fn a_fragments_interval_is_kept_and_guarded_beside_the_main_files_cron() {
        let main = "[automation.agents.ops]\nprofile = 'pi'\ninstructions = 'Look'\n[automation.rules.sweep]\nagent = 'ops'\ncron = '0 9 * * 1-5'\n";
        let fragment = format!("[automation.rules.sweep]\n{INTERVAL}\n");
        let mut editor = editor(main, Some(&fragment));
        editor
            .apply(&Edit::Automation(Change::Trigger("sweep".into(), false)))
            .unwrap();
        assert_eq!(
            (editor.draft.as_str(), editor.files[0].draft.as_str()),
            (main, fragment.as_str())
        );
        let enabled = automation::path("rules", "sweep", "enabled");
        editor.apply(&Edit::Switch(enabled, Some(true))).unwrap();
        assert!(editor.files[0].draft.contains(INTERVAL));
        let doc = document::parse(&editor.view()).unwrap();
        assert!(automation::has_interval(&doc, "sweep"));
        assert!(automation::interval_problem(&doc, "sweep").is_some());
    }

    #[test]
    fn an_automation_change_goes_to_the_file_holding_the_rule() {
        let main = "[workspace]\nname = 'x'\n";
        let fragment = "[automation.rules.sweep]\nagent = 'ops'\n";
        let editor = editor(main, Some(fragment));
        let at = |change| editor.target(&Edit::Automation(change));
        assert_eq!(at(Change::Trigger("sweep".into(), true)), Some(0));
        assert_eq!(at(Change::Remove("rules", "sweep".into())), Some(0));
    }
}
