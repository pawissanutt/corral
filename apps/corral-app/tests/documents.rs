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
