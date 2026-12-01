//! The workspace's setup checklist, from the draft and corrald's observations.

use std::collections::BTreeSet;

use corral_protocol::acp::AcpProbeOutcome;
use corral_protocol::rows::HarnessStatus;
use toml_edit::DocumentMut;

use super::document::{self, Path, Seg};
use super::kinds::{Catalog, Kind};
use super::labels::{self, Home};
use super::resolved::Profile;
use super::who_runs::{self, Job};
use super::{automation, configs, routing, used_by};
use crate::model::daemon::Feed;

/// Whether an item needs intervention, may need it, or is only a setup note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Problem,
    Warning,
    Info,
}

/// One fact and its next step. A section-level action may have no specific field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub severity: Severity,
    pub text: String,
    pub key: Option<Path>,
    pub home: Home,
    pub action: &'static str,
}

impl Item {
    fn at(severity: Severity, text: String, key: Path, action: &'static str) -> Self {
        Self {
            severity,
            text,
            home: labels::home(&key),
            key: Some(key),
            action,
        }
    }
}

/// The checklist in severity order. Host observations are never inferred from a draft.
pub fn items(view: &DocumentMut, feed: &Feed) -> Vec<Item> {
    let mut items = Vec::new();
    let routed = who_runs::draft_routing(view, feed);
    let jobs = who_runs::table_with_routing(view, feed, &routed);
    let profiles = document::names(view, "profiles");
    let catalog = Catalog::drafted(Some(view), feed);
    if let Some(settings) = &feed.settings {
        if let Some(problem) = &settings.problem {
            // A disk parse problem opens File, not a form that may not be readable at all.
            let file = problem.file.as_deref().unwrap_or(super::editor::MAIN);
            items.push(Item::at(
                Severity::Problem,
                format!("Configuration on disk needs a fix: {problem}"),
                Path::of(&["file", file]),
                "Open file",
            ));
        }
        let harnesses = document::names(view, "harnesses");
        let referenced = profiles
            .iter()
            .map(String::as_str)
            .chain(jobs.iter().filter_map(|row| row.profile.as_deref()))
            .chain(routed.rules.iter().filter_map(|rule| rule.target.name()))
            .chain(
                routed
                    .projects
                    .iter()
                    .filter_map(|(_, target)| target.name()),
            )
            .filter_map(|name| Profile::find(view, Some(feed), name)?.text("harness"))
            .collect::<BTreeSet<_>>();
        // The inventory includes unused built-in runtimes; their absence alone is not a problem.
        for fact in settings.harness_facts.iter().flatten() {
            if fact.status == HarnessStatus::NotFound
                && (harnesses.contains(&fact.name) || referenced.contains(fact.name.as_str()))
            {
                let where_ = settings.hostname.as_deref().unwrap_or("the daemon host");
                items.push(Item::at(
                    Severity::Problem,
                    format!("Runtime {} was not found on {where_}.", fact.name),
                    Path::of(&["harnesses", &fact.name]),
                    "Open runtime",
                ));
            }
        }
        for profile in &profiles {
            if catalog.profile(profile) != Some(Kind::Acp) {
                continue;
            }
            let outcome = settings
                .acp_probes
                .iter()
                .find(|probe| &probe.profile == profile)
                .map(|probe| &probe.outcome);
            let (severity, detail) = match outcome {
                Some(AcpProbeOutcome::Ok { .. }) => continue,
                Some(AcpProbeOutcome::Error { reason }) => {
                    (Severity::Problem, reason.description())
                }
                Some(AcpProbeOutcome::Other) => (
                    Severity::Warning,
                    "The latest probe did not report a result this app understands.",
                ),
                None => (
                    Severity::Warning,
                    "No probe has been reported for this ACP profile.",
                ),
            };
            items.push(Item::at(
                severity,
                format!("{profile}: {detail}"),
                Path::of(&["profiles", profile]),
                "Open profile",
            ));
        }
        let extensions = document::names(view, "extensions");
        for health in &settings.extensions {
            if !extensions.contains(&health.name)
                || (health.last_error.is_none() && health.skipped == 0)
            {
                continue;
            }
            let detail = match (&health.last_error, health.skipped) {
                (Some(error), 0) => error.clone(),
                (Some(error), n) => format!("{error} · {}", skipped(n)),
                (None, n) => skipped(n),
            };
            items.push(Item::at(
                Severity::Warning,
                format!("Extension {}: {detail}", health.name),
                Path::of(&["extensions", &health.name]),
                "Open extension",
            ));
        }
        let rules = automation::names(view, "rules");
        for health in &settings.automations {
            if let Some(error) = health
                .error
                .as_deref()
                .filter(|_| rules.contains(&health.rule))
            {
                items.push(Item::at(
                    Severity::Problem,
                    format!("Automation {} failed: {error}", health.rule),
                    Path::of(&["automation", "rules", &health.rule]),
                    "Open automation",
                ));
            }
        }
    }
    if document::names(view, "projects").is_empty() {
        items.push(Item {
            severity: Severity::Warning,
            text: "No projects registered. Register a project to run tasks on its board.".into(),
            key: None,
            home: Home::Projects,
            action: "Open Projects",
        });
    }
    if jobs
        .iter()
        .any(|row| row.job == Job::BuildApp && row.profile.is_none())
    {
        items.push(Item::at(
            Severity::Info,
            "Build has no default profile; the app asks which to use at launch.".into(),
            Path::of(&["startup", "build_profile"]),
            "Choose a profile",
        ));
    }
    for rule in &routed.rules {
        if let Some(above) = rule.shadowed_by {
            items.push(Item::at(
                Severity::Warning,
                format!(
                    "Routing rule {} is never reached: rule {} matches every task.",
                    rule.index + 1,
                    above + 1
                ),
                Path(vec![Seg::Key("routing".into()), Seg::Index(rule.index)]),
                "Open rule",
            ));
        }
    }
    let worker_targets = routed
        .rules
        .iter()
        .map(|rule| &rule.target)
        .chain(routed.projects.iter().map(|(_, target)| target))
        .chain(routed.fallback.target());
    let mut seen: BTreeSet<_> = profiles.iter().map(String::as_str).collect();
    let profile_names = profiles.iter().map(|name| (name.as_str(), true)).chain(
        worker_targets
            .filter_map(routing::Target::name)
            .filter(|name| seen.insert(*name))
            .map(|name| (name, false)),
    );
    for (profile, declared) in profile_names {
        let uses = used_by::with_rows(view, &jobs, profile);
        if declared && uses.is_empty() {
            items.push(Item::at(
                Severity::Info,
                format!("Profile {profile} is not used by any job, rule, project or set."),
                Path::of(&["profiles", profile]),
                "Open profile",
            ));
        } else if catalog.profile(profile) == Some(Kind::Pi)
            && Profile::find(view, Some(feed), profile)
                .and_then(|row| row.text("config"))
                .is_none()
        {
            let workers: Vec<_> = uses
                .iter()
                .filter(|usage| can_route_worker(usage.kind, &routed))
                .collect();
            if let Some(source) = workers.first() {
                let names: Vec<_> = workers.iter().map(|usage| usage.label.as_str()).collect();
                // A built-in has no editable profile table; open the setting that chooses it.
                let (key, action) = if declared {
                    (Path::entry("profiles", profile, "config"), "Choose a set")
                } else {
                    (source.key.clone(), "Choose a profile")
                };
                items.push(Item::at(
                    Severity::Warning,
                    format!("Worker profile {profile} ({}) has no capability set: no MCP, no repository skills, no task tool.", names.join(", ")),
                    key,
                    action,
                ));
            }
        }
    }
    if let Some(text) = configs::too_old(feed) {
        items.push(Item {
            severity: Severity::Warning,
            text: text.into(),
            key: None,
            home: Home::Daemon,
            action: "Open This daemon",
        });
    }
    items.sort_by_key(|item| item.severity);
    items
}

fn can_route_worker(kind: used_by::Kind, routed: &routing::Routing) -> bool {
    match kind {
        used_by::Kind::WorkspaceDefault | used_by::Kind::ProjectWorker => {
            routed.catch_all.is_none()
        }
        used_by::Kind::RoutingRule(index) => routed
            .rules
            .get(index)
            .is_some_and(|rule| rule.shadowed_by.is_none()),
        _ => false,
    }
}

fn skipped(n: u64) -> String {
    let noun = if n == 1 { "event" } else { "events" };
    format!("{n} {noun} skipped")
}

/// How many items belong in the Needs attention badge; setup notes do not.
pub fn count(items: &[Item]) -> usize {
    items
        .iter()
        .filter(|item| item.severity != Severity::Info)
        .count()
}

/// The Overview badge in the sidebar: how many items need attention and whether any is a
/// problem (the badge then takes the fail tone, else the warning one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Badge {
    pub count: usize,
    pub problem: bool,
}

impl Badge {
    /// The badge for `items`; none when only setup notes (or nothing) are there.
    pub fn of(items: &[Item]) -> Option<Self> {
        let count = count(items);
        (count > 0).then(|| Self {
            count,
            problem: items.iter().any(|item| item.severity == Severity::Problem),
        })
    }

    /// What assistive technology reads for the Overview row.
    pub fn spoken(self) -> String {
        format!("Overview, {} need attention", self.count)
    }
}

#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
