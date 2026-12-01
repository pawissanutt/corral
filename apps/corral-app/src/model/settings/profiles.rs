//! Agents › Profiles: what the profile list says of each profile, which profiles a search
//! keeps, the name a new, duplicated or renamed profile takes and what it would land on, the
//! values a model or effort field offers, what still names a profile the owner is about to
//! remove, and the words of Used by, Resolved, Capabilities, Advanced and the presets. Read
//! from the draft and corral's reported built-ins only: corrald decides whether a saved file
//! holds together.

use serde_json::{Map, Value as Json};
use toml_edit::{DocumentMut, Item};

use super::document::{self, Path, Seg};
use super::form::{Field, Values, place};
use super::kinds::Kind;
use super::resolved::{Capabilities, Resolved, Source, Value as Resolution};
use crate::model::daemon::Feed;

const ROOT: &str = "profiles";
/// How many configured values a model or effort field offers at once.
const OFFERED: usize = 8;

/// One profile as its list row shows it: what it runs, and whether the workspace defaults to it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    pub harness: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub default: bool,
    /// The harness kind, as `kinds::Catalog::profile` reads it; none for an unknown harness.
    pub kind: Option<Kind>,
}

fn set(values: &Values, path: &Path) -> Option<String> {
    Some(values.text(path)).filter(|text| !text.trim().is_empty())
}

/// `default` is the profile the workspace defaults to, as [`Taken`] reads it.
pub fn summary(values: &Values, name: &str, default: Option<&str>) -> Summary {
    let key = |key: &str| set(values, &Path::entry(ROOT, name, key));
    Summary {
        harness: key("harness"),
        model: key("model"),
        effort: key("effort"),
        default: default == Some(name),
        kind: None,
    }
}

/// What a profile's harness kind lets it run. corrald still decides each launch.
pub fn kind_words(kind: Option<Kind>) -> String {
    match kind {
        Some(kind) => format!("{} profile · {}", kind.label(), kind.jobs()),
        None => {
            "Unknown harness: name a configured or built-in harness to run this profile.".into()
        }
    }
}

/// The key a profile's field edits: harness, model, effort or args.
pub fn key_of(field: &Field) -> Option<&str> {
    match field.path.0.last() {
        Some(Seg::Key(key)) => Some(key.as_str()),
        _ => None,
    }
}

impl Summary {
    /// The model in full, or that the harness picks it.
    pub fn model_words(&self) -> String {
        self.model
            .clone()
            .unwrap_or_else(|| "harness default model".into())
    }

    /// The harness, its kind and effort: "claude (Command) · effort high".
    pub fn runs_words(&self) -> String {
        let harness = self.harness.as_deref().unwrap_or("harness unset");
        let harness = match self.kind {
            Some(kind) => format!("{harness} ({})", kind.label()),
            None => harness.to_owned(),
        };
        match &self.effort {
            Some(effort) => format!("{harness} · effort {effort}"),
            None => format!("{harness} · default effort"),
        }
    }
}

/// Said beside the profile the workspace defaults to.
pub const DEFAULT_MARK: &str = "workspace default";

/// The profiles whose name, harness, model or effort contain every word of `query`, ignoring
/// case; all of them for an empty query.
pub fn filtered(names: &[String], values: &Values, query: &str) -> Vec<String> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    names
        .iter()
        .filter(|name| {
            if words.is_empty() {
                return true;
            }
            let shown = summary(values, name, None);
            let haystack = [
                Some(name.as_str()),
                shown.harness.as_deref(),
                shown.model.as_deref(),
                shown.effort.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .cloned()
        .collect()
}

pub const SEARCH: &str = "Search profiles";
pub const NEW: &str = "New profile";
pub const DUPLICATE: &str = "Duplicate";
pub const BACK: &str = "Profiles";
pub const MORE: &str = "More";
pub const EMPTY: &str = "No profiles defined in this file; corral's built-in profiles still apply.";
pub const NOTE: &str = "A profile is what every launch names: a harness, its model and effort, and for Pi one config. Its harness's kind decides which jobs it can run.";

pub fn no_match(query: &str) -> String {
    format!("No profile matches “{}”.", query.trim())
}

/// What the name panel makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Naming {
    New,
    /// A copy of the named profile, its whole table.
    Duplicate(String),
    /// The named profile under a new name, with every setting that names it.
    Rename(String),
}

impl Naming {
    pub fn title(&self) -> String {
        match self {
            Naming::New => "Name the new profile".into(),
            Naming::Duplicate(from) => format!("Name the copy of {from}"),
            Naming::Rename(from) => format!("Rename {from}"),
        }
    }

    /// The button's words for the name as checked: a new name that overrides a built-in
    /// profile says so on the button that makes it; a rename says how many settings it
    /// rewrites (`writes`).
    pub fn action(&self, check: &Check, writes: usize) -> String {
        match (self, check) {
            (Naming::Rename(_), _) => match writes {
                0 => "Rename profile".into(),
                1 => "Rename and update 1 reference".into(),
                n => format!("Rename and update {n} references"),
            },
            (_, Check::Overrides(_)) => "Override built-in profile".into(),
            (Naming::New, _) => "Add profile".into(),
            (Naming::Duplicate(_), _) => "Duplicate profile".into(),
        }
    }

    /// The name the field starts with: empty for a new profile, a free `<name>-copy` for a
    /// duplicate, the current name for a rename.
    pub fn initial(&self, taken: &Taken) -> String {
        match self {
            Naming::New => String::new(),
            Naming::Duplicate(from) => copy_name(taken, from),
            Naming::Rename(from) => from.clone(),
        }
    }
}

/// Why a rename cannot take a name the checks let through: the engine's profile names.
pub const RENAME_CHARS: &str = "Use letters, digits, - and _ in a profile's name.";
pub const RENAME: &str = "Rename…";

pub const NAME_LABEL: &str = "Profile name";

/// What a new profile's name may land on: every key under the draft's `[profiles]`, a table
/// or not, and each profile corral reports built in; with the profile the workspace defaults
/// to, the draft's `defaults.profile` else corral's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Taken {
    tables: Vec<String>,
    values: Vec<String>,
    built_in: Vec<String>,
    pub default: Option<String>,
    /// `profiles` holds a value rather than a table, so nothing can be added under it.
    blocked: bool,
}

impl Taken {
    pub fn read(draft: &str, feed: &Feed) -> Self {
        let built_in = feed.settings.as_ref();
        let built_in = built_in.and_then(|settings| settings.built_in_defaults.as_ref());
        Self::of(document::parse(draft).ok().as_ref(), built_in)
    }

    /// `built_in` is the daemon's `built_in_defaults`.
    pub fn of(doc: Option<&DocumentMut>, built_in: Option<&Map<String, Json>>) -> Self {
        let mut taken = Self::default();
        match doc.and_then(|doc| doc.get(ROOT)).map(Item::as_table_like) {
            Some(Some(table)) => {
                for (key, item) in table.iter() {
                    let held = if item.is_table_like() {
                        &mut taken.tables
                    } else {
                        &mut taken.values
                    };
                    held.push(key.to_owned());
                }
            }
            Some(None) => taken.blocked = true,
            None => {}
        }
        let table = |name: &str| built_in?.get(name)?.as_object();
        taken.built_in = table(ROOT)
            .map(|profiles| profiles.keys().cloned().collect())
            .unwrap_or_default();
        let named = doc.and_then(|doc| document::get(doc, &Path::of(&["defaults", "profile"])));
        taken.default = match named {
            Some(item) => item.as_str().map(str::to_owned),
            None => table("defaults")
                .and_then(|defaults| defaults.get("profile")?.as_str())
                .map(str::to_owned),
        }
        .filter(|name| !name.trim().is_empty());
        taken
    }

    fn holds(&self, name: &str) -> bool {
        [&self.tables, &self.values, &self.built_in]
            .iter()
            .any(|names| names.iter().any(|held| held == name))
    }

    /// What `typed` would land on as a new profile's name.
    pub fn check(&self, typed: &str) -> Check {
        let name = typed.trim();
        let has = |names: &[String]| names.iter().any(|held| held == name);
        if name.is_empty() {
            Check::Empty
        } else if self.blocked {
            Check::Refused(
                "profiles in this file holds a value, not a table, so no profile can be added here. Fix it in File.".into(),
            )
        } else if has(&self.tables) {
            Check::Refused(format!("A profile named {name} already exists."))
        } else if has(&self.values) {
            Check::Refused(format!(
                "profiles.{name} is already set in this file, but not as a profile table. Change or remove it in File."
            ))
        } else if has(&self.built_in) {
            let default = if self.default.as_deref() == Some(name) {
                ", including as the workspace default"
            } else {
                ""
            };
            Check::Overrides(format!(
                "{name} is one of corral's built-in profiles. A profile of that name in this file overrides it everywhere {name} is used{default}."
            ))
        } else {
            Check::Free
        }
    }
}

/// What the name panel says of the name typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// Nothing typed: the button waits for a name.
    Empty,
    Free,
    /// Why the name cannot be used.
    Refused(String),
    /// The name is a built-in profile's, which a profile here overrides: the warning, which
    /// the button's words confirm.
    Overrides(String),
}

impl Check {
    pub fn ready(&self) -> bool {
        matches!(self, Check::Free | Check::Overrides(_))
    }
}

/// A free name for a copy of `from`: `from-copy`, then `from-copy-2` and on, past every key
/// of the draft and every built-in profile.
pub fn copy_name(taken: &Taken, from: &str) -> String {
    let first = format!("{from}-copy");
    if !taken.holds(&first) {
        return first;
    }
    (2..)
        .map(|n| format!("{from}-copy-{n}"))
        .find(|name| !taken.holds(name))
        .unwrap_or(first)
}

/// A key of the draft that names a profile, with where it shows in owner words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub path: Path,
    pub place: String,
}

/// Every key of the draft the engine reads as a profile name and that names `name`: the
/// workspace's worker profile, each project's worker profile and reviewer, each profile's
/// `extends`, and each routing rule's profile.
pub fn references(doc: &DocumentMut, name: &str) -> Vec<Reference> {
    let mut paths = vec![Path::of(&["defaults", "profile"])];
    for project in document::names(doc, "projects") {
        for key in ["profile", "reviewer"] {
            paths.push(Path::entry("projects", &project, key));
        }
    }
    for profile in document::names(doc, ROOT) {
        paths.push(Path::entry(ROOT, &profile, "extends"));
    }
    paths.extend((0..document::rule_count(doc)).map(|index| Path::rule(index, "profile")));
    paths
        .into_iter()
        .filter(|path| document::get(doc, path).and_then(Item::as_str) == Some(name))
        .map(|path| Reference {
            place: place(&path),
            path,
        })
        .collect()
}

/// The words over Remove: what removing changes, and how many settings in the draft still
/// name the profile (`named`; inherited uses follow their source and are not counted). A
/// built-in profile of the same name may stay behind it, so they do not predict a refusal.
pub fn removal(name: &str, named: usize) -> String {
    let unchanged = "References are unchanged; update them, or Rename instead, if this profile will no longer be available.";
    match named {
        0 => format!(
            "Remove {name} from the draft? Nothing else in this file names it. Save sends the change; Discard brings it back."
        ),
        1 => format!("1 setting in this file names {name}. {unchanged}"),
        n => format!("{n} settings in this file name {name}. {unchanged}"),
    }
}

pub const REMOVE: &str = "Remove profile";
pub const REMOVE_ANYWAY: &str = "Remove anyway";
pub const REMOVE_MENU: &str = "Remove profile…";
pub const CANCEL: &str = "Cancel";

/// The values of `key` (model or effort) the other profiles running the same harness as
/// `profile` set, in list order, each once.
pub fn offers(values: &Values, names: &[String], profile: &str, key: &str) -> Vec<String> {
    let harness = |name: &str| set(values, &Path::entry(ROOT, name, "harness"));
    let own = harness(profile);
    let mut offered: Vec<String> = Vec::new();
    for name in names.iter().filter(|name| name.as_str() != profile) {
        if harness(name) != own {
            continue;
        }
        if let Some(value) = set(values, &Path::entry(ROOT, name, key))
            && !offered.contains(&value)
        {
            offered.push(value);
        }
    }
    offered.truncate(OFFERED);
    offered
}

/// The caption before a model or effort field's offered values.
pub fn offers_caption(key: &str) -> &'static str {
    match key {
        "model" => "Configured model suggestions",
        _ => "Configured effort suggestions",
    }
}

/// The button that unsets a model or effort, so the harness picks it.
pub const HARNESS_DEFAULT: &str = "Use harness default";

pub fn field_note(key: &str) -> &'static str {
    match key {
        "model" => "as the harness's CLI names it; any text",
        _ => "as the harness's CLI takes it; any text",
    }
}

/// The fields a profile shows open, in this order.
pub const BASIC: [&str; 5] = ["harness", "model", "effort", "config", "description"];
/// The fields folded under Advanced, in this order.
pub const ADVANCED: [&str; 5] = ["extends", "mode", "fallback", "service_tier", "args"];

/// Advanced's toggle: how many of its fields the profile sets itself and how many it takes
/// from the profile it extends, folded or open.
pub fn advanced(open: bool, set: usize, inherited: usize) -> String {
    let mut words = vec![if open { "Hide advanced" } else { "Advanced" }.to_owned()];
    words.push(format!("{set} set"));
    if inherited > 0 {
        words.push(format!("{inherited} inherited"));
    }
    words.join(" · ")
}

/// How many Advanced fields of `resolved` the profile sets and how many it inherits.
pub fn advanced_counts(resolved: &[Resolved]) -> (usize, usize) {
    let advanced = resolved.iter().filter(|row| {
        matches!(row.key.0.last(), Some(Seg::Key(key)) if ADVANCED.contains(&key.as_str()))
    });
    advanced.fold((0, 0), |(set, inherited), row| match row.source {
        Source::Own { .. } => (set + 1, inherited),
        Source::Extends(_) => (set, inherited + 1),
        Source::BuiltIn | Source::Unset => (set, inherited),
    })
}

pub const USED_BY: &str = "Used by";
pub const UNUSED: &str = "Nothing yet. Pick it in Who runs what, a routing rule or a project.";
const INHERITED: &str = "inherited";

/// A use's chip: its label, marked inherited when it is, unless the label already says so.
pub fn use_words(label: &str, inherited: bool) -> String {
    if inherited && !label.contains(INHERITED) {
        format!("{label} · {INHERITED}")
    } else {
        label.to_owned()
    }
}

pub const RESOLVED: &str = "Resolved";

pub fn resolved_note(name: &str) -> String {
    format!("What corral-next profiles resolve {name} prints, computed from the draft.")
}

/// A resolved field's value as the table shows it.
pub fn resolved_value(value: Option<&Resolution>) -> String {
    match value {
        Some(Resolution::Text(text)) => text.clone(),
        Some(Resolution::Lines(lines)) if lines.is_empty() => "none (empty list)".into(),
        Some(Resolution::Lines(lines)) => lines.join(", "),
        None => "not set".into(),
    }
}

/// Where a resolved field's value comes from.
pub fn resolved_source(source: &Source) -> String {
    match source {
        Source::Own { file } => format!("own · {file}"),
        Source::Extends(parent) => format!("extends {parent}"),
        Source::BuiltIn => "built-in".into(),
        Source::Unset => "unset".into(),
    }
}

pub const CAPABILITIES: &str = "Capabilities";
/// A Pi profile without a capability set: what it loses.
pub const NO_SET: &str = "No capability set: no MCP, no repository skills, no task tool. Also no hosted tools or web; only bundled skills and AGENTS.md load.";
pub const CHOOSE_SET: &str = "Choose a set";

/// What a Pi profile's capability set gives it, after the set's name.
pub fn capability_words(caps: &Capabilities) -> String {
    let list = |items: &[String]| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items.join(", ")
        }
    };
    let on = |on: bool| if on { "on" } else { "off" };
    let task = match (caps.has_task_tool, caps.children.is_empty()) {
        (false, _) => "no task tool".to_owned(),
        (true, true) => "task tool · default children only".to_owned(),
        (true, false) => format!("task tool · children {}", caps.children.join(", ")),
    };
    [
        format!("MCP {}", list(&caps.mcp)),
        format!("skills {}", on(caps.skills)),
        format!("hosted {}", list(&caps.hosted_tools)),
        format!("web {}", on(caps.web)),
        task,
    ]
    .join(" · ")
}

/// Said of a profile whose runtime is not Pi: capability sets do not apply.
pub fn not_pi(kind: Option<Kind>) -> &'static str {
    match kind {
        Some(Kind::Acp) => {
            "ACP agents bring their own tools; capability sets are Pi only. ACP profiles cannot run Ask, reviews or children."
        }
        Some(_) => "This runtime brings its own tools; capability sets are Pi only.",
        None => "Capability sets are Pi only; name a Pi runtime to give this profile one.",
    }
}

pub const PRESETS: &str = "New from preset";

/// A free name for a new profile starting from `base`: `base`, then `base-2` and on.
pub fn free_name(taken: &Taken, base: &str) -> String {
    if !taken.holds(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|name| !taken.holds(name))
        .unwrap_or_else(|| base.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "[defaults]\nprofile = \"fast\"\n\n[profiles.fast]\nharness = \"claude\"\nmodel = \"claude-sonnet-5-5\"\n\n[profiles.deep]\nharness = \"claude\"\nmodel = \"claude-opus-5-5\"\neffort = \"high\"\n\n[profiles.local]\nharness = \"pi\"\nmodel = \"qwen\"\n\n[profiles.twin]\nharness = \"claude\"\nmodel = \"claude-opus-5-5\"\n\n[projects.site]\npath = \"site\"\nreviewer = \"fast\"\n\n[projects.app]\npath = \"app\"\nprofile = \"deep\"\n\n[[routing]]\nprofile = \"fast\"\n\n[[routing]]\nprofile = \"deep\"\n";

    fn names() -> Vec<String> {
        ["fast", "deep", "local", "twin"].map(String::from).to_vec()
    }

    /// Removing a profile left a project's reviewer or a routing rule naming it unannounced, so
    /// the refusal came only at Save.
    #[test]
    fn every_key_the_engine_reads_as_a_profile_is_a_reference() {
        let doc = document::parse(FILE).unwrap();
        let found: Vec<String> = references(&doc, "fast")
            .into_iter()
            .map(|reference| reference.path.to_string())
            .collect();
        assert_eq!(
            found,
            [
                "defaults.profile",
                "projects.site.reviewer",
                "routing[0].profile"
            ]
        );
        assert!(references(&doc, "local").is_empty());
    }

    /// A model offered from another harness's profile runs nowhere on this one.
    #[test]
    fn offered_models_come_from_other_profiles_of_the_same_harness_once() {
        let values = Values::of(FILE);
        assert_eq!(
            offers(&values, &names(), "fast", "model"),
            ["claude-opus-5-5"]
        );
        assert_eq!(
            offers(&values, &names(), "local", "model"),
            Vec::<String>::new()
        );
    }

    fn built_in() -> Map<String, Json> {
        let json =
            r#"{"defaults": {"profile": "default"}, "profiles": {"default": {}, "deep-copy": {}}}"#;
        serde_json::from_str(json).unwrap()
    }

    /// A taken name would have made the new profile's table land on an existing one, and a
    /// scalar under `[profiles]` was missed because only tables were listed, so Add did nothing.
    #[test]
    fn every_key_under_profiles_is_refused_and_a_copy_passes_them_and_the_built_ins() {
        let file = format!("[profiles]\nstray = \"x\"\n\n{FILE}\n[profiles.\"deep-copy-2\"]\n");
        let doc = document::parse(&file).unwrap();
        let taken = Taken::of(Some(&doc), Some(&built_in()));
        assert!(matches!(taken.check(" deep "), Check::Refused(_)));
        assert!(matches!(taken.check("stray"), Check::Refused(words) if words.contains("File")));
        assert_eq!(taken.check("quick"), Check::Free);
        assert_eq!(taken.check(" "), Check::Empty);
        assert_eq!(copy_name(&taken, "deep"), "deep-copy-3");
        let blocked = document::parse("profiles = \"x\"\n").unwrap();
        let blocked = Taken::of(Some(&blocked), None);
        assert!(matches!(blocked.check("quick"), Check::Refused(_)));
    }

    /// New and Duplicate silently shadowed a built-in profile, the implicit workspace default
    /// among them.
    #[test]
    fn a_built_in_name_warns_and_names_the_workspace_default_it_overrides() {
        let doc = document::parse("[profiles.fast]\nharness = \"claude\"\n").unwrap();
        let taken = Taken::of(Some(&doc), Some(&built_in()));
        assert_eq!(taken.default.as_deref(), Some("default"));
        let check = taken.check("default");
        assert!(matches!(&check, Check::Overrides(words) if words.contains("workspace default")));
        assert!(check.ready());
        assert_eq!(Naming::New.action(&check, 0), "Override built-in profile");
        assert_eq!(Naming::New.action(&taken.check("quick"), 0), "Add profile");
        // The draft's own default wins over corral's.
        let doc = document::parse(FILE).unwrap();
        assert_eq!(
            Taken::of(Some(&doc), Some(&built_in())).default.as_deref(),
            Some("fast")
        );
        let values = Values::of(FILE);
        assert!(summary(&values, "fast", Some("fast")).default);
        assert!(!summary(&values, "deep", Some("fast")).default);
    }
}
