//! The Workspace sections' one save model on the sample: Review shows the draft per file with
//! hunks that open their fields, the live check marks a draft corrald would refuse and holds
//! Save before it is pressed, and a set without delegation gets one from its sentence.

use super::*;

const AGENTS: [(&str, &str); 2] = [
    ("corral.destination", "settings"),
    ("corral.settings", "agents"),
];

/// An edit to a profile shows in Review as corral.toml's hunk, whose Open field closes Review
/// and shows the field again (a sheet on desktop, the content pane's view in a terminal).
#[test]
fn review_shows_the_changed_file_and_a_hunk_opens_its_field() {
    for config in [desktop(), terminal_80()] {
        let mut app = preview(config, &AGENTS);
        app.press("id:tab-agents-1").unwrap();
        let model = "id:field-config-profiles.pi-luna.model";
        app.press("id:seg-config-profiles-pi-luna").unwrap();
        app.type_text(model, "-custom").unwrap();
        app.press("id:btn-config-review").unwrap();
        app.wait_for("id:config-review").unwrap();
        app.wait_for("id:config-review-file-0").unwrap();
        app.wait_for("id:config-review-hunk-0").unwrap();
        app.press("id:btn-config-review-open-0").unwrap();
        app.wait_for_gone("id:config-review", Duration::from_secs(5))
            .unwrap();
        app.wait_for(model).unwrap();
        assert!(app.screen().enabled("id:btn-config-save").unwrap());
    }
}

/// The phone shows Review as the page itself, with its own way back to editing.
#[test]
fn phone_review_is_the_page_and_closes_back_to_the_part() {
    let mut app = preview(phone(), &[]);
    app.press("id:nav-settings").unwrap();
    app.press("id:settings-agents").unwrap();
    app.press("id:settings-part-profiles").unwrap();
    app.press("id:seg-config-profiles-pi-luna").unwrap();
    app.type_text("id:field-config-profiles.pi-luna.model", "-custom")
        .unwrap();
    app.press("id:btn-config-review").unwrap();
    app.wait_for("id:config-review-hunk-0").unwrap();
    app.press("id:btn-config-review-close").unwrap();
    app.wait_for_gone("id:config-review", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:field-config-profiles.pi-luna.model")
        .unwrap();
}

/// A rule naming a profile the set does not have: the live check says so before Save, and
/// Save stays off until it is fixed (here, discarded).
#[test]
fn the_live_check_holds_save_for_a_draft_corrald_would_refuse() {
    let mut app = preview(
        desktop(),
        &[
            ("corral.destination", "settings"),
            ("corral.settings", "advanced"),
        ],
    );
    app.press("id:tab-advanced-2").unwrap();
    app.type_text(
        "id:field-config-file",
        "\n[[routing]]\nprofile = \"nobody\"\n",
    )
    .unwrap();
    app.wait_for("id:config-check").unwrap();
    assert!(!app.screen().enabled("id:btn-config-save").unwrap());
    app.press("id:btn-config-discard").unwrap();
    app.wait_for_gone("id:config-check", Duration::from_secs(5))
        .unwrap();
}

/// A new set has no delegation table and says so; Add delegation gives it one in the draft.
#[test]
fn add_delegation_gives_a_set_its_table() {
    let mut app = preview(desktop(), &AGENTS);
    app.press("id:tab-agents-2").unwrap();
    app.type_text("id:field-config-new-configs", "fresh")
        .unwrap();
    app.press("id:btn-config-add-configs").unwrap();
    app.wait_for("id:config-no-delegation").unwrap();
    app.press("id:btn-config-add-delegation").unwrap();
    app.wait_for_gone("id:config-no-delegation", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().enabled("id:btn-config-discard").unwrap());
}
