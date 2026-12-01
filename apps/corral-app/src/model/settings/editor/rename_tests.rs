use super::super::super::used_by;
use super::super::SetFile;
use super::*;

fn editor(main: &str, files: &[(&str, &str)]) -> Editor {
    Editor {
        saved: Some(main.to_owned()),
        draft: main.to_owned(),
        files: files
            .iter()
            .map(|(name, text)| SetFile {
                name: (*name).to_owned(),
                saved: (*text).to_owned(),
                draft: (*text).to_owned(),
            })
            .collect(),
        ..Editor::default()
    }
}

fn plan(editor: &Editor, from: &str, to: &str) -> Rename {
    let view = document::parse(&editor.view()).unwrap();
    used_by::rename(&view, from, to).unwrap()
}

fn text(doc: &DocumentMut, keys: &[&str]) -> Option<String> {
    document::get(doc, &Path::of(keys))
        .and_then(Item::as_str)
        .map(str::to_owned)
}

/// A rename that wrote `startup.build_profile` would pin Build to the profile, where it had
/// followed `startup.profile`; one that missed a rule left it naming a profile that is gone.
#[test]
fn rename_rewrites_references_in_place_but_not_inherited_uses() {
    let main = "[startup]\nprofile = \"worker\"\n\n# the main worker\n[profiles.worker] # keep\nharness = \"pi\"\n\n[profiles.deep]\nextends = \"worker\"\n\n[[routing]]\nkind = [\"docs\"]\nprofile = \"worker\"\n";
    let mut editor = editor(main, &[]);
    let plan = plan(&editor, "worker", "builder");
    assert_eq!(plan.writes.len(), 3);
    editor.rename_profile(&plan).unwrap();
    let doc = document::parse(&editor.draft).unwrap();
    assert_eq!(
        text(&doc, &["startup", "profile"]).as_deref(),
        Some("builder")
    );
    assert_eq!(text(&doc, &["startup", "build_profile"]), None);
    assert_eq!(
        text(&doc, &["profiles", "deep", "extends"]).as_deref(),
        Some("builder")
    );
    assert_eq!(
        document::get(&doc, &Path::rule(0, "profile")).and_then(Item::as_str),
        Some("builder")
    );
    assert!(document::get(&doc, &Path::of(&["profiles", "worker", "harness"])).is_none());
    // Its comments and its place before `deep` survive.
    let at = |needle: &str| editor.draft.find(needle).unwrap();
    assert!(at("# the main worker\n[profiles.builder] # keep") < at("[profiles.deep]"));
    assert_eq!(
        editor.chosen.get(&Part::Profiles).map(String::as_str),
        Some("builder")
    );
}

/// Copying the merged table into one file moved keys out of the file that held them; renaming
/// in one file only left the other half under the old name.
#[test]
fn a_profile_split_across_two_files_is_renamed_in_each() {
    let main = "[profiles.worker]\nharness = \"pi\" # runtime\n";
    let agents = "[profiles.worker]\nmodel = \"openai-codex/gpt-6.2-sol\"\n\n[profiles.other]\nharness = \"pi\"\n\n[configs.coding.delegation]\nchildren = [\"worker\", \"other\"]\n";
    let mut editor = editor(main, &[("agents.toml", agents)]);
    let plan = plan(&editor, "worker", "builder");
    editor.rename_profile(&plan).unwrap();
    assert_eq!(
        editor.draft,
        "[profiles.builder]\nharness = \"pi\" # runtime\n"
    );
    let other = &editor.files[0].draft;
    let doc = document::parse(other).unwrap();
    assert_eq!(
        text(&doc, &["profiles", "builder", "model"]).as_deref(),
        Some("openai-codex/gpt-6.2-sol")
    );
    assert!(text(&doc, &["profiles", "builder", "harness"]).is_none());
    assert_eq!(
        document::lines(document::get(
            &doc,
            &Path::of(&["configs", "coding", "delegation", "children"])
        )),
        ["builder", "other"]
    );
    assert!(other.find("[profiles.builder]").unwrap() < other.find("[profiles.other]").unwrap());
    assert!(editor.files_dirty());
}
