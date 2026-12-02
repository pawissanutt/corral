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

fn start(idiom: Idiom) -> Headless {
    let mut config = EngineConfig::new(Root::of::<nsh_app_corral::App>());
    if idiom == Idiom::Desktop {
        config.viewport = Size::new(Points(1440.0), Points(900.0));
    }
    config.environment.os = Os::Web;
    config.environment.idiom = idiom;
    config.storage = Some(MemoryStorage::new(std::iter::empty()));
    let mut app = Headless::start_at_page(config, "https://corral.test/").unwrap();
    app.wait_for("id:nav-settings").unwrap();
    palette(&mut app, idiom, "Data: fixture");
    app
}

fn palette(app: &mut Headless, idiom: Idiom, row: &str) {
    let search = if idiom == Idiom::Phone {
        "id:btn-search"
    } else {
        "id:palette-open"
    };
    app.press(search).unwrap();
    app.type_text("id:palette-input", row).unwrap();
    app.press(&format!("text:{row}")).unwrap();
    app.wait_for_gone("id:palette-input", Duration::from_secs(5))
        .unwrap();
}

fn web(idiom: Idiom) -> Headless {
    let mut app = start(idiom);
    palette(&mut app, idiom, "T-10 Usage page explains missing records");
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

const RECORDED: &str = "id:file-mention-src/artifacts/title.rs#L18";
const UNRECORDED: &str = "id:file-mention-src/artifacts/title.rs#L18-L19";
const AMBIGUOUS: &str = "id:file-mention-title.rs";
const MISSING: &str = "id:file-mention-src/missing.rs#L3";

/// Paths written in words on the phone: a submission's mention opens the commit it recorded at
/// its line and Back returns to it; a comment that records no version asks before the current
/// one shows; a bare file name lists every file of that name rather than picking one; a missing
/// file says so and finds nothing of its name.
#[test]
fn a_phone_tap_on_a_mentioned_path_opens_its_recorded_revision_and_back_returns() {
    let mut app = web(Idiom::Phone);
    app.press(RECORDED).unwrap();
    app.wait_for("text:/return filename;/").unwrap();
    assert!(app.screen().matches("id:file-line-18").unwrap());
    assert!(app.browser().url().is_some_and(|url| url.contains(LINKED)));
    app.browser().back().unwrap();
    app.wait_for(RECORDED).unwrap();

    // No recorded version: nothing is read until the current version is asked for.
    app.press(UNRECORDED).unwrap();
    app.wait_for("id:file-unrecorded").unwrap();
    assert!(!app.screen().matches("id:file-source").unwrap());
    app.press("id:btn-file-unrecorded").unwrap();
    app.wait_for("text:/untitled/").unwrap();
    app.browser().back().unwrap();
    app.wait_for(UNRECORDED).unwrap();

    app.press(AMBIGUOUS).unwrap();
    app.press("id:btn-file-unrecorded").unwrap();
    app.wait_for("id:file-choose").unwrap();
    app.wait_for("text:/2 files named title.rs/").unwrap();
    app.press("id:file-choice-1").unwrap();
    app.wait_for("text:/archive importer/").unwrap();
    app.browser().back().unwrap();
    app.wait_for(AMBIGUOUS).unwrap();

    app.press(MISSING).unwrap();
    app.press("id:btn-file-unrecorded").unwrap();
    app.wait_for("text:/missing.rs does not exist/").unwrap();
    app.press("id:btn-file-offer").unwrap();
    app.wait_for("text:/No file named missing.rs/").unwrap();
    app.browser().back().unwrap();
    app.wait_for(MISSING).unwrap();
}

/// A path written as inline code in a task's description is a link: it opens beside the page,
/// saying the description records no version, and Escape returns to the description.
#[test]
fn a_description_mention_is_linked_in_place() {
    let mut app = web(Idiom::Desktop);
    app.press("id:tab-task-0").unwrap();
    app.press("text:src/artifacts/title.rs:18").unwrap();
    app.wait_for("id:file-unrecorded").unwrap();
    app.press("id:btn-file-unrecorded").unwrap();
    app.wait_for("text:/untitled/").unwrap();
    assert!(app.screen().matches("id:task-overview").unwrap());
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
}

const HEAD: &str = "8b32c4a9e1d7f6b5a4c3d2e1f0a9b8c7d6e5f4a3";
const BASE_SIDE: &str = "id:btn-hunk-base-src/artifacts/title.rs:16-18";
const CANDIDATE_SIDE: &str = "id:btn-hunk-candidate-src/artifacts/title.rs:16-18";
const VERDICT: &str = "id:file-mention-src/artifacts/title.rs#L19";

fn url(app: &mut Headless) -> String {
    app.browser().url().map(str::to_owned).unwrap_or_default()
}

/// On the phone a review hunk opens its deleted lines at the base commit and its added lines at
/// the submitted head, whose bytes differ, and Back returns to the same expanded hunk; a
/// verdict's mention opens the revision the verdict recorded and Back returns to its entry.
#[test]
fn a_phone_review_opens_each_side_at_its_commit_and_back_returns_to_the_hunk() {
    let mut app = web(Idiom::Phone);
    app.press(VERDICT).unwrap();
    app.wait_for("text:/untitled/").unwrap();
    assert!(app.screen().matches("id:file-line-19").unwrap());
    let at = url(&mut app);
    assert!(at.contains(HEAD), "{at}");
    app.browser().back().unwrap();
    app.wait_for(VERDICT).unwrap();

    app.press("id:tab-task-1").unwrap();
    app.press("id:btn-expand-src-artifacts-title-rs").unwrap();
    app.wait_for(BASE_SIDE).unwrap();
    app.press(BASE_SIDE).unwrap();
    app.wait_for("text:/return filename;/").unwrap();
    assert!(app.screen().matches("id:file-line-18").unwrap());
    assert!(!app.screen().matches("text:/untitled/").unwrap());
    let at = url(&mut app);
    assert!(at.contains(LINKED), "{at}");
    app.browser().back().unwrap();
    // The same hunk, still expanded, with both of its sides.
    app.wait_for(CANDIDATE_SIDE).unwrap();
    app.press(CANDIDATE_SIDE).unwrap();
    app.wait_for("text:/untitled/").unwrap();
    let at = url(&mut app);
    assert!(at.contains(HEAD), "{at}");
    app.browser().back().unwrap();
    app.wait_for(BASE_SIDE).unwrap();
}

/// Files needs no session: `site` has none, yet its tree browses folder by folder and a file
/// is found again by name, each opening the shared preview; choosing another project shows only
/// that project's tree, never rows left from the first.
#[test]
fn a_project_without_sessions_is_browsed_and_searched_in_files() {
    let mut app = start(Idiom::Desktop);
    palette(&mut app, Idiom::Desktop, "Insight › Files");
    app.press("id:files-pick-site").unwrap();
    app.press("id:files-row-pages").unwrap();
    app.wait_for("id:files-crumb-1").unwrap();
    app.press("id:files-row-pages/index.md").unwrap();
    app.wait_for("id:file-preview").unwrap();
    app.wait_for("id:file-markdown").unwrap();
    app.wait_for("text:/Welcome/").unwrap();
    app.press("id:btn-file-mode-source").unwrap();
    app.wait_for("id:file-source").unwrap();
    app.wait_for("text:/# Welcome/").unwrap();
    app.press("id:btn-file-mode-preview").unwrap();
    app.wait_for("id:file-markdown").unwrap();
    app.press("id:btn-file-close").unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:files-review-empty").unwrap();

    app.press("id:files-crumb-0").unwrap();
    // Expanding `pages/` inline via its chevron reveals `pages/index.md` inside the tree.
    app.wait_for("id:files-toggle-pages").unwrap();
    app.press("id:files-toggle-pages").unwrap();
    app.wait_for("id:files-row-pages/index.md").unwrap();
    app.press("id:files-toggle-pages").unwrap();
    app.wait_for_gone("id:files-row-pages/index.md", Duration::from_secs(5))
        .unwrap();

    app.type_text("id:field-files-search", "index").unwrap();
    app.press("id:files-row-pages/index.md").unwrap();
    app.wait_for("id:file-markdown").unwrap();
    app.wait_for("text:/Welcome/").unwrap();
    app.press("id:btn-file-close").unwrap();

    app.press("id:files-project-corral").unwrap();
    app.wait_for("id:files-row-src").unwrap();
    assert!(!app.screen().matches("id:files-row-pages").unwrap());
    assert!(!app.screen().matches("id:files-row-pages/index.md").unwrap());
}

/// Show in folder lists the file's folder at exactly the preview's commit, the file selected,
/// in the preview's place; Close then returns to the review comment with its draft unsent.
#[test]
fn show_in_folder_keeps_the_revision_and_returns_to_the_draft() {
    let mut app = web(Idiom::Desktop);
    app.type_text("id:field-comment", "Half-written reply")
        .unwrap();
    app.press(LINK).unwrap();
    app.wait_for("id:file-preview").unwrap();
    app.press("id:btn-file-show-folder").unwrap();
    app.wait_for("id:files-row-src/artifacts/title.rs").unwrap();
    app.wait_for("text:/3f9d2e1/").unwrap();
    assert!(app.screen().matches("id:files-crumb-2").unwrap());
    app.press("id:btn-file-close").unwrap();
    app.wait_for_gone("id:file-folder", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:field-comment").unwrap(),
        Some("Half-written reply")
    );
}

/// On the phone the tree and the preview are one pane at a time: Back from a file found in
/// Files returns to the tree as it was, the file still selected, not to Insight's list.
#[test]
fn phone_back_from_a_file_returns_to_the_tree() {
    let mut app = start(Idiom::Phone);
    palette(&mut app, Idiom::Phone, "Insight › Files");
    app.press("id:files-pick-site").unwrap();
    app.press("id:files-row-pages").unwrap();
    app.press("id:files-row-pages/index.md").unwrap();
    app.wait_for("id:file-markdown").unwrap();
    app.wait_for("text:/Welcome/").unwrap();
    app.browser().back().unwrap();
    app.wait_for_gone("id:file-markdown", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:files-row-pages/index.md").unwrap();
    assert!(app.screen().matches("id:files-crumb-1").unwrap());
}

/// Open file from a task starts at the task's project and HEAD with the search ready, and its
/// way back reopens the task; from an unscoped Home it asks which project.
#[test]
fn open_file_preselects_the_callers_project_or_asks_for_one() {
    let mut app = web(Idiom::Desktop);
    palette(&mut app, Idiom::Desktop, "Open file…");
    app.type_text("id:field-files-search", "title").unwrap();
    app.press("id:files-row-src/artifacts/title.rs").unwrap();
    app.wait_for("text:/untitled/").unwrap();
    app.press("id:btn-files-return").unwrap();
    app.wait_for("id:task-history").unwrap();

    app.press("id:nav-home").unwrap();
    palette(&mut app, Idiom::Desktop, "Open file…");
    app.wait_for("id:files-pick-corral").unwrap();
}

/// A file opened in Files is a step within Files: Back leaves for the task Open file was used on
/// and Forward reopens the file over the tree. Show in folder keeps that commit with the file
/// selected and adds no Files step, so Back from the folder returns to the task too.
#[test]
fn back_from_show_in_folder_over_files_returns_to_the_caller() {
    let mut app = web(Idiom::Desktop);
    palette(&mut app, Idiom::Desktop, "Open file…");
    app.type_text("id:field-files-search", "title").unwrap();
    app.press("id:files-row-src/artifacts/title.rs").unwrap();
    app.wait_for("id:file-preview").unwrap();
    // Back leaves Files with its preview; Forward opens the file over the tree again.
    app.browser().back().unwrap();
    app.wait_for("id:task-history").unwrap();
    app.browser().forward().unwrap();
    app.wait_for("id:file-preview").unwrap();
    app.wait_for("id:files").unwrap();
    app.press("id:btn-file-show-folder").unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:files-crumb-2").unwrap();
    let url = app.browser().url().map(str::to_owned).unwrap_or_default();
    assert!(url.contains("/commit/") && url.contains("?file="), "{url}");
    app.browser().back().unwrap();
    app.wait_for("id:task-history").unwrap();
    assert!(
        app.browser()
            .url()
            .is_some_and(|url| url.ends_with("/task/T-10/history"))
    );
}

/// On the phone, Back from Files that Open file opened returns to the task it left, its unsent
/// comment still there, rather than to Insight's list.
#[test]
fn phone_back_from_open_file_returns_to_the_caller_with_its_draft() {
    let mut app = web(Idiom::Phone);
    app.type_text("id:field-comment", "Half-written reply")
        .unwrap();
    phone_open_file(&mut app);
    app.browser().back().unwrap();
    app.wait_for("id:task-history").unwrap();
    assert_eq!(
        app.screen().input_text("id:field-comment").unwrap(),
        Some("Half-written reply")
    );
    // Back kept Files' entry: Forward reopens it, and Back again is the task's.
    app.browser().forward().unwrap();
    app.wait_for("id:field-files-search").unwrap();
    app.browser().back().unwrap();
    app.wait_for("id:task-history").unwrap();
}

fn phone_open_file(app: &mut Headless) {
    app.press_key("ctrl+k").unwrap();
    app.type_text("id:palette-input", "Open file…").unwrap();
    app.press("text:Open file…").unwrap();
    app.wait_for("id:field-files-search").unwrap();
}

/// Open file from a pinned preview on the phone stands at the preview's commit, and the address
/// names that Files place, not the page under it.
#[test]
fn phone_open_file_from_a_preview_names_its_files_place() {
    let mut app = web(Idiom::Phone);
    app.press(LINK).unwrap();
    app.wait_for("text:/return filename;/").unwrap();
    phone_open_file(&mut app);
    app.wait_for("text:/3f9d2e1/").unwrap();
    let url = app.browser().url().map(str::to_owned).unwrap_or_default();
    assert!(
        url.contains("/insight/files/corral/commit/") && url.contains(LINKED),
        "{url}"
    );
}

/// A project chosen in the scope switcher while Files shows another is the one browsed: the
/// address, version and rows all move to it.
#[test]
fn the_scope_switcher_moves_files_to_its_project() {
    let mut app = start(Idiom::Desktop);
    palette(&mut app, Idiom::Desktop, "Insight › Files");
    app.press("id:files-pick-corral").unwrap();
    app.wait_for("id:files-row-src").unwrap();
    app.press("id:scope-open").unwrap();
    app.press("id:scope-site").unwrap();
    app.wait_for("id:files-row-pages").unwrap();
    assert!(!app.screen().matches("id:files-row-src").unwrap());
    let url = app.browser().url().map(str::to_owned).unwrap_or_default();
    assert!(url.contains("/insight/files/site/"), "{url}");
}

/// From a tab's root too (unscoped Home, where Open file asks for a project), the phone's Files
/// stands over it: Back returns Home and Forward to Files.
#[test]
fn phone_open_file_from_a_root_goes_back_to_it() {
    let mut app = start(Idiom::Phone);
    app.press_key("ctrl+k").unwrap();
    app.type_text("id:palette-input", "Open file…").unwrap();
    app.press("text:Open file…").unwrap();
    app.wait_for("id:files-pick-corral").unwrap();
    app.browser().back().unwrap();
    app.wait_for_gone("id:files-pick-corral", Duration::from_secs(5))
        .unwrap();
    let url = app.browser().url().map(str::to_owned).unwrap_or_default();
    assert!(url.ends_with("/home"), "{url}");
    app.browser().forward().unwrap();
    app.wait_for("id:files-pick-corral").unwrap();
}

/// T-14_R1's page, a task run whose worktree holds an uncommitted `title.rs` and an untracked
/// `NOTES.md`, with an unsent draft in its composer.
fn run_page(idiom: Idiom) -> Headless {
    let mut app = start(idiom);
    if idiom == Idiom::Phone {
        app.press("id:tab-sessions").unwrap();
    } else {
        app.press("id:nav-sessions").unwrap();
    }
    app.press("id:agent-T-14_R1").unwrap();
    if idiom != Idiom::Phone {
        app.press("id:btn-open-page").unwrap();
    }
    app.wait_for("id:field-message").unwrap();
    app.type_text("id:field-message", "Half-written steer")
        .unwrap();
    app
}

fn draft(app: &Headless) -> Option<String> {
    app.screen()
        .input_text("id:field-message")
        .unwrap()
        .map(str::to_owned)
}

/// A task run's Files is the shared explorer at its own worktree: an untracked file opens there,
/// its neighbours browse, and the way back returns to the session with its draft. A line the
/// conversation cites opens at that worktree too, Show in folder lists its neighbours, Close
/// returns to the message, and the session's own view stays one explicit step away.
#[test]
fn session_files_open_the_runs_worktree_in_files_and_return_to_the_draft() {
    let mut app = run_page(Idiom::Desktop);
    app.press("id:btn-view-files").unwrap();
    app.wait_for("id:files-row-NOTES.md").unwrap();
    let url = app.browser().url().map(str::to_owned).unwrap_or_default();
    assert!(url.contains("/insight/files/corral/"), "{url}");
    // The session's reader cannot hold to a pinned checkout, so Files offers no step to it.
    assert!(!app.screen().matches("id:btn-files-session-files").unwrap());
    app.press("id:files-row-NOTES.md").unwrap();
    app.wait_for("text:/Untracked notes from the run/").unwrap();
    assert!(app.screen().matches("id:file-live").unwrap());
    app.press("id:btn-file-close").unwrap();
    app.press("id:files-row-src").unwrap();
    app.wait_for("id:files-row-src/lib.rs").unwrap();
    app.press("id:files-row-src/lib.rs").unwrap();
    app.wait_for("text:/pub mod artifacts;/").unwrap();
    app.press("id:btn-files-return").unwrap();
    app.wait_for("id:field-message").unwrap();
    assert_eq!(draft(&app).as_deref(), Some("Half-written steer"));

    app.press("text:src/artifacts/title.rs:7").unwrap();
    app.wait_for("id:file-preview").unwrap();
    app.wait_for("text:/Work in progress/").unwrap();
    assert!(app.screen().matches("id:file-line-7").unwrap());
    app.press("id:btn-file-show-folder").unwrap();
    app.wait_for("id:files-row-src/artifacts/mod.rs").unwrap();
    app.press("id:btn-file-show-preview").unwrap();
    app.wait_for("id:file-line-7").unwrap();
    // A pinned live link never leads to the session's reader, which could show a successor
    // run's bytes in the same checkout as this run's.
    assert!(!app.screen().matches("id:btn-file-session-files").unwrap());
    app.press("id:btn-file-close").unwrap();
    app.wait_for_gone("id:file-preview", Duration::from_secs(5))
        .unwrap();
    assert_eq!(draft(&app).as_deref(), Some("Half-written steer"));

    // What the shared preview does not draw stays in the session's own view, a separate step
    // from the session itself.
    app.press("id:btn-session-actions").unwrap();
    app.press("id:act-session-files").unwrap();
    app.wait_for("id:files-tree").unwrap();
    assert!(!app.screen().matches("id:file-preview").unwrap());
}

/// The same on the phone: Files and the cited file are pages of their own, and Back returns to
/// the session with its draft.
#[test]
fn phone_session_files_and_a_cited_line_return_to_the_draft() {
    let mut app = run_page(Idiom::Phone);
    app.press("id:btn-session-actions").unwrap();
    app.press("id:act-view-files").unwrap();
    app.wait_for("id:files-row-NOTES.md").unwrap();
    app.press("id:files-row-NOTES.md").unwrap();
    app.wait_for("text:/Untracked notes from the run/").unwrap();
    app.browser().back().unwrap();
    app.wait_for("id:files-row-src").unwrap();
    app.browser().back().unwrap();
    app.wait_for("id:field-message").unwrap();
    assert_eq!(draft(&app).as_deref(), Some("Half-written steer"));

    app.press("text:src/artifacts/title.rs:7").unwrap();
    app.wait_for("text:/Work in progress/").unwrap();
    app.browser().back().unwrap();
    app.wait_for("id:field-message").unwrap();
    assert_eq!(draft(&app).as_deref(), Some("Half-written steer"));
}

/// A role without file access gets no way into files: Ask's assistant session offers no Files
/// view, and its page names no worktree for the explorer.
#[test]
fn an_assistant_session_offers_no_files() {
    let mut app = start(Idiom::Desktop);
    app.press("id:nav-sessions").unwrap();
    app.press("id:agent-A-15").unwrap();
    app.wait_for("text:/Is T-14 drawing real dates yet/")
        .unwrap();
    assert!(!app.screen().matches("id:btn-view-files").unwrap());
    app.press_key("alt+f").unwrap();
    assert!(!app.screen().matches("id:field-files-search").unwrap());
    assert!(!app.screen().matches("id:files-tree").unwrap());
}

/// Clicking a folder row toggles its children inline under the repository root while keeping root
/// siblings visible, multiple branches can stay open together, and Collapse all folds them at once.
#[test]
fn files_tree_toggles_folders_inline_and_collapses_all() {
    let mut app = start(Idiom::Desktop);
    palette(&mut app, Idiom::Desktop, "Insight › Files");
    app.press("id:files-pick-corral").unwrap();
    app.wait_for("id:files-row-src").unwrap();
    app.wait_for("id:files-row-README.md").unwrap();

    // Clicking the folder row itself expands `src` inline and keeps root siblings visible.
    app.press("id:files-row-src").unwrap();
    app.wait_for("id:files-row-src/lib.rs").unwrap();
    assert!(app.screen().matches("id:files-row-README.md").unwrap());

    // Clicking `src` again collapses it in place.
    app.press("id:files-row-src").unwrap();
    app.wait_for_gone("id:files-row-src/lib.rs", Duration::from_secs(5))
        .unwrap();

    // Expanding multiple branches reveals Collapse all, which closes every expanded folder.
    app.press("id:files-row-src").unwrap();
    app.press("id:files-row-assets").unwrap();
    app.wait_for("id:files-row-src/lib.rs").unwrap();
    app.wait_for("id:files-row-assets/logo.png").unwrap();
    app.press("id:btn-files-collapse-all").unwrap();
    app.wait_for_gone("id:files-row-src/lib.rs", Duration::from_secs(5))
        .unwrap();
    app.wait_for_gone("id:files-row-assets/logo.png", Duration::from_secs(5))
        .unwrap();
}
