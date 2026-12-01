//! The editor every Workspace section of Settings shares: `corral.toml` as `config.get`
//! returned it, and the one draft the owner changes. Every change edits the draft document in place (see `document`), the
//! form and the plain-text view alike; Save sends the whole draft in one `config.put`. corrald
//! checks it with the engine and either replaces the file or refuses with its problems, each
//! naming the key it is about or, for a syntax error, its line and column; a refusal leaves the
//! draft as it was, each problem shown on its field or at the top. The settings topic states the
//! file's revision, so an edit made elsewhere is noticed, and a file on disk that does not parse.

use std::collections::{BTreeMap, BTreeSet};

use corral_protocol::config::{CONFIG_FILES_V1, ConfigDocument};
use corral_types::{ConfigProblem, Refusal};
use toml_edit::{DocumentMut, Value};

use super::State;
use super::document::{self, ListEdit, Path, RuleEdit, Seg};
use super::harnesses::{self, Template};
use crate::model::Id;
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::nav::SettingsSection;

/// The parts of the editor, one shown at a time, each in its Workspace section
/// ([`Part::section`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Part {
    /// Limits and board defaults: `[limits]` and `[defaults]`.
    #[default]
    Workspace,
    Projects,
    Profiles,
    /// The runtimes a profile names (`[harnesses.*]`).
    Harnesses,
    /// Task routing: the board's `[[routing]]` rules.
    Routing,
    Artifacts,
    Extensions,
    Automations,
    /// Capability sets: `[configs.<name>]`, with the chosen config's skills and hosted tools.
    Configs,
    /// The whole file as text, for anything the form does not cover.
    File,
    /// Who runs what: which profile each job uses.
    Who,
}

impl Part {
    /// Agents' parts, in the order its sub-tabs list them.
    const AGENTS: [Part; 5] = [
        Part::Who,
        Part::Profiles,
        Part::Configs,
        Part::Harnesses,
        Part::Routing,
    ];
    /// Advanced's parts, in the order its sub-tabs list them.
    const ADVANCED: [Part; 3] = [Part::Workspace, Part::Artifacts, Part::File];

    /// The words the sub-tabs, the phone's lists and a refusal's place use.
    pub const fn label(self) -> &'static str {
        match self {
            Part::Workspace => "Limits and defaults",
            Part::Projects => "Projects",
            Part::Profiles => "Profiles",
            Part::Harnesses => "Runtimes",
            Part::Routing => "Task routing",
            Part::Artifacts => "Artifacts",
            Part::Extensions => "Extensions",
            Part::File => "File",
            Part::Automations => "Automations",
            Part::Configs => "Capability sets",
            Part::Who => "Who runs what",
        }
    }

    /// The part's identifier word, which entry controls carry (`seg-config-<slug>-<name>`,
    /// `btn-config-add-<slug>`): the TOML table's, so the identifiers do not follow the words.
    pub const fn slug(self) -> &'static str {
        match self {
            Part::Workspace => "workspace",
            Part::Projects => "projects",
            Part::Profiles => "profiles",
            Part::Harnesses => "harnesses",
            Part::Routing => "routing",
            Part::Artifacts => "artifacts",
            Part::Extensions => "extensions",
            Part::File => "file",
            Part::Automations => "automations",
            Part::Configs => "configs",
            Part::Who => "who",
        }
    }

    /// The part's address segment under its section (`settings/agents/<sub>`).
    pub const fn sub_slug(self) -> &'static str {
        match self {
            Part::Workspace => "limits",
            Part::Configs => "caps",
            Part::Harnesses => "runtimes",
            part => part.slug(),
        }
    }

    /// The Workspace section the part shows in.
    pub const fn section(self) -> SettingsSection {
        match self {
            Part::Who | Part::Profiles | Part::Configs | Part::Harnesses | Part::Routing => {
                SettingsSection::Agents
            }
            Part::Workspace | Part::Artifacts | Part::File => SettingsSection::Advanced,
            Part::Projects => SettingsSection::Projects,
            Part::Automations => SettingsSection::Automations,
            Part::Extensions => SettingsSection::Extensions,
        }
    }

    /// A section's parts in order: Agents' five and Advanced's three, which a sub-tab strip (a
    /// pushed list on the phone) chooses between; the one of Projects, Automations and
    /// Extensions; none for Overview and the device and access sections.
    pub const fn of(section: SettingsSection) -> &'static [Part] {
        match section {
            SettingsSection::Agents => &Self::AGENTS,
            SettingsSection::Advanced => &Self::ADVANCED,
            SettingsSection::Projects => &[Part::Projects],
            SettingsSection::Automations => &[Part::Automations],
            SettingsSection::Extensions => &[Part::Extensions],
            _ => &[],
        }
    }

    /// The part a section's address segment names.
    pub fn from_sub_slug(section: SettingsSection, slug: &str) -> Option<Part> {
        Self::of(section)
            .iter()
            .copied()
            .find(|part| part.sub_slug() == slug)
    }

    /// The root table whose entries this part lists, for the parts that list entries.
    pub const fn root(self) -> Option<&'static str> {
        match self {
            Part::Projects => Some("projects"),
            Part::Profiles => Some("profiles"),
            Part::Harnesses => Some("harnesses"),
            Part::Extensions => Some("extensions"),
            Part::Configs => Some(super::configs::ROOT),
            _ => None,
        }
    }
}

/// The request corrald has not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub key: Id,
    pub save: bool,
}

/// One reason a save was refused: the key it names (a field, or an entry such as a profile),
/// or none when it names no key, what corrald says about it, and for a syntax error its line
/// and column (1-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub at: Option<Path>,
    pub line: String,
    pub position: Option<(usize, usize)>,
    /// Found by the live check of the draft (`editor/live.rs`), not by a refused save.
    pub live: bool,
}

/// How a typed field's text becomes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// A whole number; empty unsets it.
    Number,
    /// Comma-separated words, written as a list; empty unsets it.
    Words,
}

/// One change the owner makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// A string key; empty unsets it.
    Text(Path, String),
    Typed(Path, Typed, String),
    /// An on/off key; `None` unsets it so the inherited value applies.
    Switch(Path, Option<bool>),
    List(Path, ListEdit),
    /// One name of a table of strings (an environment); `None` removes it.
    Pair(Path, String, Option<String>),
    AddEntry(Part, String),
    OverrideHarness(String, Template),
    DuplicateProfile {
        from: String,
        name: String,
    },
    RemoveEntry(Part, String),
    Rules(RuleEdit),
    /// Adds or removes one delegation route of the named config.
    Route(String, super::configs::RouteEdit),
    Automation(super::automation::Change),
    /// Who runs what's edits a text edit cannot make: an explicit empty string, a review child.
    Startup(startup::Change),
    /// A capability set's skill switch or hosted tool route (`editor/caps.rs`).
    Caps(caps::Change),
    /// The whole file, from the plain-text view.
    File(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Editor {
    /// The file as corrald last returned or accepted it; none until `config.get` answers.
    pub saved: Option<String>,
    pub draft: String,
    pub waiting: Option<Waiting>,
    /// Why the last load or save failed outside a refusal, or why a save was not sent.
    pub problem: Option<String>,
    /// The last refused save's reasons.
    pub reasons: Vec<Reason>,
    pub part: Part,
    /// The entry each listing part shows.
    pub chosen: BTreeMap<Part, String>,
    /// On a narrow layout, whether to show the selected profile or its list.
    pub profile_focus: bool,
    /// Whether the Profiles view measured room for the list beside the editor.
    pub profile_beside: bool,
    /// The profile list's filter, independent of the document.
    pub profile_query: String,
    /// The one expanded routing editor, in the draft's current order.
    pub open_rule: Option<usize>,
    /// What was typed into number and word fields, shown as typed while the draft holds the
    /// value it means.
    pub raw: BTreeMap<Path, String>,
    /// Number fields whose text is not a whole number; the draft keeps their last value.
    pub invalid: BTreeSet<Path>,
    /// The field that takes the keyboard focus when it shows: the one the last edit added (a
    /// list's new line, a new entry's first key, a new rule's first key), or the one that took
    /// a removed one's place (the next line, rule or entry), so the focus stays where the owner
    /// was working rather than leaving with the removed field's controls.
    pub added: Option<Path>,
    /// Explicit jump from a validation notice or related setting, even if the field is mounted.
    pub focus_path: Option<Path>,
    /// The revision of `saved`, as corrald stated it.
    pub revision: Option<String>,
    /// The revision the last accepted save replaced: a settings snapshot still stating it has
    /// not caught up with the save yet, rather than showing an edit made elsewhere.
    pub replaced: Option<String>,
    /// The problem of the file on disk the editor last opened the File part for.
    pub disk: Option<ConfigProblem>,
    /// The set's other files, when corrald serves them (`config.files.v1`).
    pub files: Vec<SetFile>,
    /// The file the File part shows; none for corral.toml.
    pub file: Option<String>,
    /// The file Review shows while it is open (`editor/review.rs`).
    pub review: Option<String>,
}

impl Editor {
    /// Edits not yet saved.
    pub fn dirty(&self) -> bool {
        !self.invalid.is_empty()
            || self.files_dirty()
            || self
                .saved
                .as_ref()
                .is_some_and(|saved| *saved != self.draft)
    }

    /// A save sends the revision it was based on, not the newest one from Settings.
    pub fn save_revision(&self, key: &Id) -> Option<&str> {
        self.waiting
            .as_ref()
            .filter(|waiting| waiting.save && &waiting.key == key)?;
        self.revision.as_deref()
    }

    /// The reasons that name `path`.
    pub fn reasons_at<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a str> + 'a {
        self.reasons
            .iter()
            .filter(move |reason| reason.at.as_ref() == Some(path))
            .map(|reason| reason.line.as_str())
    }

    /// Whether corral.toml changed since the editor read it: the settings topic states another
    /// revision than the one the draft was read at (or the one a save of ours replaced).
    pub fn changed_elsewhere(&self, feed: &Feed) -> bool {
        let Some(now) = feed.settings.as_ref().and_then(|s| s.revision.as_ref()) else {
            return false;
        };
        self.revision.as_ref().is_some_and(|read| read != now)
            && self.replaced.as_ref() != Some(now)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), String> {
        self.focus_path = None;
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
        if let Edit::Automation(super::automation::Change::Trigger(id, _)) = edit
            && document::parse(&self.view())
                .is_ok_and(|doc| super::automation::has_interval(&doc, id))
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
            Edit::Automation(change) => super::automation::apply(&mut doc, change),
            Edit::Startup(change) => startup::apply(&mut doc, change),
            Edit::Caps(change) => caps::apply(&mut doc, change),
            Edit::File(_) => {}
        }
        *self.text_mut(target) = doc.to_string();
        Ok(())
    }

    /// Rule editors are addressed by position; drafts and error anchors must follow the rule.
    fn rule_layout(&mut self, edit: &RuleEdit, before: usize, after: usize) {
        let (removed, moved) = match *edit {
            RuleEdit::Add(_) if after > before => {
                self.open_rule = after.checked_sub(1);
                self.added = self.open_rule.map(|index| Path::rule(index, "kind"));
                return;
            }
            RuleEdit::Remove(index) if after < before => (Some(index), None),
            RuleEdit::Move(from, up) if from < before => {
                let to = if up {
                    from.checked_sub(1)
                } else {
                    from.checked_add(1)
                };
                let Some(to) = to.filter(|to| *to < before) else {
                    return;
                };
                (None, Some((from, to)))
            }
            _ => return,
        };
        let index = |at| match (removed, moved) {
            (Some(removed), _) if at == removed => None,
            (Some(removed), _) if at > removed => Some(at - 1),
            (_, Some((from, to))) if at == from => Some(to),
            (_, Some((from, to))) if at == to => Some(from),
            _ => Some(at),
        };
        self.open_rule = self.open_rule.and_then(index);
        let relocate = |path: &mut Path| {
            if let [Seg::Key(root), Seg::Index(at), ..] = path.0.as_mut_slice()
                && root == "routing"
            {
                let Some(next) = index(*at) else { return false };
                *at = next;
            }
            true
        };
        self.raw = std::mem::take(&mut self.raw)
            .into_iter()
            .filter_map(|(mut path, value)| relocate(&mut path).then_some((path, value)))
            .collect();
        self.invalid = std::mem::take(&mut self.invalid)
            .into_iter()
            .filter_map(|mut path| relocate(&mut path).then_some(path))
            .collect();
        self.reasons
            .retain_mut(|reason| reason.at.as_mut().is_none_or(relocate));
    }

    /// A config's routes are addressed by position: a new one takes the focus on its text, and
    /// removing one drops the typed text and reasons held on that config's routes, whose places
    /// moved.
    fn route(&mut self, doc: &mut DocumentMut, name: &str, edit: &super::configs::RouteEdit) {
        use super::configs::{RouteEdit, edit_routes, route, route_count};
        edit_routes(doc, name, edit);
        match edit {
            RouteEdit::AddDelegation => {
                self.added = Some(super::configs::path(name, &["delegation", "children"]))
            }
            RouteEdit::Add => {
                let last = route_count(doc, name).saturating_sub(1);
                self.added = Some(route(name, last, "match"));
            }
            RouteEdit::Remove(_) => {
                // `configs.<name>.delegation.routes`, without a route's place and key.
                let routes = route(name, 0, "match").0[..4].to_vec();
                let under = |path: &Path| path.0.starts_with(&routes);
                self.raw.retain(|path, _| !under(path));
                self.invalid.retain(|path| !under(path));
                self.reasons
                    .retain(|reason| !reason.at.as_ref().is_some_and(under));
            }
        }
    }

    fn typed(&mut self, doc: &mut DocumentMut, path: &Path, typed: Typed, text: &str) {
        self.raw.insert(path.clone(), text.to_owned());
        self.invalid.remove(path);
        let words = text.trim();
        if words.is_empty() {
            document::remove(doc, path);
            return;
        }
        match typed {
            Typed::Number => match words.parse::<i64>() {
                Ok(number) => document::set(doc, path, Value::from(number)),
                Err(_) => {
                    self.invalid.insert(path.clone());
                }
            },
            Typed::Words => {
                let mut list = toml_edit::Array::new();
                for word in words
                    .split(',')
                    .map(str::trim)
                    .filter(|word| !word.is_empty())
                {
                    list.push(word);
                }
                document::set(doc, path, Value::Array(list));
            }
        }
    }

    /// Places each problem of a refused save: a syntax error at the top with its line and
    /// column, a keyed one on the field (or entry) its key names, any other at the top. A
    /// refusal without problems is said at the top as corrald worded it.
    fn refuse(&mut self, refusal: &Refusal) {
        let Some(problems) = &refusal.problems else {
            self.reasons = vec![Reason {
                at: None,
                line: refusal.reason.clone(),
                position: None,
                live: false,
            }];
            return;
        };
        let anchors = document::parse(&self.view())
            .map(|doc| super::form::anchors(&doc))
            .unwrap_or_default();
        self.reasons = problems
            .iter()
            .map(|problem| place(problem, &anchors))
            .collect();
        self.reasons.sort_by_key(|reason| reason.position.is_none());
    }
}

/// Where `problem` shows: at its position, else on the longest anchor its key is or lies under
/// (what lies below the anchor kept in the words), else at the top with its key.
fn place(problem: &ConfigProblem, anchors: &[Path]) -> Reason {
    if let (Some(line), Some(column)) = (problem.line, problem.column) {
        let at = match problem.file.as_deref() {
            Some(file) => format!("{file}, line {line}"),
            None => format!("Line {line}"),
        };
        return Reason {
            at: None,
            line: format!("{at}, column {column}: {}", problem.message),
            position: Some((line, column)),
            live: false,
        };
    }
    // A problem in one file of a set says which.
    let message = match problem.file.as_deref() {
        Some(file) => format!("{} ({file})", problem.message),
        None => problem.message.clone(),
    };
    let Some(key) = problem.key.as_deref().filter(|key| !key.is_empty()) else {
        return Reason {
            at: None,
            line: message,
            position: None,
            live: false,
        };
    };
    let found = anchors
        .iter()
        .map(|anchor| (anchor, anchor.to_string()))
        .filter_map(|(anchor, name)| {
            let rest = key.strip_prefix(name.as_str())?;
            (rest.is_empty() || rest.starts_with(['.', '['])).then(|| (anchor, rest, name.len()))
        })
        .max_by_key(|(_, _, len)| *len);
    match found {
        Some((anchor, rest, _)) => Reason {
            at: Some(anchor.clone()),
            line: match rest.trim_start_matches('.') {
                "" => message,
                below => format!("{below}: {message}"),
            },
            position: None,
            live: false,
        },
        None => Reason {
            at: None,
            line: format!("{key}: {message}"),
            position: None,
            live: false,
        },
    }
}

/// An entry's first key, where the focus goes when the entry shows after an edit.
fn entry_first_key(part: Part) -> &'static str {
    match part {
        Part::Projects => "path",
        Part::Profiles => "harness",
        Part::Configs => "extends",
        _ => "command",
    }
}

impl State {
    /// Reads `corral.toml` once a Workspace section opens, unless it is read or being read.
    pub fn open_config(&mut self) -> Vec<Effect> {
        if self.config.saved.is_some() || self.config.waiting.is_some() {
            return Vec::new();
        }
        self.request_config(None)
    }

    /// Reads the file again; only offered without unsaved edits.
    pub fn reload_config(&mut self) -> Vec<Effect> {
        if self.config.waiting.is_some() || self.config.dirty() {
            return Vec::new();
        }
        self.request_config(None)
    }

    /// The owner's choice once the file changed elsewhere: drop the draft and read the file as
    /// it is now.
    pub fn reread_config(&mut self) -> Vec<Effect> {
        if self.config.waiting.is_some() {
            return Vec::new();
        }
        self.discard_config();
        self.request_config(None)
    }

    /// Opens the plain-text view (Advanced › File) once for each problem the file on disk newly
    /// has, since the form cannot read a file that does not parse; forgets it once the file
    /// parses again.
    pub fn disk_problem(&mut self, problem: Option<ConfigProblem>) -> Vec<Effect> {
        let opens = problem.is_some() && problem != self.config.disk;
        self.config.disk = problem;
        if !opens {
            return Vec::new();
        }
        self.config_part(Part::File);
        vec![Effect::ShowPart(Part::File)]
    }

    fn request_config(&mut self, put: Option<String>) -> Vec<Effect> {
        let key = self.ids.next_id();
        self.config.waiting = Some(Waiting {
            key: key.clone(),
            save: put.is_some(),
        });
        self.config.problem = None;
        // A save lists only the other files it changes; corrald leaves the rest as they are.
        let files = if put.is_some() {
            self.config.changed_files()
        } else {
            Vec::new()
        };
        vec![Effect::Config { key, put, files }]
    }

    /// Shows `part`: the navigation moved to it (`NavState::settings_part`), which the editor
    /// follows. Moving to another part drops the focus asked for in the one left.
    pub fn config_part(&mut self, part: Part) -> Vec<Effect> {
        if part != self.config.part {
            self.config.added = None;
            self.config.focus_path = None;
            self.config.profile_focus = false;
        }
        self.config.part = part;
        Vec::new()
    }

    /// Chooses the entry a listing part shows; a profile chosen from another part (a rule's, a
    /// runtime's) shows it in Profiles, which the navigation follows.
    pub fn choose_entry(&mut self, part: Part, name: String) -> Vec<Effect> {
        self.config.added = None;
        self.config.focus_path = None;
        self.config.chosen.insert(part, name);
        if part != Part::Profiles {
            return Vec::new();
        }
        let moved = self.config.part != part;
        self.config.part = part;
        self.config.profile_focus = true;
        if moved {
            vec![Effect::ShowPart(part)]
        } else {
            Vec::new()
        }
    }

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
                        .retain(|reason| reason.at.as_ref() != Some(&path));
                }
                self.config.problem = None;
            }
            Err(error) => self.config.problem = Some(format!("{UNPARSED} {error}")),
        }
        Vec::new()
    }

    /// Sends the whole draft in one `config.put`; a number field that is not a number keeps it
    /// here, since the file could not say what was typed.
    pub fn save_config(&mut self) -> Vec<Effect> {
        if self.config.waiting.is_some() || self.config.saved.is_none() {
            return Vec::new();
        }
        if !self.config.invalid.is_empty() {
            self.config.problem = Some(NOT_A_NUMBER.into());
            return Vec::new();
        }
        let draft = self.config.draft.clone();
        self.request_config(Some(draft))
    }

    /// Shows the part, and the entry, a reason is about, in its section: the navigation goes
    /// there too (`Effect::ShowPart`).
    pub fn show_config(&mut self, path: &Path) -> Vec<Effect> {
        let Some((part, entry, _)) = super::form::locate(path) else {
            return Vec::new();
        };
        self.config.part = part;
        self.config.profile_focus = part == Part::Profiles;
        if let [Seg::Key(root), Seg::Index(index), ..] = path.0.as_slice()
            && root == "routing"
        {
            self.config.open_rule = Some(*index);
        }
        self.config.added = Some(path.clone());
        self.config.focus_path = Some(path.clone());
        if let (Some(entry), Some(_)) = (entry, part.root()) {
            self.config.chosen.insert(part, entry);
        }
        vec![Effect::ShowPart(part)]
    }

    /// The request never left this device; the draft stays as it is.
    pub fn config_unsent(&mut self, why: String) -> Vec<Effect> {
        self.config.waiting = None;
        self.config.problem = Some(why);
        Vec::new()
    }

    /// Drops every unsaved edit and the last refusal.
    pub fn discard_config(&mut self) -> Vec<Effect> {
        if let Some(saved) = &self.config.saved {
            self.config.draft.clone_from(saved);
        }
        self.config.discard_files();
        self.config.raw.clear();
        self.config.invalid.clear();
        self.config.reasons.clear();
        self.config.problem = None;
        self.config.added = None;
        self.config.focus_path = None;
        self.config.profile_focus = false;
        self.config.open_rule = None;
        self.config.review = None;
        Vec::new()
    }

    /// Reads corrald's answer to the request in flight, once it has one.
    pub fn settle_config(&mut self, feed: &Feed) -> Vec<Effect> {
        let Some(waiting) = self.config.waiting.clone() else {
            return Vec::new();
        };
        let Some(operation) = feed.operations.get(&waiting.key) else {
            return Vec::new();
        };
        if operation.loading {
            return Vec::new();
        }
        self.config.waiting = None;
        let editor = &mut self.config;
        if let Some(ConfigDocument {
            toml,
            revision,
            files,
        }) = operation.decode::<ConfigDocument>()
        {
            let fresh = !editor.dirty();
            if waiting.save || fresh {
                editor.draft.clone_from(&toml);
                editor.raw.clear();
                editor.invalid.clear();
            }
            // Without the file set a daemon's extra files are not this editor's to change.
            let files = if feed.capable(CONFIG_FILES_V1) {
                files
            } else {
                Vec::new()
            };
            editor.take_files(files, waiting.save || fresh);
            editor.replaced = if waiting.save {
                editor.revision.take()
            } else {
                None
            };
            editor.revision = revision;
            editor.saved = Some(toml);
            editor.problem = None;
            editor.reasons.clear();
            return if waiting.save {
                vec![Effect::Toast(SAVED.into())]
            } else {
                Vec::new()
            };
        }
        if let Some(refusal) = &operation.refusal {
            editor.problem = None;
            editor.refuse(refusal);
        } else if let Some(error) = &operation.error {
            editor.problem = Some(if waiting.save {
                format!("Not saved: {}", error.message)
            } else {
                format!("corral.toml could not be read: {}", error.message)
            });
        }
        Vec::new()
    }
}

/// The toast after corrald accepts a save.
pub const SAVED: &str = "Saved corral.toml; corrald uses it from now on.";
const NOT_A_NUMBER: &str =
    "Not sent: a number field holds something other than a whole number. Fix the marked field.";
/// Why a form edit did not apply: the draft is not TOML, which the text view says where.
const UNPARSED: &str = "The form cannot change the file until it parses again:";
/// Said over the editor once corral.toml changed since the draft was read; it warns that a
/// re-read drops edits only when there are some.
pub fn changed_elsewhere_notice(dirty: bool) -> &'static str {
    if dirty {
        "corral.toml changed outside this editor since it was read. Read again to take the file as it is now (your unsaved edits are dropped). Copy any changes you want to keep first."
    } else {
        "corral.toml changed outside this editor since it was read. Read again to take the file as it is now."
    }
}

/// Said over the editor while the file on disk does not parse, and where.
pub fn on_disk(problem: &ConfigProblem) -> String {
    match (problem.line, problem.column) {
        (Some(line), Some(column)) => format!(
            "corral.toml on disk is not valid at line {line}, column {column}: {}. Fix it in File and Save.",
            problem.message
        ),
        _ => format!("corral.toml on disk is not valid: {problem}. Fix it in File and Save."),
    }
}

pub mod caps;
mod files;
mod live;
mod rename;
mod review;
pub mod startup;
pub use files::{MAIN, SetFile};
pub use live::LIVE;

#[cfg(test)]
mod tests;
