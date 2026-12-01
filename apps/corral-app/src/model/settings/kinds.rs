//! Harness kinds and the jobs each runs, derived as the engine derives them: a harness's
//! explicit `kind`, else ACP when it has `acp_argv`, else Pi for the harness named `pi`, else a
//! command; a profile with a `mode` is ACP whatever its harness. A profile whose `extends`
//! names a profile that extends nothing takes its harness and mode when it sets none. Read from
//! the draft over corral's reported built-ins, or from the configuration corrald serves; corrald
//! still decides whether a profile may run a job.

use std::collections::BTreeMap;

use serde_json::{Map, Value as Json};
use toml_edit::{DocumentMut, Item};

use super::harnesses;
use crate::model::daemon::Feed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pi,
    Acp,
    Command,
}

/// What a profile is launched for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Worker,
    Reviewer,
    Chat,
    Automation,
    Session,
    Child,
}

impl Job {
    pub const ALL: [Job; 6] = [
        Job::Worker,
        Job::Reviewer,
        Job::Chat,
        Job::Automation,
        Job::Session,
        Job::Child,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Job::Worker => "task worker",
            Job::Reviewer => "task reviewer",
            Job::Chat => "chat and Ask",
            Job::Automation => "automation agent",
            Job::Session => "Build or Code session",
            Job::Child => "child agent",
        }
    }
}

/// The profile keys only some kinds take.
pub const KIND_KEYS: [&str; 4] = ["mode", "fallback", "service_tier", "config"];

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Pi, Kind::Acp, Kind::Command];

    pub const fn runs(self, job: Job) -> bool {
        match self {
            Kind::Pi => true,
            Kind::Acp => matches!(job, Job::Worker | Job::Session),
            Kind::Command => matches!(job, Job::Worker | Job::Reviewer),
        }
    }

    /// The value of a harness's `kind` key.
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Pi => "pi",
            Kind::Acp => "acp",
            Kind::Command => "command",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.word() == word.trim())
    }

    pub const fn label(self) -> &'static str {
        match self {
            Kind::Pi => "Pi",
            Kind::Acp => "ACP",
            Kind::Command => "Command",
        }
    }

    /// The jobs a profile of this kind can run, in words.
    pub fn jobs(self) -> String {
        if Job::ALL.into_iter().all(|job| self.runs(job)) {
            return "Runs every job".into();
        }
        let jobs: Vec<&str> = Job::ALL
            .into_iter()
            .filter(|job| self.runs(*job))
            .map(Job::label)
            .collect();
        format!("Runs as {}", jobs.join(" and "))
    }

    /// Whether a profile of this kind takes `key`; every kind takes the keys not named here.
    pub fn accepts(self, key: &str) -> bool {
        match key {
            "mode" => self == Kind::Acp,
            "fallback" | "service_tier" | "config" => self == Kind::Pi,
            "args" => self != Kind::Acp,
            _ => true,
        }
    }
}

/// One profile as far as its kind goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProfileRow {
    harness: Option<String>,
    mode: bool,
    extends: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct HarnessRow {
    kind: Option<String>,
    argv: bool,
}

/// The profiles and harnesses a kind is read from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    profiles: BTreeMap<String, ProfileRow>,
    harnesses: BTreeMap<String, HarnessRow>,
}

fn text(row: &Json, key: &str) -> Option<String> {
    row.get(key)?.as_str().map(str::to_owned)
}

fn set(row: &Json, key: &str) -> bool {
    row.get(key).is_some_and(|value| !value.is_null())
}

impl Catalog {
    /// The engine's own built-ins, for a daemon that reports none.
    fn engine_defaults() -> Self {
        let mut catalog = Self::default();
        for key in harnesses::keys() {
            catalog.harnesses.insert(key.into(), HarnessRow::default());
            catalog.profiles.insert(
                key.into(),
                ProfileRow {
                    harness: Some(key.into()),
                    ..ProfileRow::default()
                },
            );
        }
        catalog.profiles.insert(
            "omp-sol".into(),
            ProfileRow {
                harness: Some("omp".into()),
                ..ProfileRow::default()
            },
        );
        catalog
    }

    /// Each row of a configuration in JSON replaces the one of that name.
    fn overlay_json(&mut self, config: &Map<String, Json>) {
        let rows = |table: &str| {
            config
                .get(table)
                .and_then(Json::as_object)
                .into_iter()
                .flatten()
        };
        for (name, row) in rows("harnesses") {
            let row = HarnessRow {
                kind: text(row, "kind"),
                argv: set(row, "acp_argv"),
            };
            self.harnesses.insert(name.clone(), row);
        }
        for (name, row) in rows("profiles") {
            let row = ProfileRow {
                harness: text(row, "harness"),
                mode: set(row, "mode"),
                extends: text(row, "extends"),
            };
            self.profiles.insert(name.clone(), row);
        }
    }

    /// The configuration `config` (a whole file or what corrald serves) over the built-ins.
    pub fn json(config: &Map<String, Json>, built_in: Option<&Map<String, Json>>) -> Self {
        let mut catalog = match built_in {
            Some(built_in) => {
                let mut catalog = Self::default();
                catalog.overlay_json(built_in);
                catalog
            }
            None => Self::engine_defaults(),
        };
        catalog.overlay_json(config);
        catalog
    }

    /// The draft over corral's reported built-ins: a table in the draft replaces the built-in
    /// of its name, even one that names no harness.
    pub fn of(doc: Option<&DocumentMut>, built_in: Option<&Map<String, Json>>) -> Self {
        let mut catalog = Self::json(&Map::new(), built_in);
        let rows = |root: &str| {
            doc.and_then(|doc| doc.get(root)?.as_table_like())
                .into_iter()
                .flat_map(|table| table.iter())
                .filter_map(|(name, item)| Some((name.to_owned(), item.as_table_like()?)))
        };
        let text = |row: &dyn toml_edit::TableLike, key: &str| {
            row.get(key).and_then(Item::as_str).map(str::to_owned)
        };
        for (name, row) in rows("harnesses") {
            let row = HarnessRow {
                kind: text(row, "kind"),
                argv: row.get("acp_argv").is_some(),
            };
            catalog.harnesses.insert(name, row);
        }
        for (name, row) in rows("profiles") {
            let row = ProfileRow {
                harness: text(row, "harness"),
                mode: row.get("mode").is_some(),
                extends: text(row, "extends"),
            };
            catalog.profiles.insert(name, row);
        }
        catalog
    }

    fn built_in(feed: &Feed) -> Option<&Map<String, Json>> {
        feed.settings.as_ref()?.built_in_defaults.as_ref()
    }

    /// The draft as the Configuration editor holds it.
    pub fn read(draft: &str, feed: &Feed) -> Self {
        let doc = super::document::parse(draft).ok();
        Self::drafted(doc.as_ref(), feed)
    }

    pub fn drafted(doc: Option<&DocumentMut>, feed: &Feed) -> Self {
        Self::of(doc, Self::built_in(feed))
    }

    /// The configuration corrald serves.
    pub fn served(feed: &Feed) -> Self {
        let empty = Map::new();
        let config = feed
            .settings
            .as_ref()
            .map_or(&empty, |settings| &settings.config);
        Self::json(config, Self::built_in(feed))
    }

    /// Every profile name, built-ins included, in name order.
    pub fn profiles(&self) -> impl Iterator<Item = &str> {
        self.profiles.keys().map(String::as_str)
    }

    /// A known harness's kind.
    pub fn harness(&self, name: &str) -> Option<Kind> {
        let row = self.harnesses.get(name)?;
        Some(match row.kind.as_deref().and_then(Kind::parse) {
            Some(kind) => kind,
            None if row.argv => Kind::Acp,
            None if name == "pi" => Kind::Pi,
            None => Kind::Command,
        })
    }

    /// A known profile's kind; none for an unknown profile or harness.
    pub fn profile(&self, name: &str) -> Option<Kind> {
        let row = self.profiles.get(name)?;
        let parent = row
            .extends
            .as_deref()
            .and_then(|parent| self.profiles.get(parent))
            .filter(|parent| parent.extends.is_none());
        if row.mode || parent.is_some_and(|parent| parent.mode) {
            return Some(Kind::Acp);
        }
        let harness = row
            .harness
            .as_deref()
            .filter(|harness| !harness.is_empty())
            .or_else(|| parent?.harness.as_deref())?;
        self.harness(harness)
    }

    /// The profiles that can run `job`, in name order.
    pub fn running(&self, job: Job) -> Vec<String> {
        self.profiles()
            .filter(|name| self.profile(name).is_some_and(|kind| kind.runs(job)))
            .map(str::to_owned)
            .collect()
    }
}
