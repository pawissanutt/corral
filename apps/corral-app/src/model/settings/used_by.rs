//! Links to the settings that use a profile, and a pure plan for renaming it.

use toml_edit::{DocumentMut, Item, Value};

use super::document::{self, Path, Seg};
use super::who_runs::{self, Job, Row, Source};
use super::{automation, configs, profiles};
use crate::model::daemon::Feed;

/// How a setting uses the profile. Rule and hint indices are zero-based, as in TOML paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Startup(Job),
    WorkspaceDefault,
    ProjectWorker,
    ProjectReviewer,
    RoutingRule(usize),
    Child,
    DefaultChild,
    ReviewChild,
    DelegationHint(usize),
    Extends,
    Automation,
}

/// A use in owner words, linking to the field. An inherited use follows its original source
/// and must not be rewritten into a new explicit reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub kind: Kind,
    pub label: String,
    pub key: Path,
    pub inherited: bool,
}

/// Every reference a profile's Used by list shows, plus the inherited startup/default roles.
pub fn used_by(view: &DocumentMut, feed: &Feed, profile: &str) -> Vec<Use> {
    with_rows(view, &who_runs::table(view, feed), profile)
}

pub(super) fn with_rows(view: &DocumentMut, rows: &[Row], profile: &str) -> Vec<Use> {
    let mut uses = references(view, profile);
    for row in rows {
        if row.profile.as_deref() != Some(profile) {
            continue;
        }
        let (kind, label) = match (row.job, &row.source) {
            (Job::BuildApp, Source::InheritedStartup) => {
                (Kind::Startup(Job::BuildApp), "Build (app) · inherited")
            }
            (Job::AskChat, Source::Daemon) => (
                Kind::Startup(Job::AskChat),
                "Ask and Chat · served by corrald",
            ),
            (Job::TaskWorkers, Source::BuiltIn) => {
                (Kind::WorkspaceDefault, "Workspace default · built-in")
            }
            _ => continue,
        };
        if let Some(key) = &row.key {
            uses.push(Use {
                kind,
                label: label.into(),
                key: key.clone(),
                inherited: true,
            });
        }
    }
    uses
}

fn references(view: &DocumentMut, profile: &str) -> Vec<Use> {
    let mut uses = Vec::new();
    let mut add = |kind, label, key| {
        uses.push(Use {
            kind,
            label,
            key,
            inherited: false,
        })
    };
    let named = |key: &Path| document::get(view, key).and_then(Item::as_str) == Some(profile);
    for (field, job) in [
        ("profile", Job::Terminal),
        ("build_profile", Job::BuildApp),
        ("ask_profile", Job::AskChat),
    ] {
        let key = Path::of(&["startup", field]);
        if named(&key) {
            add(Kind::Startup(job), job.label().into(), key);
        }
    }
    // Keep the original finder as the authority for board routes, projects, defaults and extends.
    for reference in profiles::references(view, profile) {
        if let Some((kind, label)) = describe(&reference.path) {
            add(kind, label, reference.path);
        }
    }
    for name in document::names(view, configs::ROOT) {
        let children = configs::path(&name, &["delegation", "children"]);
        if document::get(view, &children)
            .and_then(Item::as_array)
            .is_some_and(|children| children.iter().any(|child| child.as_str() == Some(profile)))
        {
            add(Kind::Child, format!("{name} · child"), children);
        }
        for (field, kind, role) in [
            ("default_child", Kind::DefaultChild, "default child"),
            ("review_child", Kind::ReviewChild, "Build reviewer"),
        ] {
            let key = configs::path(&name, &["delegation", field]);
            if named(&key) {
                add(kind, format!("{name} · {role}"), key);
            }
        }
        for index in 0..configs::route_count(view, &name) {
            let key = configs::route(&name, index, "profile");
            // `default` in a delegation hint is a sentinel, not even a reference to a
            // declared profile of that name. Profile fallback entries are model selectors too.
            if profile != "default" && named(&key) {
                add(
                    Kind::DelegationHint(index),
                    format!("{name} · delegation hint {}", index + 1),
                    key,
                );
            }
        }
    }
    for name in automation::names(view, "agents") {
        let key = automation::path("agents", &name, "profile");
        if named(&key) {
            add(Kind::Automation, format!("Automation agent {name}"), key);
        }
    }
    uses
}

fn describe(key: &Path) -> Option<(Kind, String)> {
    Some(match key.0.as_slice() {
        [Seg::Key(root), Seg::Key(_)] if root == "defaults" => {
            (Kind::WorkspaceDefault, "Workspace default".into())
        }
        [Seg::Key(root), Seg::Key(name), Seg::Key(field)] if root == "projects" => {
            if field == "reviewer" {
                (Kind::ProjectReviewer, format!("Project {name} · reviewer"))
            } else {
                (Kind::ProjectWorker, format!("Project {name} · worker"))
            }
        }
        [Seg::Key(root), Seg::Index(index), Seg::Key(_)] if root == "routing" => (
            Kind::RoutingRule(*index),
            format!("Routing rule {}", index + 1),
        ),
        [Seg::Key(root), Seg::Key(name), Seg::Key(_)] if root == "profiles" => {
            (Kind::Extends, format!("Extended by {name}"))
        }
        _ => return None,
    })
}

/// The table move and reference writes of one rename. Apply the writes to their existing
/// files first, then rename the table in every draft file where `from` exists, in one draft
/// change. A profile may be split across files; copying the merged table loses that split.
#[derive(Debug, Clone)]
pub struct Rename {
    pub from: Path,
    pub to: Path,
    pub writes: Vec<(Path, Value)>,
}

/// Plans a rename of a declared profile. An unavailable or unsafe rename changes nothing.
pub fn rename(view: &DocumentMut, old: &str, new: &str) -> Option<Rename> {
    plan_rename(view, old, new).ok()
}

/// Also explains a refusal to the rename panel. The caller still checks for a built-in
/// name collision via `profiles::Taken` and confirms before applying the plan.
pub fn plan_rename(view: &DocumentMut, old: &str, new: &str) -> Result<Rename, &'static str> {
    if new.is_empty()
        || !new
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(profiles::RENAME_CHARS);
    }
    let profiles = view
        .get("profiles")
        .and_then(Item::as_table_like)
        .filter(|profiles| profiles.get(old).is_some_and(Item::is_table_like))
        .ok_or("The profile to rename is no longer in the draft.")?;
    if old == new || profiles.contains_key(new) {
        return Err("A profile with that name already exists in the draft.");
    }
    let uses = references(view, old);
    if new == "default"
        && uses
            .iter()
            .any(|usage| matches!(usage.kind, Kind::DelegationHint(_)))
    {
        return Err(
            "Cannot rename to default: delegation hints use default for the parent's launch model.",
        );
    }
    let writes = uses
        .into_iter()
        .filter_map(|usage| {
            let item = document::get(view, &usage.key)?;
            let value = if let Some(children) = item.as_array() {
                let mut children = children.clone();
                for child in children
                    .iter_mut()
                    .filter(|child| child.as_str() == Some(old))
                {
                    let decor = child.decor().clone();
                    *child = Value::from(new);
                    *child.decor_mut() = decor;
                }
                Value::Array(children)
            } else {
                Value::from(new)
            };
            Some((usage.key, value))
        })
        .collect();
    Ok(Rename {
        from: Path::of(&["profiles", old]),
        to: Path::of(&["profiles", new]),
        writes,
    })
}

#[cfg(test)]
#[path = "used_by_tests.rs"]
mod tests;
