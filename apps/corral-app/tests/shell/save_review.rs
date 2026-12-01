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

/// Review opened on a draft the live check holds Save for lists the problems above the file
/// tabs; a placed one's Open field closes Review and shows its field.
#[test]
fn review_lists_the_live_problems_it_holds_save_for() {
    for config in [desktop(), terminal_80()] {
        let mut app = preview(
            config,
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
        app.wait_for("id:btn-config-check-0").unwrap();
        app.press("id:btn-config-review").unwrap();
        app.wait_for("id:config-review").unwrap();
        app.wait_for("id:config-review-problems").unwrap();
        app.press("id:btn-config-review-problem-0").unwrap();
        app.wait_for_gone("id:config-review", Duration::from_secs(5))
            .unwrap();
        app.wait_for("id:field-config-routing[0].profile").unwrap();
    }
}

/// On a manual clock the live check, a pause after the last edit, has not answered when Save
/// moves only as the test says, so the draft saved right after a pick is not yet checked and
/// the preview's refusal is what speaks.
fn unchecked(config: EngineConfig) -> EngineConfig {
    let mut config = config;
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    config
}

/// A rule naming a profile the set lacks, typed in Advanced › File and checked, then a pick
/// in Agents › Who runs what (no row there holds the key the refusal names): the check's
/// answer is for the draft before the pick, so Save is on.
fn unknown_rule_then_pick(app: &mut Headless) {
    app.press("id:tab-advanced-2").unwrap();
    app.type_text(
        "id:field-config-file",
        "\n[[routing]]\nprofile = \"nobody\"\n",
    )
    .unwrap();
    app.run_for(Duration::from_millis(1000)).unwrap();
    app.press("id:settings-agents").unwrap();
    app.press("id:tab-agents-0").unwrap();
    app.wait_for("id:btn-who-build").unwrap();
    app.press("id:btn-who-build").unwrap();
    app.press("id:seg-who-build-none").unwrap();
    assert!(app.screen().enabled("id:btn-config-save").unwrap());
}

/// Saving from Who runs what a draft corrald refuses: the reason shows on that page with its
/// way to the field, not only the unsaved count.
#[test]
fn a_refused_save_from_who_runs_what_shows_its_reasons_there() {
    let stored = [
        ("corral.destination", "settings"),
        ("corral.settings", "advanced"),
    ];
    for config in [desktop(), terminal_80()] {
        let mut app = preview(unchecked(config), &stored);
        unknown_rule_then_pick(&mut app);
        app.press("id:btn-config-save").unwrap();
        app.wait_for("id:config-refused").unwrap();
        app.wait_for("id:btn-config-reason-0").unwrap();
        assert!(app.screen().matches("id:who-build").unwrap());
    }
    // The phone: on the part's page, and on Agents' list of parts under the same save bar.
    let mut app = preview(unchecked(phone()), &[]);
    app.press("id:nav-settings").unwrap();
    // Leaving Advanced would ask to drop the draft, so the profile the set lacks is named in
    // Agents › Profiles instead.
    app.press("id:settings-agents").unwrap();
    app.press("id:settings-part-profiles").unwrap();
    app.press("id:seg-config-profiles-pi-luna").unwrap();
    app.press("id:btn-config-profile-advanced").unwrap();
    app.type_text("id:field-config-profiles.pi-luna.extends", "nobody")
        .unwrap();
    app.run_for(Duration::from_millis(1000)).unwrap();
    // Back from the profile to Profiles' list, then to Agents' list of parts.
    app.press("id:page-back").unwrap();
    app.press("id:page-back").unwrap();
    app.press("id:settings-part-who").unwrap();
    app.press("id:btn-who-build").unwrap();
    app.press("id:seg-who-build-none").unwrap();
    assert!(app.screen().enabled("id:btn-config-save").unwrap());
    app.press("id:btn-config-save").unwrap();
    app.wait_for("id:btn-config-reason-0").unwrap();
    app.press("id:page-back").unwrap();
    app.wait_for("id:settings-part-who").unwrap();
    app.wait_for("id:config-refused").unwrap();
}

/// Saving from the Review sheet a draft corrald refuses: the sheet gives way to the reasons.
#[test]
fn a_refused_save_from_review_leaves_its_reasons_visible() {
    let stored = [
        ("corral.destination", "settings"),
        ("corral.settings", "advanced"),
    ];
    let mut app = preview(unchecked(desktop()), &stored);
    unknown_rule_then_pick(&mut app);
    app.press("id:btn-config-review").unwrap();
    app.wait_for("id:config-review").unwrap();
    app.press("id:btn-config-review-save").unwrap();
    app.wait_for_gone("id:config-review", Duration::from_secs(5))
        .unwrap();
    app.wait_for("id:btn-config-reason-0").unwrap();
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
