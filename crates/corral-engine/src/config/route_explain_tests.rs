use super::*;
use RouteOutcome::{Matched, NeverReached, NotMatched, Skipped};
use RouteStepKind::{Default, Dispatch, Label, Project, Rule, Task as SavedTask};

fn agreed(config: &Config, task: &Task, flag: Option<&str>) -> RouteExplanation {
    let explained = config.explain_worker_route(task, flag);
    match config.resolve_worker_route(task, flag) {
        Ok(expected) => {
            assert_eq!(explained.label, expected.label);
            assert_eq!(explained.route.as_ref(), Ok(&expected));
        }
        Err(error) => {
            let reason = as_refusal(&error)
                .map_or_else(|| format!("{error:#}"), |refusal| refusal.reason.clone());
            assert_eq!(explained.route.as_ref(), Err(&reason));
        }
    }
    explained
}

fn kinds(explained: &RouteExplanation) -> Vec<(RouteStepKind, RouteOutcome)> {
    explained
        .steps
        .iter()
        .map(|row| (row.step, row.outcome))
        .collect()
}

#[test]
fn route_trace_stops_after_first_matching_rule_even_if_its_profile_is_unknown() {
    let mut config = Config::parse(
        r#"
[[routing]]
kind = ['feature']
profile = 'omp-sol'
[[routing]]
profile = 'generic'
[[routing]]
kind = ['bug']
profile = 'omp-sol'
"#,
    )
    .unwrap();
    let task = Task {
        kind: Some("bug".into()),
        ..Task::default()
    };
    let expected = [
        (Dispatch, Skipped),
        (SavedTask, Skipped),
        (Label, Skipped),
        (Rule { index: 0 }, NotMatched),
        (Rule { index: 1 }, Matched),
        (Rule { index: 2 }, NeverReached),
        (Project, Skipped),
        (Default, Skipped),
    ];
    let explained = agreed(&config, &task, None);
    assert_eq!(kinds(&explained), expected);
    assert_eq!(
        explained.route.unwrap().reason,
        RouteReason::Rule { index: 1 }
    );

    config.routing[1].profile = "does-not-exist".into();
    let explained = agreed(&config, &task, None);
    assert_eq!(kinds(&explained), expected);
    assert!(explained.route.unwrap_err().contains("does-not-exist"));
}

#[test]
fn route_trace_reports_label_selection_and_refusals_before_fallback() {
    let config = Config::parse(
        r#"
[routing_labels.general]
description = 'General work'
[routing_labels.ui]
description = 'UI work'
aliases = ['frontend']
[[routing]]
profile = 'omp-sol'
[[routing]]
label = 'ui'
size = ['s']
profile = 'generic'
"#,
    )
    .unwrap();
    let mut task = Task {
        tags: vec!["frontend".into()],
        size: Some("s".into()),
        ..Task::default()
    };
    let explained = agreed(&config, &task, None);
    assert_eq!(explained.label.as_deref(), Some("ui"));
    assert_eq!(
        kinds(&explained)[2..5],
        [
            (Label, Matched),
            (Rule { index: 0 }, NotMatched),
            (Rule { index: 1 }, Matched)
        ]
    );

    task.size = None;
    let explained = agreed(&config, &task, None);
    assert_eq!(explained.label.as_deref(), Some("ui"));
    assert!(explained.route.is_err());
    assert_eq!(
        kinds(&explained)[4..],
        [
            (Rule { index: 1 }, NotMatched),
            (Project, Skipped),
            (Default, Skipped)
        ]
    );

    for tags in [vec![], vec!["general".into(), "ui".into()]] {
        task.tags = tags;
        let explained = agreed(&config, &task, None);
        assert!(explained.label.is_none() && explained.route.is_err());
        assert_eq!(
            kinds(&explained)[2..4],
            [(Label, NotMatched), (Rule { index: 0 }, Skipped)]
        );
    }
}

#[test]
fn route_trace_preserves_dispatch_task_project_and_default_precedence() {
    let config = Config::parse("[projects.app]\npath = '.'\nprofile = 'generic'\n").unwrap();
    let mut task = Task {
        project: Some("app".into()),
        profile: Some("generic".into()),
        ..Task::default()
    };
    for (flag, step, reason) in [
        (Some("omp-sol"), Dispatch, RouteReason::DispatchOverride),
        (None, SavedTask, RouteReason::SavedOverride),
        (None, Project, RouteReason::ProjectDefault),
        (None, Default, RouteReason::WorkspaceDefault),
    ] {
        if step == Project {
            task.profile = None;
        }
        if step == Default {
            task.project = None;
        }
        let explained = agreed(&config, &task, flag);
        assert_eq!(explained.route.as_ref().unwrap().reason, reason);
        assert_eq!(
            explained
                .steps
                .iter()
                .filter(|row| row.outcome == Matched)
                .map(|row| row.step)
                .collect::<Vec<_>>(),
            [step]
        );
    }
}
