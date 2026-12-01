use corral_protocol::config::{ConfigRouteOutcome, ConfigRouteStep, ConfigRouteStepKind};

use super::*;
use crate::model::daemon::Feed;
use crate::model::settings::editor::SetFile;

fn reply(answer: &ConfigRoutePreview) -> Operation {
    Operation {
        method: "config.route_preview".into(),
        loading: false,
        value: serde_json::to_value(answer).ok(),
        error: None,
        refusal: None,
    }
}

fn picks(profile: &str) -> ConfigRoutePreview {
    ConfigRoutePreview {
        steps: Vec::new(),
        profile: Some(profile.into()),
        label: None,
        refusal: None,
    }
}

/// The tester must test what Save would send: corral.toml's draft and only the set's files
/// whose drafts changed, never the saved text or an unchanged file.
#[test]
fn a_request_carries_the_draft_and_only_the_changed_files_of_a_split_set() {
    let mut editor = Editor {
        saved: Some("[defaults]\nprofile = \"a\"\n".into()),
        draft: "[defaults]\nprofile = \"b\"\n".into(),
        ..Editor::default()
    };
    editor.files = vec![
        SetFile {
            name: "agents.toml".into(),
            saved: "[profiles.a]\nharness = \"omp\"\n".into(),
            draft: "[profiles.b]\nharness = \"omp\"\n".into(),
        },
        SetFile {
            name: "projects.toml".into(),
            saved: "[projects.x]\npath = \".\"\n".into(),
            draft: "[projects.x]\npath = \".\"\n".into(),
        },
    ];
    let mut inputs = Inputs::default();
    inputs.set(Input::Title, "Fix a crash".into());
    inputs.set(Input::Kind, " bug ".into());
    inputs.set(Input::Difficulty, "hard".into());
    inputs.set(Input::Tags, "testing, ,docs".into());
    let request = request(&editor, &inputs);
    assert_eq!(request.toml, editor.draft);
    let names: Vec<_> = request
        .files
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["agents.toml"]);
    assert_eq!(request.files[0].toml, editor.files[0].draft);
    assert_eq!(request.task.kind.as_deref(), Some("bug"));
    assert_eq!(request.task.difficulty, Some(TaskDifficulty::Hard));
    assert_eq!(request.task.tags, ["testing", "docs"]);
    assert_eq!(request.task.project, None);
    assert_eq!(request.task.dispatch_profile, None);
}

/// A reply to a request the owner has since replaced must not show its route for the newer
/// inputs; only the reply to the request in flight lands.
#[test]
fn a_reply_to_an_older_request_is_dropped() {
    let editor = Editor::default();
    let mut tester = Tester::default();
    let mut inputs = Inputs::default();
    inputs.set(Input::Title, "first".into());
    let first = tester.want(request(&editor, &inputs), false);
    assert!(first.is_some());
    tester.sent(Id::from("one"), true);
    inputs.set(Input::Title, "second".into());
    assert!(tester.want(request(&editor, &inputs), false).is_some());
    tester.sent(Id::from("two"), true);

    tester.settle(&Id::from("one"), &reply(&picks("old")));
    assert_eq!(tester.answer(), None);
    assert_eq!(tester.status(), Status::Testing);

    tester.settle(&Id::from("two"), &reply(&picks("new")));
    assert_eq!(
        tester.answer().and_then(|a| a.profile.as_deref()),
        Some("new")
    );
    assert_eq!(tester.status(), Status::Idle);
    // The same request is not asked again unless Test asks for it.
    assert!(tester.want(request(&editor, &inputs), false).is_none());
    assert!(tester.want(request(&editor, &inputs), true).is_some());
}

/// An answer names rules by their index in the draft it was computed for: once the draft
/// changes (a rule moved), or a retest fails, its matched rule must not mark a row.
#[test]
fn an_answer_for_an_older_draft_marks_no_rule() {
    let rules = |first: &str, second: &str| {
        format!(
            "[[routing]]\nkind = [\"{first}\"]\nprofile = \"a\"\n\n[[routing]]\nkind = [\"{second}\"]\nprofile = \"b\"\n"
        )
    };
    let mut editor = Editor {
        saved: Some(rules("docs", "bug")),
        draft: rules("docs", "bug"),
        ..Editor::default()
    };
    let mut inputs = Inputs::default();
    inputs.set(Input::Kind, "bug".into());
    let mut tester = Tester::default();
    assert!(tester.want(request(&editor, &inputs), false).is_some());
    tester.sent(Id::from("one"), true);
    let answer = ConfigRoutePreview {
        steps: vec![ConfigRouteStep {
            step: ConfigRouteStepKind::Rule { index: 1 },
            outcome: ConfigRouteOutcome::Matched,
            reason: "kind matches".into(),
        }],
        ..picks("b")
    };
    tester.settle(&Id::from("one"), &reply(&answer));
    assert_eq!(matched_rule(&tester, &editor, &inputs), Some(1));

    // The winning rule moves up: index 1 is now the other rule.
    editor.draft = rules("bug", "docs");
    assert_eq!(matched_rule(&tester, &editor, &inputs), None);
    assert!(tester.stale(&request(&editor, &inputs)));

    // Back at the draft it answered, a retest that fails leaves it stale too.
    editor.draft = rules("docs", "bug");
    assert!(tester.want(request(&editor, &inputs), true).is_some());
    tester.sent(Id::from("two"), true);
    let failed = Operation {
        value: None,
        error: Some(crate::model::daemon::ClientError {
            code: "internal".into(),
            message: "boom".into(),
        }),
        ..reply(&answer)
    };
    tester.settle(&Id::from("two"), &failed);
    assert_eq!(matched_rule(&tester, &editor, &inputs), None);
}

#[test]
fn reloading_a_reordered_saved_fragment_invalidates_the_answer_and_retests() {
    let docs = "[[routing]]\nkind = ['docs']\nprofile = 'a'\n";
    let bug = "[[routing]]\nkind = ['bug']\nprofile = 'b'\n";
    let editor = |revision: &str, rules: String| Editor {
        saved: Some(String::new()),
        revision: Some(revision.into()),
        files: vec![SetFile {
            name: "config/routes.toml".into(),
            saved: rules.clone(),
            draft: rules,
        }],
        ..Editor::default()
    };
    let original = editor("r1", format!("{docs}{bug}"));
    let mut inputs = Inputs::default();
    inputs.set(Input::Kind, "bug".into());
    let mut tester = Tester::default();
    let asked = request(&original, &inputs);
    assert!(tester.want(asked.clone(), false).is_some());
    let key = Id::from("one");
    tester.sent(key.clone(), true);
    tester.settle(
        &key,
        &reply(&ConfigRoutePreview {
            steps: vec![ConfigRouteStep {
                step: ConfigRouteStepKind::Rule { index: 1 },
                outcome: ConfigRouteOutcome::Matched,
                reason: "kind matches".into(),
            }],
            ..picks("b")
        }),
    );
    assert_eq!(matched_rule(&tester, &original, &inputs), Some(1));

    let reloaded = editor("r2", format!("{bug}{docs}"));
    let current = request(&reloaded, &inputs);
    assert_eq!(current.toml, asked.toml);
    assert_eq!(current.task, asked.task);
    assert!(current.files.is_empty() && asked.files.is_empty());
    assert!(tester.stale(&current));
    assert_eq!(matched_rule(&tester, &reloaded, &inputs), None);
    assert_eq!(tester.want(current.clone(), false), Some(current));
}

/// The preview answers through the app's mirror of the engine's order: a catch-all rule
/// picks every task, so the rules below it are never reached and the defaults are skipped.
#[test]
fn the_preview_answers_a_catch_all_with_later_rules_never_reached() {
    let toml = "[defaults]\nprofile = \"omp-sol\"\n\n[profiles.fast]\nharness = \"omp\"\n\n[[routing]]\nkind = [\"docs\"]\nprofile = \"omp-sol\"\n\n[[routing]]\nprofile = \"fast\"\n\n[[routing]]\nkind = [\"bug\"]\nprofile = \"omp-sol\"\n";
    let mut inputs = Inputs::default();
    inputs.set(Input::Title, "Fix a crash".into());
    inputs.set(Input::Kind, "bug".into());
    let request = ConfigRoutePreviewRequest {
        revision: Some("sample-revision".into()),
        toml: toml.into(),
        files: Vec::new(),
        task: inputs.task(),
    };
    let mut feed = Feed::default();
    let key = Id::from("route");
    crate::model::preview::config_route_preview(&mut feed, &key, &request);
    let answer = feed
        .operations
        .get(&key)
        .and_then(|reply| reply.decode::<ConfigRoutePreview>())
        .expect("the preview answers");
    let outcome = |step| {
        answer
            .steps
            .iter()
            .find(|row| row.step == step)
            .map(|row| row.outcome)
    };
    assert_eq!(answer.profile.as_deref(), Some("fast"));
    assert_eq!(answer.refusal, None);
    assert_eq!(
        outcome(ConfigRouteStepKind::Rule { index: 0 }),
        Some(ConfigRouteOutcome::NotMatched)
    );
    assert_eq!(
        outcome(ConfigRouteStepKind::Rule { index: 1 }),
        Some(ConfigRouteOutcome::Matched)
    );
    assert_eq!(
        outcome(ConfigRouteStepKind::Rule { index: 2 }),
        Some(ConfigRouteOutcome::NeverReached)
    );
    assert_eq!(
        outcome(ConfigRouteStepKind::Default),
        Some(ConfigRouteOutcome::Skipped)
    );
    assert_eq!(
        verdict(&answer),
        Verdict::Picks {
            profile: "fast".into(),
            why: "rule 2".into(),
            rule: Some(1),
            label: None,
        }
    );
}

/// A matched rule naming a profile the set lacks is refused, never passed over to the defaults.
#[test]
fn the_preview_refuses_a_matched_rule_naming_a_missing_profile() {
    let toml = "[defaults]\nprofile = \"omp-sol\"\n\n[[routing]]\nprofile = \"gone\"\n";
    let request = ConfigRoutePreviewRequest {
        revision: None,
        toml: toml.into(),
        files: Vec::new(),
        task: Inputs::default().task(),
    };
    let mut feed = Feed::default();
    let key = Id::from("route");
    crate::model::preview::config_route_preview(&mut feed, &key, &request);
    let answer = feed
        .operations
        .get(&key)
        .and_then(|reply| reply.decode::<ConfigRoutePreview>())
        .expect("the preview answers");
    assert_eq!(answer.profile, None);
    assert!(matches!(verdict(&answer), Verdict::Refused { .. }));
}
