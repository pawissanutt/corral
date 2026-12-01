use super::*;

#[test]
fn rename_rewrites_named_settings_but_leaves_build_inherited() {
    let view: DocumentMut = r#"
[startup]
profile = 'worker'
[profiles.worker]
harness = 'pi'
[profiles.deep]
extends = 'worker'
[configs.coding.delegation]
children = ['worker', 'deep']
review_child = 'worker'
[[configs.coding.delegation.routes]]
profile = 'worker'
[automation.agents.digest]
profile = 'worker'
"#
    .parse()
    .unwrap();
    let found = used_by(&view, &Feed::default(), "worker");
    assert!(
        found
            .iter()
            .any(|usage| usage.kind == Kind::Startup(Job::BuildApp) && usage.inherited)
    );
    let rename = rename(&view, "worker", "new-worker").unwrap();
    assert_eq!(rename.from, Path::of(&["profiles", "worker"]));
    assert_eq!(rename.to, Path::of(&["profiles", "new-worker"]));
    let mut edited = view.clone();
    assert_eq!(rename.writes.len(), 6);
    for (key, value) in rename.writes {
        document::set(&mut edited, &key, value);
    }
    assert!(references(&edited, "worker").is_empty());
    assert_eq!(
        document::lines(document::get(
            &edited,
            &configs::path("coding", &["delegation", "children"])
        )),
        ["new-worker", "deep"]
    );
    assert!(document::get(&edited, &Path::of(&["startup", "build_profile"])).is_none());
    assert_eq!(
        who_runs::table(&edited, &Feed::default())[1]
            .profile
            .as_deref(),
        Some("new-worker")
    );
}

#[test]
fn the_default_delegation_hint_is_not_a_reference_to_a_profile_named_default() {
    let view = "[profiles.default]\nharness = 'pi'\n[[configs.coding.delegation.routes]]\nprofile = 'default'".parse().unwrap();
    assert!(
        rename(&view, "default", "new-default")
            .unwrap()
            .writes
            .is_empty()
    );
}

#[test]
fn renaming_a_delegation_hint_target_to_default_is_refused() {
    use super::super::editor::Editor;

    let draft = "[profiles.worker]\nharness = 'pi'\n[[configs.coding.delegation.routes]]\nprofile = 'worker'\n";
    let mut editor = Editor {
        draft: draft.into(),
        ..Editor::default()
    };
    let view = document::parse(&editor.view()).unwrap();
    if let Some(plan) = rename(&view, "worker", "default") {
        editor.rename_profile(&plan).unwrap();
    }
    assert_eq!(editor.draft, draft);
}
