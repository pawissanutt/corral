//! Run the Settings draft operations without a config fence, a store, or a write.
use anyhow::Result;
use corral_engine::{
    Task,
    config::{RouteOutcome, RouteStep, RouteStepKind, set},
};
use corral_protocol::config::{
    ConfigCheck, ConfigCheckProblem, ConfigCheckRequest, ConfigRouteOutcome, ConfigRoutePreview,
    ConfigRoutePreviewRequest, ConfigRouteStep, ConfigRouteStepKind,
};

use crate::state::Shared;

use super::{draft_files, file_changes, saved_files, validate_draft};

pub(crate) fn check(shared: &Shared, request: ConfigCheckRequest) -> Result<ConfigCheck> {
    let files = saved_files(&shared.root().join(crate::STATE_DIR))?;
    let changes = file_changes(request.toml, request.files);
    let problems = match validate_draft(shared.root(), &files, &changes) {
        Ok(_) => Vec::new(),
        Err(refusal) => match refusal.problems {
            Some(problems) => problems
                .into_iter()
                .map(|problem| ConfigCheckProblem {
                    file: problem.file,
                    key: problem.key,
                    message: problem.message,
                })
                .collect(),
            None => vec![ConfigCheckProblem {
                file: None,
                key: None,
                message: refusal.reason,
            }],
        },
    };
    Ok(ConfigCheck {
        ok: problems.is_empty(),
        problems,
    })
}

pub(crate) fn route_preview(
    shared: &Shared,
    request: ConfigRoutePreviewRequest,
) -> Result<ConfigRoutePreview> {
    let files = saved_files(&shared.root().join(crate::STATE_DIR))?;
    let config = if request
        .revision
        .as_deref()
        .is_some_and(|expected| expected != set::revision(&files))
    {
        Err("The saved configuration changed. Read it again before testing.".into())
    } else {
        let changes = file_changes(request.toml, request.files);
        draft_files(&files, &changes)
            .map_err(|refusal| refusal.reason)
            .and_then(|files| set::parse(&files).map_err(|problem| problem.to_string()))
    };
    let config = match config {
        Ok(config) => config,
        Err(reason) => {
            return Ok(ConfigRoutePreview {
                steps: Vec::new(),
                profile: None,
                label: None,
                refusal: Some(reason),
            });
        }
    };
    let sample = request.task;
    let task = Task {
        title: sample.title,
        kind: sample.kind,
        size: sample.size,
        difficulty: sample.difficulty,
        project: sample.project,
        tags: sample.tags,
        profile: sample.profile,
        ..Task::default()
    };
    let explanation = config.explain_worker_route(&task, sample.dispatch_profile.as_deref());
    let (profile, refusal) = match explanation.route {
        Ok(route) => (Some(route.profile), None),
        Err(reason) => (None, Some(reason)),
    };
    Ok(ConfigRoutePreview {
        steps: explanation.steps.into_iter().map(wire_step).collect(),
        profile,
        label: explanation.label,
        refusal,
    })
}

fn wire_step(row: RouteStep) -> ConfigRouteStep {
    let step = match row.step {
        RouteStepKind::Dispatch => ConfigRouteStepKind::Dispatch,
        RouteStepKind::Task => ConfigRouteStepKind::Task,
        RouteStepKind::Label => ConfigRouteStepKind::Label,
        RouteStepKind::Rule { index } => ConfigRouteStepKind::Rule { index },
        RouteStepKind::Project => ConfigRouteStepKind::Project,
        RouteStepKind::Default => ConfigRouteStepKind::Default,
    };
    let outcome = match row.outcome {
        RouteOutcome::Matched => ConfigRouteOutcome::Matched,
        RouteOutcome::NotMatched => ConfigRouteOutcome::NotMatched,
        RouteOutcome::Skipped => ConfigRouteOutcome::Skipped,
        RouteOutcome::NeverReached => ConfigRouteOutcome::NeverReached,
    };
    ConfigRouteStep {
        step,
        outcome,
        reason: row.reason.into(),
    }
}
