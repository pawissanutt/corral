use corral_protocol::rows::SettingsSnapshot;

use super::*;
use crate::model::daemon::Operation;

const FILE: &str = "# owner notes\n[limits]\nrunning = 4\n\n[projects.app] # main repo\npath = \"app\"\ngate = [\"just check\"]\n\n[unknown_table]\nkept = 1\n";

#[test]
fn duplicate_profile_preserves_unshown_fields_and_leaves_source_in_place() {
    let original = "[profiles.source]\nharness = 'pi' # keep me\nfallback = ['provider/model']\n\n[profiles.other]\nharness = 'omp'\n";
    let mut editor = Editor {
        draft: original.to_owned(),
        ..Editor::default()
    };
    editor
        .apply(&Edit::DuplicateProfile {
            from: "source".into(),
            name: "copy".into(),
        })
        .unwrap();
    assert!(editor.draft.starts_with(original));
    let doc = document::parse(&editor.draft).unwrap();
    assert_eq!(
        document::lines(document::get(
            &doc,
            &Path::entry("profiles", "copy", "fallback")
        )),
        ["provider/model"]
    );
    assert_eq!(
        editor.chosen.get(&Part::Profiles).map(String::as_str),
        Some("copy")
    );
    assert!(editor.profile_focus);
    let duplicated = editor.draft.clone();
    editor
        .apply(&Edit::DuplicateProfile {
            from: "source".into(),
            name: "other".into(),
        })
        .unwrap();
    assert_eq!(editor.draft, duplicated);
}

#[test]
fn moving_and_removing_rules_reindex_open_editor_raw_values_and_refusals() {
    let mut editor = Editor {
        open_rule: Some(0),
        ..Editor::default()
    };
    let raw = |at| Path::rule(at, "kind");
    editor.raw.insert(raw(0), "ui,".into());
    editor.raw.insert(raw(1), "docs".into());
    editor.reasons.push(Reason {
        at: Some(Path::rule(1, "profile")),
        line: String::new(),
        position: None,
    });
    editor.rule_layout(&RuleEdit::Move(0, false), 2, 2);
    assert_eq!(editor.open_rule, Some(1));
    assert_eq!(editor.raw.get(&raw(1)).map(String::as_str), Some("ui,"));
    assert_eq!(editor.reasons[0].at, Some(Path::rule(0, "profile")));
    editor.rule_layout(&RuleEdit::Remove(0), 2, 1);
    assert_eq!(editor.open_rule, Some(0));
    assert_eq!(editor.raw.get(&raw(0)).map(String::as_str), Some("ui,"));
    assert!(editor.reasons.is_empty());
}

fn problem(key: Option<&str>, message: &str, at: Option<(usize, usize)>) -> ConfigProblem {
    ConfigProblem {
        key: key.map(str::to_owned),
        message: message.into(),
        line: at.map(|(line, _)| line),
        column: at.map(|(_, column)| column),
    }
}

/// corrald answers the request in flight: the file at a revision, or a refusal.
fn answered(state: &mut State, feed: &mut Feed, value: Option<&str>, refusal: Option<Refusal>) {
    let key = state
        .config
        .waiting
        .as_ref()
        .map(|w| w.key.clone())
        .unwrap();
    feed.operations.insert(
        key,
        Operation {
            method: "config".into(),
            loading: false,
            value: value.map(
                |toml| serde_json::json!({ "toml": toml, "revision": toml.len().to_string() }),
            ),
            error: refusal
                .as_ref()
                .map(|refusal| crate::model::daemon::ClientError {
                    code: "refused".into(),
                    message: refusal.reason.clone(),
                }),
            refusal,
        },
    );
    state.settle_config(feed);
}

fn loaded() -> (State, Feed) {
    let mut state = State::default();
    let mut feed = Feed::default();
    state.open_config();
    answered(&mut state, &mut feed, Some(FILE), None);
    (state, feed)
}

#[test]
fn a_save_sends_the_edited_document_with_its_comments_and_unknown_tables() {
    let (mut state, _) = loaded();
    let gate = Path::entry("projects", "app", "gate");
    state.edit_config(Edit::List(gate.clone(), ListEdit::Add));
    state.edit_config(Edit::List(gate, ListEdit::Set(1, "just lint".into())));
    let effects = state.save_config();
    let [
        Effect::Config {
            put: Some(sent), ..
        },
    ] = effects.as_slice()
    else {
        panic!("one config.put: {effects:?}");
    };
    assert!(
        sent.contains("gate = [\"just check\", \"just lint\"]"),
        "{sent}"
    );
    assert!(sent.contains("# owner notes") && sent.contains("[projects.app] # main repo"));
    assert!(sent.contains("[unknown_table]\nkept = 1"), "{sent}");
}

/// The keys came out of the refusal's words, so a problem whose message did not start with
/// its key fell to the top, and a syntax error lost the place it names.
#[test]
fn a_keyed_problem_lands_on_its_field_and_a_syntax_error_at_the_top_with_its_position() {
    let (mut state, mut feed) = loaded();
    let profile = Path::entry("projects", "app", "profile");
    state.edit_config(Edit::Text(profile.clone(), "nope".into()));
    let draft = state.config.draft.clone();
    state.save_config();
    let problems = vec![
        problem(
            Some("projects.app.profile"),
            "unknown profile \"nope\"",
            None,
        ),
        problem(Some("profiles"), "names must not be empty", None),
        problem(None, "expected `]`", Some((3, 7))),
    ];
    let refusal = Refusal {
        reason: "configuration problems".into(),
        next: Vec::new(),
        problems: Some(problems),
    };
    answered(&mut state, &mut feed, None, Some(refusal));
    assert_eq!(state.config.draft, draft);
    assert!(state.config.dirty());
    assert_eq!(state.config.reasons_at(&profile).count(), 1);
    let top: Vec<_> = state
        .config
        .reasons
        .iter()
        .filter(|reason| reason.at.is_none())
        .map(|reason| reason.position)
        .collect();
    assert_eq!(top, [Some((3, 7)), None], "the syntax error leads the top");
}

/// An edit made on disk went unseen, and a save silently wrote the old draft over it.
#[test]
fn a_changed_revision_offers_read_again_and_keeps_the_draft_until_chosen() {
    let (mut state, mut feed) = loaded();
    let read = state.config.revision.clone();
    feed.settings = Some(SettingsSnapshot {
        revision: read,
        ..SettingsSnapshot::default()
    });
    assert!(!state.config.changed_elsewhere(&feed));
    let running = Path::of(&["limits", "running"]);
    state.edit_config(Edit::Typed(running, Typed::Number, "6".into()));
    let draft = state.config.draft.clone();
    if let Some(settings) = &mut feed.settings {
        settings.revision = Some("elsewhere".into());
    }
    assert!(state.config.changed_elsewhere(&feed));
    state.settle_config(&feed);
    assert_eq!(
        state.config.draft, draft,
        "the draft stays until the owner chooses"
    );
    assert!(
        changed_elsewhere_notice(state.config.dirty()).contains("dropped"),
        "unsaved edits are named as dropped"
    );
    let effects = state.reread_config();
    assert!(matches!(
        effects.as_slice(),
        [Effect::Config { put: None, .. }]
    ));
    let elsewhere = "[limits]\nrunning = 2\n";
    answered(&mut state, &mut feed, Some(elsewhere), None);
    assert_eq!(state.config.draft, elsewhere);
    assert!(!state.config.dirty());
    assert!(
        !changed_elsewhere_notice(state.config.dirty()).contains("dropped"),
        "no edits, nothing to drop"
    );
}

/// Removing a line or a name and value pair took the keyboard focus with its Remove button,
/// so the next Tab started at the top of the app.
#[test]
fn removing_a_line_or_a_pair_hands_the_focus_to_what_takes_its_place() {
    let (mut state, _) = loaded();
    let gate = Path::entry("projects", "app", "gate");
    state.edit_config(Edit::List(gate.clone(), ListEdit::Add));
    state.edit_config(Edit::List(gate.clone(), ListEdit::Remove(0)));
    let mut first = gate;
    first.0.push(Seg::Index(0));
    assert_eq!(state.config.added, Some(first));

    let env = Path::entry("projects", "app", "env");
    for name in ["A", "B"] {
        state.edit_config(Edit::Pair(env.clone(), name.into(), Some("1".into())));
    }
    state.edit_config(Edit::Pair(env.clone(), "A".into(), None));
    let mut next = env.clone();
    next.0.push(Seg::Key("B".into()));
    assert_eq!(state.config.added, Some(next));
    state.edit_config(Edit::Pair(env.clone(), "B".into(), None));
    assert_eq!(state.config.added, Some(env), "the new name's field");
}
