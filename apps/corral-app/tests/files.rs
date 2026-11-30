//! Headless tests of a project file opened in context, over the explicit sample preview: T-10's
//! review comment links `src/artifacts/title.rs:18` at a commit HEAD has since moved past.

use std::time::Duration;

use nsh_core::{
    Points, Size,
    platform::{Idiom, Os},
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{Headless, MemoryStorage};

const LINKED: &str = "3f9d2e17c5a04b8e9d61f0a2b7c4e5d6a8b9c0d1";
const LINK: &str = "id:file-link-file/corral/commit/3f9d2e17c5a04b8e9d61f0a2b7c4e5d6a8b9c0d1/src/artifacts/title%2Ers?lines=18";

fn web(idiom: Idiom) -> Headless {
    let mut config = EngineConfig::new(Root::of::<nsh_app_corral::App>());
    if idiom == Idiom::Desktop {
        config.viewport = Size::new(Points(1440.0), Points(900.0));
    }
    config.environment.os = Os::Web;
    config.environment.idiom = idiom;
    config.storage = Some(MemoryStorage::new(std::iter::empty()));
    let mut app = Headless::start_at_page(config, "https://corral.test/").unwrap();
    app.wait_for("id:nav-settings").unwrap();
    let search = if idiom == Idiom::Phone {
        "id:btn-search"
    } else {
        "id:palette-open"
    };
    for row in ["Data: fixture", "T-10 Usage page explains missing records"] {
        app.press(search).unwrap();
        app.type_text("id:palette-input", row).unwrap();
        app.press(&format!("text:{row}")).unwrap();
        app.wait_for_gone("id:palette-input", Duration::from_secs(5))
            .unwrap();
    }
    app.press("id:tab-task-2").unwrap();
    app.wait_for(LINK).unwrap();
    app
}

/// The review comment's link opens the linked commit's line beside the comment, the current
/// version is one explicit step, the browser's Back returns to the comment with the unsent draft
/// still there, and the copied link, followed from a reply, still shows the linked bytes after
/// HEAD moved; Escape closes it.
#[test]
fn a_pinned_line_opens_beside_the_review_and_back_returns_to_it() {
    let mut app = web(Idiom::Desktop);
    app.type_text("id:field-comment", "Half-written reply")
        .unwrap();
    app.press(LINK).unwrap();
    app.wait_for("id:file-preview").unwrap();
    app.wait_for("text:/return filename;/").unwrap();
    assert!(app.screen().matches("id:file-line-18").unwrap());
    assert!(app.screen().matches("id:task-history").unwrap());
    let url = app.browser().url().map(str::to_owned).unwrap_or_default();
    assert!(url.contains(LINKED) && url.ends_with("?lines=18"), "{url}");

    app.press("id:btn-file-copy-link").unwrap();
    let copied = app
        .screen()
        .clipboard()
        .map(str::to_owned)
        .unwrap_or_default();
    assert_eq!(copied, url);

    app.press("id:btn-file-current").unwrap();
    app.wait_for("text:/untitled/").unwrap();
    assert!(!app.browser().url().unwrap_or_default().contains(LINKED));
    app.browser().back().unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:field-comment").unwrap(),
        Some("Half-written reply")
    );

    // The copied link, pasted into a reply and followed, still shows the linked commit's bytes.
    app.type_text("id:field-comment", &format!(" {copied}"))
        .unwrap();
    app.press("id:btn-comment-send").unwrap();
    app.wait_for(&format!("text:/{LINKED}/")).unwrap();
    app.press(&format!("{LINK} >> nth=0")).unwrap();
    app.wait_for("text:/return filename;/").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
}

/// Close is not a new step: after it, Back leaves the page the file was over rather than
/// opening the file again.
#[test]
fn back_after_closing_a_file_does_not_reopen_it() {
    let mut app = web(Idiom::Desktop);
    let entries = app.browser().entries().len();
    app.press(LINK).unwrap();
    app.wait_for("id:file-preview").unwrap();
    app.press("id:btn-file-close").unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
    assert!(
        app.browser()
            .url()
            .is_some_and(|url| url.ends_with("/task/T-10/history"))
    );
    assert_eq!(app.browser().entries().len(), entries + 1);
    app.browser().back().unwrap();
    assert!(!app.screen().matches("id:file-preview").unwrap());
}

/// On the phone the file is a page of its own; Back returns to the History tab it was opened
/// from.
#[test]
fn a_phone_link_opens_the_file_full_screen_and_back_returns() {
    let mut app = web(Idiom::Phone);
    app.press(LINK).unwrap();
    app.wait_for("text:/return filename;/").unwrap();
    app.browser().back().unwrap();
    app.wait_for_gone("text:/return filename;/", Duration::from_secs(5))
        .unwrap();
    app.wait_for(LINK).unwrap();
}
