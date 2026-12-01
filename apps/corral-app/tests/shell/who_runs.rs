//! Settings › Overview and Agents › Who runs what on the sample: the rows drawn from the draft in
//! every form, and a pick that joins the Workspace draft the save bar counts.

use super::*;

/// Whether the save bar's Discard can be pressed: only while the draft holds an edit.
fn unsaved(app: &Headless) -> bool {
    app.screen().enabled("id:btn-config-discard").unwrap()
}

/// Build's No default was an immediate save of its own in Runtimes; here it is a draft edit, so
/// the save bar must count it.
fn no_default_joins_the_draft(mut app: Headless) {
    for job in ["ask", "build", "terminal", "workers", "review"] {
        app.wait_for(&format!("id:who-{job}")).unwrap();
    }
    app.wait_for("id:btn-config-discard").unwrap();
    assert!(!unsaved(&app), "the sample starts with an edit");
    app.press("id:btn-who-build").unwrap();
    app.press("id:seg-who-build-none").unwrap();
    app.wait_for_gone("id:seg-who-build-none", Duration::from_secs(5))
        .unwrap();
    assert!(unsaved(&app), "the pick did not join the draft");
    app.press("id:btn-config-discard").unwrap();
}

#[test]
fn who_runs_what_picks_join_the_workspace_draft_in_every_form() {
    let stored = [
        ("corral.destination", "settings"),
        ("corral.settings", "agents"),
    ];
    for config in [desktop(), terminal_80()] {
        let mut app = preview(config, &stored);
        app.press("id:tab-agents-0").unwrap();
        no_default_joins_the_draft(app);
    }
    let mut app = preview(phone(), &[]);
    app.press("id:nav-settings").unwrap();
    app.press("id:settings-agents").unwrap();
    app.press("id:settings-part-who").unwrap();
    no_default_joins_the_draft(app);
}

/// Overview reads the same draft: its attention list (or the line saying nothing needs the
/// owner), the jobs' rows and the workspace's facts all show once corral.toml is read.
#[test]
fn overview_shows_attention_jobs_and_facts() {
    let stored = [
        ("corral.destination", "settings"),
        ("corral.settings", "overview"),
    ];
    for config in [desktop(), terminal_80()] {
        let mut app = preview(config, &stored);
        app.wait_for("id:who-build").unwrap();
        app.wait_for("id:overview-facts").unwrap();
        let screen = app.screen();
        assert!(
            screen.matches("id:attention-0").unwrap()
                || screen.matches("id:attention-none").unwrap()
        );
        app.press("id:btn-who-edit").unwrap();
        app.wait_for("id:btn-who-build").unwrap();
    }
}
