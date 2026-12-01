//! One worker-routing decision, with optional observations of the steps it visits.
use anyhow::Result;

use super::{
    Config,
    routing::{GENERAL, RouteReason, WorkerRoute},
};
use crate::{Task, as_refusal, refuse};

#[derive(Debug)]
pub struct RouteExplanation {
    pub steps: Vec<RouteStep>,
    /// The engine's decision or its refusal reason, without suggested task mutations.
    pub route: Result<WorkerRoute, String>,
    /// The canonical label, if label selection succeeded before routing stopped.
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteStep {
    pub step: RouteStepKind,
    pub outcome: RouteOutcome,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteStepKind {
    Dispatch,
    Task,
    Label,
    Rule { index: usize },
    Project,
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteOutcome {
    Matched,
    NotMatched,
    Skipped,
    NeverReached,
}

impl Config {
    /// Resolve a fresh worker's profile, not a previous run or its dispatch prerequisites.
    pub fn resolve_worker_route(&self, task: &Task, flag: Option<&str>) -> Result<WorkerRoute> {
        self.worker_route(task, flag, &mut RouteTrace::default())
    }

    /// Explain the same routing decision as dispatch, without filing or dispatching a task.
    pub fn explain_worker_route(&self, task: &Task, flag: Option<&str>) -> RouteExplanation {
        let mut trace = RouteTrace {
            steps: Some(Vec::new()),
            ..RouteTrace::default()
        };
        let route = self.worker_route(task, flag, &mut trace).map_err(|error| {
            as_refusal(&error)
                .map_or_else(|| format!("{error:#}"), |refusal| refusal.reason.clone())
        });
        trace.finish(self.routing.len(), route)
    }

    fn worker_route(
        &self,
        task: &Task,
        flag: Option<&str>,
        trace: &mut RouteTrace,
    ) -> Result<WorkerRoute> {
        use RouteOutcome::{Matched, NotMatched, Skipped};
        use RouteStepKind::{Default, Dispatch, Label, Project, Rule, Task as SavedTask};

        let route = |name, label: Option<&str>, reason| {
            Ok(WorkerRoute {
                profile: self.require_profile(name)?,
                label: label.map(str::to_owned),
                reason,
            })
        };
        if let Some(name) = flag {
            trace.record(Dispatch, Matched, "A profile was chosen at dispatch");
            return route(name, None, RouteReason::DispatchOverride);
        }
        trace.record(Dispatch, Skipped, "No profile chosen at dispatch");
        if let Some(name) = task.profile.as_deref() {
            trace.record(SavedTask, Matched, "The task has a saved profile");
            return route(name, None, RouteReason::SavedOverride);
        }
        trace.record(SavedTask, Skipped, "No profile saved on the task");

        let with_actions = trace.steps.is_none();
        let label = match self.selected_routing_label(task, with_actions) {
            Ok(Some(label)) => {
                trace.record(Label, Matched, "Task tags select a routing label");
                if !with_actions {
                    trace.label = Some(label.to_owned());
                }
                Some(label)
            }
            Ok(None) => {
                trace.record(Label, Skipped, "Routing labels are not configured");
                None
            }
            Err(error) => {
                trace.record(
                    Label,
                    NotMatched,
                    "Task tags must select exactly one routing label",
                );
                return Err(error);
            }
        };
        for (index, rule) in self.routing.iter().enumerate() {
            let step = Rule { index };
            match rule.mismatch(task, index, label) {
                Ok(None) => {
                    trace.record(step, Matched, "The first rule that matches this task");
                    return route(&rule.profile, label, RouteReason::Rule { index });
                }
                Ok(Some(reason)) => trace.record(step, NotMatched, reason),
                Err(error) => {
                    trace.record(step, NotMatched, "The rule's title pattern is invalid");
                    return Err(error);
                }
            }
        }
        let choices = || {
            if with_actions {
                self.dispatch_profile_choices(task)
            } else {
                Vec::new()
            }
        };
        if let Some(label) = label.filter(|&label| label != GENERAL) {
            return Err(refuse(
                format!(
                    "no worker rule matches routing label {label:?} and this task's metadata; \
                     add a matching [[routing]] rule in .corral-next/corral.toml or set a worker profile override"
                ),
                choices(),
            ));
        }
        if let Some(project) = task.project.as_deref() {
            let Some(config) = self.projects.get(project) else {
                trace.record(Project, NotMatched, "The task's project is not configured");
                return Err(refuse(
                    format!("unknown project {project:?}; update .corral-next/corral.toml"),
                    vec![],
                ));
            };
            if let Some(name) = config.profile.as_deref() {
                trace.record(Project, Matched, "The task's project sets a worker profile");
                return route(name, label, RouteReason::ProjectDefault);
            }
            trace.record(
                Project,
                NotMatched,
                "The task's project sets no worker profile",
            );
        } else {
            trace.record(Project, NotMatched, "The task has no project");
        }
        if let Some(name) = self.defaults.profile.as_deref() {
            trace.record(
                Default,
                Matched,
                "The workspace sets a default worker profile",
            );
            return route(name, label, RouteReason::WorkspaceDefault);
        }
        trace.record(
            Default,
            NotMatched,
            "No workspace default worker profile is set",
        );
        Err(refuse(
            "no worker profile resolves for this task; set a worker profile override",
            choices(),
        ))
    }
}

/// No trace strings are retained for ordinary resolution; only dispatch needs recovery actions.
#[derive(Default)]
struct RouteTrace {
    steps: Option<Vec<RouteStep>>,
    label: Option<String>,
}

impl RouteTrace {
    fn record(&mut self, step: RouteStepKind, outcome: RouteOutcome, reason: &'static str) {
        if let Some(steps) = &mut self.steps {
            steps.push(RouteStep {
                step,
                outcome,
                reason,
            });
        }
    }

    fn finish(self, rule_count: usize, route: Result<WorkerRoute, String>) -> RouteExplanation {
        use RouteStepKind::{Default, Dispatch, Label, Project, Rule, Task};
        let mut steps = self.steps.unwrap_or_default();
        let first_rule_won = matches!(
            steps.last(),
            Some(RouteStep {
                step: Rule { .. },
                outcome: RouteOutcome::Matched,
                ..
            })
        );
        let order = [Dispatch, Task, Label]
            .into_iter()
            .chain((0..rule_count).map(|index| Rule { index }))
            .chain([Project, Default]);
        steps.extend(order.skip(steps.len()).map(|step| {
            let (outcome, reason) = if first_rule_won && matches!(step, Rule { .. }) {
                (RouteOutcome::NeverReached, "An earlier rule matched first")
            } else if route.is_ok() {
                (RouteOutcome::Skipped, "An earlier step picked the profile")
            } else {
                (RouteOutcome::Skipped, "Routing stopped before this step")
            };
            RouteStep {
                step,
                outcome,
                reason,
            }
        }));
        RouteExplanation {
            steps,
            route,
            label: self.label,
        }
    }
}

#[cfg(test)]
#[path = "route_explain_tests.rs"]
mod tests;
