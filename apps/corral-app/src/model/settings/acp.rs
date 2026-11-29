//! Opt-in ACP setup and owner-initiated, prompt-free observations.

use corral_protocol::acp::{AcpProbe, HarnessAcpProbe};
use corral_protocol::app::ACP_SETTINGS_V1;
use toml_edit::{Array, DocumentMut, Item, Value};

use super::{
    State,
    document::{self, Path},
    editor::Editor,
    form::built_in_table,
    harnesses,
    live::{Standing, standing},
    profiles::{Check, Taken},
};
use crate::model::{Id, daemon::Feed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Agy,
    AgyAuto,
    OpenCode,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Agy, Self::AgyAuto, Self::OpenCode];

    pub fn label(self) -> &'static str {
        match self {
            Self::Agy => "Add agy (harness default)",
            Self::AgyAuto => "Add agy-auto (request Auto)",
            Self::OpenCode => "Add OpenCode (harness default)",
        }
    }

    pub fn profile(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::AgyAuto => "agy-auto",
            Self::OpenCode => "opencode",
        }
    }

    fn harness(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Agy | Self::AgyAuto => ("agy", &["agy", "acp", "--sandbox"]),
            Self::OpenCode => ("opencode", &["opencode", "acp"]),
        }
    }

    fn insert(self, doc: &mut DocumentMut, feed: &Feed) -> Result<(), String> {
        let profile = self.profile();
        let (harness, argv) = self.harness();
        if ["harnesses", "profiles"]
            .iter()
            .any(|root| doc.get(root).is_some_and(|item| !item.is_table_like()))
        {
            return Err("Harnesses or profiles is not a table. Fix it in File first.".into());
        }
        let defaults = feed
            .settings
            .as_ref()
            .and_then(|s| s.built_in_defaults.as_ref());
        let taken = Taken::of(Some(doc), defaults);
        if !matches!(taken.check(profile), Check::Free)
            || taken.default.as_deref() == Some(profile)
            || harnesses::builtin(profile).is_some()
            || !super::profiles::references(doc, profile).is_empty()
        {
            return Err(format!(
                "The preset cannot add {profile}: the name is already used. Edit the existing configuration instead."
            ));
        }
        let existing = document::get(doc, &Path::of(&["harnesses", harness]));
        if let Some(existing) = existing {
            let matching = existing.as_table_like().is_some_and(|table| {
                table.len() == 1
                    && table
                        .get("acp_argv")
                        .and_then(Item::as_array)
                        .is_some_and(|args| {
                            args.iter()
                                .map(Value::as_str)
                                .eq(argv.iter().copied().map(Some))
                        })
            });
            if !matching {
                return Err(format!(
                    "Harness {harness} already exists with different settings. The preset will not replace it."
                ));
            }
        } else {
            if harnesses::builtin(harness).is_some()
                || built_in_table(feed, "harnesses")
                    .is_some_and(|table| table.contains_key(harness))
            {
                return Err(format!(
                    "Harness {harness} is built in. The preset will not override it."
                ));
            }
            if document::names(doc, "profiles")
                .iter()
                .any(|name| profile_harness(doc, name) == Some(harness))
            {
                return Err(format!(
                    "An existing profile already names {harness}. Configure that harness explicitly instead."
                ));
            }
            document::add_entry(doc, "harnesses", harness);
            let args: Array = argv.iter().copied().collect();
            document::set(
                doc,
                &Path::entry("harnesses", harness, "acp_argv"),
                Value::Array(args),
            );
        }
        document::add_entry(doc, "profiles", profile);
        document::set(
            doc,
            &Path::entry("profiles", profile, "harness"),
            Value::from(harness),
        );
        if self == Self::AgyAuto {
            document::set(
                doc,
                &Path::entry("profiles", profile, "acp_mode"),
                Value::from("auto"),
            );
        }
        Ok(())
    }
}

fn profile_harness<'a>(doc: &'a DocumentMut, profile: &str) -> Option<&'a str> {
    document::get(doc, &Path::entry("profiles", profile, "harness"))?.as_str()
}

pub fn is_acp(doc: &DocumentMut, profile: &str) -> bool {
    profile_harness(doc, profile).is_some_and(|harness| {
        document::get(doc, &Path::entry("harnesses", harness, "acp_argv")).is_some()
    })
}

/// Keep the local reply tied to the daemon and the exact saved revision the owner saw.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Subject {
    profile: String,
    revision: String,
    store: Option<String>,
}

fn subject(editor: &Editor, feed: &Feed, profile: &str) -> Result<Subject, &'static str> {
    let draft = document::parse(&editor.draft).map_err(|_| "Fix the draft before probing.")?;
    if !is_acp(&draft, profile) {
        return Err("Probe requires a configured ACP profile.");
    }
    let saved = editor
        .saved
        .as_deref()
        .and_then(|saved| document::parse(saved).ok());
    let matches = saved.as_ref().is_some_and(|saved| {
        let row = |doc, path: &Path| {
            document::get(doc, path)
                .and_then(|item| item.clone().into_value().ok())
                .map(|value| value.to_string())
        };
        let same = |path| row(&draft, &path) == row(saved, &path);
        same(Path::of(&["profiles", profile]))
            && profile_harness(&draft, profile)
                .is_some_and(|name| same(Path::of(&["harnesses", name])))
    });
    if !matches {
        return Err("Save this profile and its harness before probing.");
    }
    let revision = editor.revision.as_ref().filter(|revision| {
        standing(feed) == Standing::Ready
            && feed.settings.as_ref().is_some_and(|settings| {
                settings.problem.is_none() && settings.revision.as_ref() == Some(revision)
            })
    });
    let revision = revision.ok_or("The saved profile is not current on the daemon. Wait for Settings to refresh or read the file again.")?;
    Ok(Subject {
        profile: profile.into(),
        revision: revision.clone(),
        store: feed.store.clone(),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pending: Option<(Subject, Id)>,
    reply: Option<(Subject, Result<AcpProbe, String>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub blocked: Option<&'static str>,
    pub running: bool,
    pub last: Option<AcpProbe>,
    pub error: Option<String>,
}

impl Probe {
    pub fn observe(
        &self,
        editor: &Editor,
        feed: &Feed,
        profile: &str,
        fixture: bool,
    ) -> Observation {
        let target = subject(editor, feed, profile);
        let blocked = if fixture || !feed.ready() {
            Some("Probe requires a live, enrolled connection to the daemon.")
        } else if !feed.capable(ACP_SETTINGS_V1) {
            Some("This daemon does not support ACP probes.")
        } else if self.pending.is_some() || editor.waiting.is_some() {
            Some("Wait for the running request to finish.")
        } else {
            target.as_ref().err().copied()
        };
        let reply = self
            .reply
            .as_ref()
            .and_then(|(subject, reply)| (target.as_ref().ok() == Some(subject)).then_some(reply));
        let projected = target.as_ref().ok().and_then(|_| {
            feed.settings
                .as_ref()?
                .acp_probes
                .iter()
                .find(|observation| observation.profile == profile)
        });
        let local = reply.and_then(|reply| reply.as_ref().ok());
        let last = [projected, local]
            .into_iter()
            .flatten()
            .max_by_key(|probe| probe.probed_at.parse::<jiff::Timestamp>().ok())
            .cloned();
        Observation {
            blocked,
            running: self
                .pending
                .as_ref()
                .is_some_and(|(pending, _)| pending.profile == profile),
            last,
            error: reply.and_then(|reply| reply.as_ref().err()).cloned(),
        }
    }

    pub fn pending(&self) -> Option<&Id> {
        self.pending.as_ref().map(|(_, key)| key)
    }

    pub fn unsent(&mut self) {
        if let Some((subject, _)) = self.pending.take() {
            self.reply = Some((
                subject,
                Err("Probe was not sent: the connection task is not running.".into()),
            ));
        }
    }

    pub fn settle(&mut self, feed: &Feed) {
        let Some((subject, key)) = self.pending.as_ref() else {
            return;
        };
        let result = match feed.operations.get(key) {
            Some(op) if !op.loading => op
                .decode::<AcpProbe>()
                .filter(|reply| reply.profile == subject.profile)
                .ok_or_else(|| {
                    op.error
                        .as_ref()
                        .map(|e| e.message.clone())
                        .unwrap_or_else(|| "Probe result unavailable.".into())
                }),
            _ if !feed.ready() => Err("Connection lost before receiving the probe result.".into()),
            _ => return,
        };
        self.reply = Some((subject.clone(), result));
        self.pending = None;
    }
}

impl State {
    pub fn add_acp_preset(&mut self, preset: Preset, feed: &Feed) {
        if self.config.saved.is_none() || self.config.waiting.is_some() {
            return;
        }
        let result = document::parse(&self.config.draft).and_then(|mut doc| {
            preset.insert(&mut doc, feed)?;
            Ok(doc.to_string())
        });
        match result {
            Ok(draft) => {
                self.config.draft = draft;
                self.config.problem = None;
            }
            Err(error) => self.config.problem = Some(error),
        }
    }

    /// Recheck the same facts the button displays, even if they changed on click.
    pub fn begin_acp_probe(
        &mut self,
        feed: &Feed,
        profile: &str,
        fixture: bool,
    ) -> Option<(Id, HarnessAcpProbe)> {
        if self
            .acp_probe
            .observe(&self.config, feed, profile, fixture)
            .blocked
            .is_some()
        {
            return None;
        }
        let subject = subject(&self.config, feed, profile).ok()?;
        let key = self.ids.next_id();
        self.acp_probe.pending = Some((subject, key.clone()));
        self.acp_probe.reply = None;
        Some((
            key,
            HarnessAcpProbe {
                profile: profile.into(),
            },
        ))
    }
}

#[cfg(test)]
mod tests;
