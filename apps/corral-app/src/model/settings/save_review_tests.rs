use super::*;
use crate::model::settings::editor::SetFile;

fn editor(saved: &str, draft: &str, files: &[(&str, &str, &str)]) -> Editor {
    Editor {
        saved: Some(saved.into()),
        draft: draft.into(),
        files: files
            .iter()
            .map(|(name, saved, draft)| SetFile {
                name: (*name).into(),
                saved: (*saved).into(),
                draft: (*draft).into(),
            })
            .collect(),
        ..Editor::default()
    }
}

/// A new profile is one entry however many keys it holds, and a new routing rule another:
/// counting every key would tell the owner they made seven changes.
#[test]
fn an_added_profile_with_five_keys_counts_once() {
    let saved = "[limits]\nrunning = 4\n";
    let draft = "[limits]\nrunning = 4\n\n[profiles.fast]\nharness = \"pi\"\nmodel = \"luna\"\neffort = \"low\"\nconfig = \"main\"\ndescription = \"Quick\"\n\n[[routing]]\nprofile = \"fast\"\nkind = [\"bug\"]\n";
    let summary = summary(&editor(saved, draft, &[]));
    assert_eq!(
        (summary.changes, summary.files, summary.counted),
        (2, 1, true)
    );
}

#[test]
fn removing_the_first_rule_counts_once() {
    let rules =
        "[[routing]]\nprofile = 'a'\n\n[[routing]]\nprofile = 'b'\n\n[[routing]]\nprofile = 'c'\n";
    let draft = rules.replacen("[[routing]]\nprofile = 'a'\n\n", "", 1);
    assert_eq!(changes(rules, &draft), Some(1));

    let routes = |text: &str| {
        format!(
            "[configs.main.delegation]\nchildren = ['a', 'b', 'c']\n{}",
            text.replace("routing", "configs.main.delegation.routes")
        )
    };
    assert_eq!(changes(&routes(rules), &routes(&draft)), Some(1));
    assert_eq!(changes(&routes(rules), &routes("")), Some(3));
}

#[test]
fn removing_a_rule_and_editing_the_next_counts_twice() {
    let saved = "\
[[routing]]
profile = 'a'
kind = ['bug']

[[routing]]
profile = 'b'
kind = ['chore']

[[routing]]
profile = 'c'
";
    let draft = "\
[[routing]]
profile = 'b'
kind = ['feature']

[[routing]]
profile = 'c'
";
    assert_eq!(changes(saved, draft), Some(2));

    let saved = "\
[configs.main.delegation]
routes = [
    { profile = 'a', kind = 'explore', match = 'Find docs' },
    { profile = 'b', kind = 'slice', match = 'Update docs' },
    { profile = 'c', kind = 'slice', match = 'Update UI' },
]
";
    let draft = saved
        .replace(
            "    { profile = 'a', kind = 'explore', match = 'Find docs' },\n",
            "",
        )
        .replace("Update docs", "Update tests");
    assert_eq!(changes(saved, &draft), Some(2));
}

#[test]
fn changing_two_keys_in_one_rule_counts_twice() {
    let saved = "[[routing]]\nprofile = 'a'\nkind = ['bug']\nproject = 'docs'\n";
    let draft = "[[routing]]\nprofile = 'b'\nkind = ['feature']\nproject = 'docs'\n";
    assert_eq!(changes(saved, draft), Some(2));

    // Changing all three keys leaves no shared key/value; the rule was replaced.
    assert_eq!(changes(saved, &draft.replace("docs", "ui")), Some(2));
}

/// A key changed in a split file counts in that file, and corral.toml (unchanged) is no file
/// of the review.
#[test]
fn a_changed_key_in_a_split_file_counts_in_that_file() {
    let main = "[limits]\nrunning = 4\n";
    let agents_saved = "[configs.main]\nmcp = [\"docs\"]\n";
    let agents_draft = "[configs.main]\nmcp = []\n";
    let editor = editor(
        main,
        main,
        &[("config/agents.toml", agents_saved, agents_draft)],
    );
    let files = review(&editor);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "config/agents.toml");
    assert_eq!(files[0].changes, Some(1));
    let summary = summary(&editor);
    assert_eq!((summary.changes, summary.files), (1, 1));
}

/// Each hunk names the key its change is under, a rule by its index, so Open field shows it.
#[test]
fn a_hunk_names_the_key_it_changes() {
    let saved =
        "[limits]\nrunning = 4\n\n[[routing]]\nprofile = \"a\"\n\n[[routing]]\nprofile = \"b\"\n";
    let draft = saved.replace("profile = \"b\"", "profile = \"c\"");
    let hunks = hunks(saved, &draft);
    assert_eq!(hunks.len(), 1);
    assert_eq!(
        hunks[0].key.as_ref().map(ToString::to_string).as_deref(),
        Some("routing[1].profile")
    );
    assert_eq!((hunks[0].added, hunks[0].removed), (1, 1));
}
