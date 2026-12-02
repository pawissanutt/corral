//! Headless tests of Insight › Documents, over the explicit sample preview.

use std::time::Duration;

use nsh_core::{
    Points, Size,
    platform::{Idiom, Os},
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage};

/// Insight › Documents on a desktop over the sample, scoped to its `corral` project.
fn library() -> Headless {
    let mut config = EngineConfig::new(Root::of::<nsh_app_corral::App>());
    config.viewport = Size::new(Points(1440.0), Points(900.0));
    config.environment.os = Os::Linux;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([(
        "corral.destination".to_owned(),
        "documents".to_owned(),
    )]));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:palette-open").unwrap();
    app.press("id:palette-open").unwrap();
    app.wait_for("id:palette-input").unwrap();
    app.type_text("id:palette-input", "Data: fixture").unwrap();
    app.press("text:Data: fixture").unwrap();
    app.wait_for_gone("id:palette-input", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:system-pick-corral").unwrap();
    app.press("id:system-pick-corral").unwrap();
    app.wait_for("id:documents-row-F-1").unwrap();
    app
}

/// A document's content and its Open in Artifacts went through the unscoped artifact read:
/// both now wait for corrald's project check, and still reach their artifact once it allows.
#[test]
fn a_documents_source_shows_and_opens_after_its_project_check() {
    let mut app = library();
    app.press("id:documents-row-F-1").unwrap();
    app.wait_for("id:documents-row-D-1").unwrap();
    app.press("id:documents-row-D-1").unwrap();
    app.wait_for("id:btn-documents-source").unwrap();
    // The current revision's content, read through DocumentSource.
    app.wait_for("text:One Actions menu lists every engine operation for a task, always enabled.")
        .unwrap();
    app.press("id:btn-documents-source").unwrap();
    app.wait_for("text:Back to results").unwrap();
    app.wait_for("text:actions-menu-report.md").unwrap();
}

/// With Publish open, pressing New folder kept the Publish form on screen while Send created a
/// folder: the form shown and the operation sent must be the same one.
#[test]
fn another_action_pressed_over_an_open_form_shows_and_sends_its_own_form() {
    let mut app = library();
    app.press("id:btn-documents-publish").unwrap();
    app.wait_for("id:field-documents-artifact").unwrap();
    app.press("id:btn-documents-new-folder").unwrap();
    app.wait_for_gone("id:field-documents-artifact", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:field-documents-name").unwrap();
    app.type_text("id:field-documents-name", "Rollout notes")
        .unwrap();
    app.press("id:btn-documents-send").unwrap();
    // The sample holds F-1 and F-2: a folder was made, and the page opens it.
    app.wait_for("text:F-3").unwrap();
    app.wait_for_gone("id:documents-form", Duration::from_secs(5))
        .unwrap();
}

/// Activity › Artifacts over the sample at `width` points, under All projects, filtered to
/// `words`, with the found artifact's Add to Documents in view.
fn artifact(width: f32, words: &str) -> Headless {
    let mut config = EngineConfig::new(Root::of::<nsh_app_corral::App>());
    config.viewport = Size::new(Points(width), Points(900.0));
    config.environment.os = Os::Linux;
    config.environment.idiom = Idiom::Desktop;
    config.storage = Some(MemoryStorage::new([(
        "corral.destination".to_owned(),
        "artifacts".to_owned(),
    )]));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:palette-open").unwrap();
    app.press("id:palette-open").unwrap();
    app.wait_for("id:palette-input").unwrap();
    app.type_text("id:palette-input", "Data: fixture").unwrap();
    app.press("text:Data: fixture").unwrap();
    app.wait_for_gone("id:palette-input", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:field-artifacts").unwrap();
    app.type_text("id:field-artifacts", words).unwrap();
    app.wait_for("id:btn-add-to-documents").unwrap();
    assert_eq!(app.screen().count("text:project in scope").unwrap(), 0);
    app
}

/// A task's report added from its preview, with no reference typed: Cancel first returns to it
/// under All projects again; then the chosen folder holds the new document, whose source is that
/// exact artifact.
#[test]
fn a_task_artifact_is_added_to_a_chosen_folder_from_its_preview() {
    let mut app = artifact(1440.0, "usage-coverage-report");
    app.press("id:btn-add-to-documents").unwrap();
    app.wait_for("text:project in scope").unwrap();
    app.press("id:btn-documents-cancel").unwrap();
    app.wait_for("id:artifact-preview >> text:usage-coverage-report.md")
        .unwrap();
    app.wait_for_gone("text:project in scope", Duration::from_secs(5))
        .unwrap();
    app.press("id:btn-add-to-documents").unwrap();
    app.wait_for("id:documents-form >> text:/^Add T-10:3 to Documents$/i")
        .unwrap();
    assert_eq!(
        app.screen().count("id:field-documents-artifact").unwrap(),
        0
    );
    app.press("id:seg-documents-place-F-1").unwrap();
    app.press("id:btn-documents-send").unwrap();
    app.wait_for_gone("id:documents-form", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:documents-source >> text:T-10:3").unwrap();
    app.wait_for("id:documents-crumb-1 >> text:Task routing")
        .unwrap();
}

/// At a narrow width a project's own reference opens the same form; one already published is
/// refused by corrald with the form kept, and Cancel returns to the artifact unchanged.
#[test]
fn a_project_reference_already_published_is_refused_and_cancel_returns() {
    let mut app = artifact(720.0, "architecture-notes");
    app.press("id:btn-add-to-documents").unwrap();
    app.wait_for("id:documents-form >> text:/^Add corral:1 to Documents$/i")
        .unwrap();
    app.press("id:btn-documents-send").unwrap();
    app.wait_for("id:refused >> text:/already published as D-2/")
        .unwrap();
    app.press("id:refused-done").unwrap();
    app.wait_for("id:documents-form").unwrap();
    app.press("id:btn-documents-cancel").unwrap();
    app.wait_for("id:field-artifacts").unwrap();
    app.wait_for("id:artifact-preview >> text:architecture-notes.md")
        .unwrap();
}

/// A project's own artifact published from its preview opens from the document's source link
/// even once the finder's filter excludes it: the link does not depend on the loaded results.
#[test]
fn a_published_project_artifacts_source_opens_outside_the_finders_filter() {
    let mut app = artifact(1440.0, "submit");
    app.press("id:btn-add-to-documents").unwrap();
    app.wait_for("id:documents-form >> text:/^Add corral:2 to Documents$/i")
        .unwrap();
    app.press("id:btn-documents-send").unwrap();
    app.wait_for("id:documents-source >> text:corral:2")
        .unwrap();
    app.press("id:nav-activity").unwrap();
    app.wait_for("id:nav-artifacts").unwrap();
    app.press("id:nav-artifacts").unwrap();
    app.wait_for("id:field-artifacts").unwrap();
    app.type_text("id:field-artifacts", "-not-a-match").unwrap();
    app.wait_for_gone("id:artifact-corral:2", Duration::from_secs(5))
        .unwrap();
    app.press("id:nav-insight").unwrap();
    app.wait_for("id:nav-documents").unwrap();
    app.press("id:nav-documents").unwrap();
    app.wait_for("id:documents-source >> text:corral:2")
        .unwrap();
    app.press("id:btn-documents-source").unwrap();
    app.wait_for("id:artifact-full").unwrap();
    // The sample's `corral:2` by its catalog hash, not another artifact of that title.
    app.wait_for(&format!("id:artifact-full >> text:{}", "5d17".repeat(16)))
        .unwrap();
}

#[test]
fn documents_tree_expands_and_collapses_folders_in_place() {
    let mut app = library();
    // F-1 starts expanded so D-1 inside it is immediately visible in the hierarchical tree.
    app.wait_for("id:documents-row-F-1").unwrap();
    app.wait_for("id:documents-row-D-1").unwrap();
    app.wait_for("id:documents-toggle-F-1").unwrap();

    // Toggling F-1 collapses its subtree in place without navigating away.
    app.press("id:documents-toggle-F-1").unwrap();
    app.wait_for_gone("id:documents-row-D-1", Duration::from_secs(5))
        .unwrap();
    app.press("id:documents-toggle-F-1").unwrap();
    app.wait_for("id:documents-row-D-1").unwrap();

    // Selecting D-1 opens its reading view and keeps the tree visible alongside it.
    app.press("id:documents-row-D-1").unwrap();
    app.wait_for("id:btn-documents-source").unwrap();
    assert!(app.screen().matches("id:documents-row-F-1").unwrap());
}
