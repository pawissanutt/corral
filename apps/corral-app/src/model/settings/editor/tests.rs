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
        live: false,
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
        file: None,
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
fn a_save_preserves_comments_order_and_unknown_tables() {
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
    assert_eq!(
        *sent,
        FILE.replace("[\"just check\"]", "[\"just check\", \"just lint\"]")
    );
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

/// Build's No default was an empty text edit, which removes `startup.build_profile`, so Build
/// silently went back to inheriting `startup.profile`.
#[test]
fn no_default_writes_an_empty_string_where_empty_text_removes_the_key() {
    let key = Path::of(&["startup", "build_profile"]);
    let mut editor = Editor {
        draft: "[startup]\nprofile = 'main'\nbuild_profile = 'main'\n".into(),
        ..Editor::default()
    };
    editor
        .apply(&Edit::Startup(startup::Change::Empty(key.clone())))
        .unwrap();
    let doc = document::parse(&editor.draft).unwrap();
    assert_eq!(
        document::get(&doc, &key).and_then(|item| item.as_str()),
        Some("")
    );
    editor
        .apply(&Edit::Text(key.clone(), String::new()))
        .unwrap();
    let doc = document::parse(&editor.draft).unwrap();
    assert!(document::get(&doc, &key).is_none());
}

/// A Who runs what pick must edit its own row's key in the shared draft, and a Build review
/// pick must leave a set the engine accepts: the reviewer listed among its children, an
/// inherited delegation table copied whole rather than replaced by a one-key table.
#[test]
fn who_runs_what_picks_edit_each_rows_key_in_the_draft() {
    use super::super::who_runs::{self, Job, Pick};
    let file = "[startup]\nprofile = 'main'\n\n[profiles.main]\nharness = 'pi'\nconfig = 'coding'\n\n[configs.base.delegation]\nchildren = ['scout']\nmode = 'proactive'\n\n[configs.coding]\nextends = 'base'\n";
    let mut state = State::default();
    let mut feed = Feed::default();
    state.open_config();
    answered(&mut state, &mut feed, Some(file), None);
    let pick = |state: &mut State, job: Job, pick: Pick| {
        let doc = document::parse(&state.config.view()).unwrap();
        let row = who_runs::table(&doc, &feed)
            .into_iter()
            .find(|row| row.job == job)
            .unwrap();
        state.edit_config(row.edit(&pick).unwrap());
        document::parse(&state.config.view()).unwrap()
    };
    let text = |doc: &DocumentMut, keys: &[&str]| {
        document::get(doc, &Path::of(keys))
            .and_then(|item| item.as_str())
            .map(str::to_owned)
    };
    let main = || Pick::Profile("main".into());
    for (job, keys) in [
        (Job::AskChat, ["startup", "ask_profile"]),
        (Job::TaskWorkers, ["defaults", "profile"]),
        (Job::BuildApp, ["startup", "build_profile"]),
    ] {
        let doc = pick(&mut state, job, main());
        assert_eq!(text(&doc, &keys).as_deref(), Some("main"), "{job:?}");
    }
    let doc = pick(&mut state, Job::BuildApp, Pick::NoDefault);
    assert_eq!(
        text(&doc, &["startup", "build_profile"]).as_deref(),
        Some("")
    );
    let doc = pick(&mut state, Job::BuildApp, Pick::Default);
    assert_eq!(text(&doc, &["startup", "build_profile"]), None);
    assert_eq!(text(&doc, &["startup", "profile"]).as_deref(), Some("main"));

    let doc = pick(&mut state, Job::BuildReview, main());
    let delegation = ["configs", "coding", "delegation"];
    let at = |key: &str| Path::of(&[delegation[0], delegation[1], delegation[2], key]);
    assert_eq!(
        document::get(&doc, &at("review_child")).and_then(|item| item.as_str()),
        Some("main")
    );
    assert_eq!(
        document::lines(document::get(&doc, &at("children"))),
        ["scout", "main"]
    );
    assert_eq!(
        document::get(&doc, &at("mode")).and_then(|item| item.as_str()),
        Some("proactive")
    );
    assert_eq!(
        document::lines(document::get(
            &doc,
            &Path::of(&["configs", "base", "delegation", "children"])
        )),
        ["scout"]
    );
}

fn split_editor(main: &str, fragment: &str) -> Editor {
    Editor {
        draft: main.into(),
        files: vec![SetFile {
            name: "config/a.toml".into(),
            saved: fragment.into(),
            draft: fragment.into(),
        }],
        ..Editor::default()
    }
}

#[test]
fn a_skill_toggle_copies_the_inherited_skills_table_from_the_file_set() {
    let main = "[configs.base.skills]\nuser_dirs = ['~/skills']\ndisabled = ['existing']\n";
    let fragment = "[configs.child]\nextends = 'base'\n[configs.base.skills]\nenabled = false\n";
    let mut editor = split_editor(main, fragment);
    editor
        .apply(&Edit::Caps(caps::Change::Skill {
            set: "child".into(),
            name: "new".into(),
            enabled: false,
        }))
        .unwrap();
    assert_eq!(editor.draft, main);
    let fragment = document::parse(&editor.files[0].draft).unwrap();
    let item = |key| document::get(&fragment, &Path::of(&["configs", "child", "skills", key]));
    assert_eq!(document::lines(item("user_dirs")), ["~/skills"]);
    assert_eq!(document::lines(item("disabled")), ["existing", "new"]);
    assert_eq!(item("enabled").and_then(|item| item.as_bool()), Some(false));
}

#[test]
fn picking_a_reviewer_updates_children_in_the_file_that_lists_them() {
    let main = "[configs.main.delegation]\nchildren = ['worker']\n";
    let fragment = "[configs.main.delegation]\nreview_child = 'worker'\n";
    let mut editor = split_editor(main, fragment);
    editor
        .apply(&Edit::Startup(startup::Change::ReviewChild {
            set: "main".into(),
            profile: Some("reviewer".into()),
        }))
        .unwrap();
    let children = Path::of(&["configs", "main", "delegation", "children"]);
    let reviewer = Path::of(&["configs", "main", "delegation", "review_child"]);
    let main = document::parse(&editor.draft).unwrap();
    let fragment = document::parse(&editor.files[0].draft).unwrap();
    let merged = document::parse(&editor.view()).unwrap();
    assert!(document::get(&fragment, &children).is_none());
    assert!(document::get(&main, &reviewer).is_none());
    assert_eq!(
        document::lines(document::get(&main, &children)),
        ["worker", "reviewer"]
    );
    assert_eq!(
        document::lines(document::get(&merged, &children)),
        ["worker", "reviewer"]
    );
    assert_eq!(
        document::get(&fragment, &reviewer).and_then(|item| item.as_str()),
        Some("reviewer")
    );
}

#[test]
fn a_hosted_tool_route_keeps_the_inherited_route_from_another_file() {
    let main = "[configs.base.hosted_tools]\nimage_gen = 'provider/image'\n";
    let fragment = "[configs.child]\nextends = 'base'\n";
    let mut editor = split_editor(main, fragment);
    editor
        .apply(&Edit::Caps(caps::Change::Hosted {
            set: "child".into(),
            tool: "web_search",
            selector: Some("provider/search".into()),
        }))
        .unwrap();
    assert_eq!(editor.draft, main);
    let fragment = document::parse(&editor.files[0].draft).unwrap();
    let route = |tool| {
        document::get(
            &fragment,
            &Path::of(&["configs", "child", "hosted_tools", tool]),
        )
        .and_then(|item| item.as_str())
    };
    assert_eq!(route("web_search"), Some("provider/search"));
    assert_eq!(route("image_gen"), Some("provider/image"));
}

#[test]
fn clearing_the_last_dotted_hosted_tool_keeps_an_empty_override() {
    use super::super::resolved::config_item;

    let main = "[configs.base.hosted_tools]\nimage_gen = 'openai/gpt-image-1'\n[configs.child]\nextends = 'base'\n";
    let dotted = "hosted_tools.image_gen = 'off'\n";
    let fragment = format!("[configs.child]\n{dotted}");
    let child = Path::of(&["configs", "child", "hosted_tools"]);
    for (mut editor, holder) in [
        (split_editor(main, &fragment), Some(0)),
        (
            Editor {
                draft: format!("{main}{dotted}"),
                ..Editor::default()
            },
            None,
        ),
        (
            Editor {
                draft: concat!(
                    "[configs]\nchild = { extends = 'base', hosted_tools.image_gen = 'off' }\n",
                    "[configs.base.hosted_tools]\nimage_gen = 'openai/gpt-image-1'\n",
                )
                .into(),
                ..Editor::default()
            },
            None,
        ),
    ] {
        editor
            .apply(&Edit::Caps(caps::Change::Hosted {
                set: "child".into(),
                tool: "image_gen",
                selector: None,
            }))
            .unwrap();
        if holder.is_some() {
            assert_eq!(editor.draft, main);
        }
        let edited = document::parse(editor.text(holder)).unwrap();
        assert!(
            document::get(&edited, &child)
                .and_then(|item| item.as_table_like())
                .is_some_and(|table| table.is_empty()),
            "the empty override must survive serialization in its original file"
        );
        let merged = document::parse(&editor.view()).unwrap();
        let (origin, tools) = config_item(&merged, "child", "hosted_tools").unwrap();
        assert_eq!(origin, "child");
        assert!(tools.as_table_like().unwrap().get("image_gen").is_none());
    }
}
