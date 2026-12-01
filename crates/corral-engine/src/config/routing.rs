use std::collections::BTreeMap;

use anyhow::{Context, Result};
use corral_types::{
    ConfigProblem, PROFILE_NAME_BYTES, ROUTING_ENTRY_BYTES, RouteDraft, RouteReadback,
    RoutingMenuEntry, TaskDifficulty, WorkerRoutePreview, validate_tag,
};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{Config, problem};
use crate::{Next, Op, Task, TaskEdit, as_refusal, refuse};

const GENERAL: &str = "general";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingLabel {
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

impl RoutingLabel {
    fn matches(&self, canonical: &str, tag: &str) -> bool {
        canonical == tag || self.aliases.iter().any(|alias| alias == tag)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoutingRule {
    pub kind: Vec<String>,
    pub size: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub difficulty: Vec<TaskDifficulty>,
    pub title_regex: Option<String>,
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRoute {
    pub profile: String,
    /// The canonical selection: `general` for an explicit ordinary route, any
    /// other label for a specialist, and `None` for overrides or legacy routing.
    pub label: Option<String>,
    pub reason: RouteReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteReason {
    DispatchOverride,
    SavedOverride,
    Rule { index: usize },
    ProjectDefault,
    WorkspaceDefault,
}

impl Config {
    /// Resolve a fresh worker's profile, using the same decision for preview and dispatch.
    /// This is not a check of dispatch prerequisites or a record of any previous run.
    pub fn resolve_worker_route(&self, task: &Task, flag: Option<&str>) -> Result<WorkerRoute> {
        let route = |name, label: Option<&str>, reason| {
            Ok(WorkerRoute {
                profile: self.require_profile(name)?,
                label: label.map(str::to_owned),
                reason,
            })
        };
        if let Some(name) = flag {
            return route(name, None, RouteReason::DispatchOverride);
        }
        if let Some(name) = task.profile.as_deref() {
            return route(name, None, RouteReason::SavedOverride);
        }
        let label = self.selected_routing_label(task)?;
        let specialist = label.filter(|&label| label != GENERAL);
        for (index, rule) in self.routing.iter().enumerate() {
            let in_category = match rule.label.as_deref() {
                Some(required) => label == Some(required),
                None => specialist.is_none(),
            };
            if in_category && rule.matches(task, index)? {
                return route(&rule.profile, label, RouteReason::Rule { index });
            }
        }
        if let Some(label) = specialist {
            return Err(refuse(
                format!(
                    "no worker rule matches routing label {label:?} and this task's metadata; \
                     add a matching [[routing]] rule in .corral-next/corral.toml or set a worker profile override"
                ),
                self.dispatch_profile_choices(task),
            ));
        }
        if let Some(project) = task.project.as_deref()
            && let Some(name) = self
                .projects
                .get(project)
                .ok_or_else(|| {
                    refuse(
                        format!("unknown project {project:?}; update .corral-next/corral.toml"),
                        vec![],
                    )
                })?
                .profile
                .as_deref()
        {
            return route(name, label, RouteReason::ProjectDefault);
        }
        if let Some(name) = self.defaults.profile.as_deref() {
            return route(name, label, RouteReason::WorkspaceDefault);
        }
        Err(refuse(
            "no worker profile resolves for this task; set a worker profile override",
            self.dispatch_profile_choices(task),
        ))
    }

    /// Predict the route for a new worker, not the profile of a current or past run.
    pub fn worker_route_preview(&self, task: &Task) -> WorkerRoutePreview {
        match self.resolve_worker_route(task, None) {
            Ok(WorkerRoute {
                profile,
                label,
                reason,
            }) => WorkerRoutePreview::Resolved {
                profile,
                label,
                reason: match reason {
                    RouteReason::DispatchOverride => "explicit dispatch profile override".into(),
                    RouteReason::SavedOverride => "saved task profile override".into(),
                    RouteReason::Rule { index } => format!("matched routing[{index}]"),
                    RouteReason::ProjectDefault => "project default profile".into(),
                    RouteReason::WorkspaceDefault => "workspace default profile".into(),
                },
            },
            Err(error) => WorkerRoutePreview::Blocked {
                reason: as_refusal(&error)
                    .map_or_else(|| format!("{error:#}"), |refusal| refusal.reason.clone()),
            },
        }
    }

    /// The opt-in routing-label menu every filing client offers; `None` when disabled.
    pub fn routing_menu(&self) -> Option<Vec<RoutingMenuEntry>> {
        self.routing_labels.as_ref().map(|menu| {
            menu.iter()
                .map(|(label, entry)| RoutingMenuEntry {
                    label: label.clone(),
                    description: entry.description.clone(),
                    aliases: entry.aliases.clone(),
                })
                .collect()
        })
    }

    /// Predict a fresh worker's route for an unfiled or edited task, with the same
    /// decision dispatch uses. The draft has no ID, so refusals carry only a reason.
    pub fn draft_route_preview(&self, draft: &RouteDraft) -> WorkerRoutePreview {
        let task = Task {
            title: draft.title.clone(),
            project: draft.project.clone(),
            kind: draft.kind.clone(),
            size: draft.size.clone(),
            difficulty: draft.difficulty,
            tags: draft.tags.clone(),
            profile: draft.profile.clone(),
            ..Task::default()
        };
        self.worker_route_preview(&task)
    }

    /// The menu with an optional draft prediction, as CLI and daemon read it back.
    pub fn route_readback(&self, draft: Option<&RouteDraft>) -> RouteReadback {
        RouteReadback {
            labels: self.routing_menu(),
            route: draft.map(|draft| self.draft_route_preview(draft)),
        }
    }

    /// Profile-only compatibility API for callers that don't display the reason.
    pub fn resolve_worker_profile(&self, task: &Task, flag: Option<&str>) -> Result<String> {
        self.resolve_worker_route(task, flag)
            .map(|route| route.profile)
    }

    fn selected_routing_label(&self, task: &Task) -> Result<Option<&str>> {
        let Some(menu) = &self.routing_labels else {
            return Ok(None);
        };
        let selected = menu
            .iter()
            .filter(|(label, entry)| task.tags.iter().any(|tag| entry.matches(label, tag)))
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>();
        let reason = match selected.as_slice() {
            [label] => return Ok(Some(label)),
            [] => "missing routing label".into(),
            _ => format!("conflicting routing labels ({})", selected.join(", ")),
        };
        let choices = menu.keys().cloned().collect::<Vec<_>>().join(", ");
        let ordinary_tags = task
            .tags
            .iter()
            .filter(|tag| !menu.iter().any(|(label, entry)| entry.matches(label, tag)));
        Err(refuse(
            format!("{reason}; choose exactly one routing label from: {choices}"),
            menu.keys()
                .map(|label| {
                    Next::run(Op::Edit {
                        id: task.id.clone(),
                        edit: TaskEdit {
                            tags: Some(ordinary_tags.clone().chain([label]).cloned().collect()),
                            ..TaskEdit::default()
                        },
                    })
                })
                .collect(),
        ))
    }

    fn dispatch_profile_choices(&self, task: &Task) -> Vec<Next> {
        self.profiles
            .keys()
            .map(|name| {
                Next::run(Op::Dispatch {
                    id: task.id.clone(),
                    profile: Some(name.clone()),
                    base: None,
                    acp_mode: None,
                })
            })
            .collect()
    }
}

impl RoutingRule {
    fn matches(&self, task: &Task, index: usize) -> Result<bool> {
        if !matches_values(&self.kind, task.kind.as_deref())
            || !matches_values(&self.size, task.size.as_deref())
            || (!self.difficulty.is_empty()
                && !task
                    .difficulty
                    .is_some_and(|value| self.difficulty.contains(&value)))
            || self
                .project
                .as_deref()
                .is_some_and(|p| Some(p) != task.project.as_deref())
        {
            return Ok(false);
        }
        if let Some(pattern) = &self.title_regex {
            let regex = Regex::new(pattern)
                .with_context(|| format!("compiling routing[{index}].title_regex"))?;
            return Ok(regex.is_match(&task.title));
        }
        Ok(true)
    }
}

fn matches_values(values: &[String], value: Option<&str>) -> bool {
    values.is_empty() || value.is_some_and(|value| values.iter().any(|item| item == value))
}

pub(super) fn validate_labels(config: &Config, problems: &mut Vec<ConfigProblem>) {
    // Route readback carries profile names and menu entries whole: an exact identifier is
    // never shortened to fit, so sizes a bounded reply cannot carry are refused here.
    for name in config.profiles.keys() {
        if name.len() > PROFILE_NAME_BYTES {
            problems.push(problem(
                format!("profiles.{}", clipped(name)),
                format!(
                    "a profile name takes {} bytes; rename it to at most {PROFILE_NAME_BYTES}",
                    name.len()
                ),
            ));
        }
    }
    let menu = config.routing_labels.as_ref();
    if let Some(menu) = menu {
        if !menu.contains_key(GENERAL) {
            problems.push(problem(
                "routing_labels.general",
                "an enabled routing menu must define the explicit ordinary route",
            ));
        }
        let mut seen = BTreeMap::new();
        for (name, entry) in menu {
            let bytes = serde_json::to_vec(&RoutingMenuEntry {
                label: name.clone(),
                description: entry.description.clone(),
                aliases: entry.aliases.clone(),
            })
            .map_or(usize::MAX, |json| json.len());
            if bytes > ROUTING_ENTRY_BYTES {
                problems.push(problem(
                    format!("routing_labels.{}", clipped(name)),
                    format!(
                        "this label, its description and aliases take {bytes} bytes as read back; \
                         keep them within {ROUTING_ENTRY_BYTES} by shortening the description \
                         or dropping aliases"
                    ),
                ));
            }
            if entry.description.trim().is_empty() {
                problems.push(problem(
                    format!("routing_labels.{name}.description"),
                    "must not be empty",
                ));
            }
            for (tag, key) in std::iter::once((name, format!("routing_labels.{name}"))).chain(
                entry.aliases.iter().enumerate().map(|(index, alias)| {
                    (alias, format!("routing_labels.{name}.aliases[{index}]"))
                }),
            ) {
                if let Err(error) = validate_tag(tag) {
                    problems.push(problem(key, error));
                } else if let Some(other) = seen.insert(tag, name)
                    && other != name
                {
                    problems.push(problem(
                        key,
                        format!("routing tag {tag:?} is ambiguous: both {other:?} and {name:?}"),
                    ));
                }
            }
        }
    }
    for (index, rule) in config.routing.iter().enumerate() {
        if let Some(label) = &rule.label
            && !menu.is_some_and(|menu| menu.contains_key(label))
        {
            problems.push(problem(
                format!("routing[{index}].label"),
                format!("{label:?} is not a canonical label in [routing_labels]"),
            ));
        }
    }
}

/// A config key short enough to quote in a problem.
fn clipped(name: &str) -> String {
    match name.char_indices().nth(64) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
