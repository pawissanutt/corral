//! The places and their pages: the sidebar and the phone's tabs reach each, Settings and its
//! sections, the stored destination, the disconnected state, the scope and the terminal's room.

use super::*;

#[test]
fn both_forms_open_on_home() {
    let mut app = preview(phone(), &[]);
    assert_text(&mut app, "page-title", "Home");
    drop(app);

    let mut app = preview(desktop(), &[]);
    app.wait_for("id:list-home").unwrap();
}

/// The desktop sidebar shows Core destinations, independently expandable page groups
/// (`Code & Docs`, `Architecture`, `Monitor`) with icons before every page, and swaps into
/// the dedicated Settings sidebar with a `Back to app` button when Settings opens.
#[test]
fn desktop_sidebar_reaches_every_place_and_activity_page() {
    let mut app = preview(desktop(), &[]);
    for (slug, shows) in [
        ("home", "list-home"),
        ("inbox", "page-title"),
        ("tasks", "list-tasks"),
        ("sessions", "page-title"),
    ] {
        app.press(&format!("id:nav-{slug}")).unwrap();
        app.wait_for(&format!("id:{shows}")).unwrap();
        assert_eq!(app.screen().count("id:nav-usage").unwrap(), 0);
        assert_eq!(app.screen().count("id:nav-structure").unwrap(), 0);
    }
    // `Code & Docs` starts expanded by default.
    for slug in ["files", "history", "documents", "artifacts"] {
        app.wait_for(&format!("id:nav-{slug}")).unwrap();
        app.press(&format!("id:nav-{slug}")).unwrap();
        app.wait_for("id:page-title").unwrap();
        assert!(selected(&app, &format!("nav-{slug}")), "{slug} is current");
    }
    // Expanding Monitor keeps Code & Docs open as well.
    app.press("id:nav-group-monitor").unwrap();
    app.wait_for("id:nav-files").unwrap();
    for slug in ["timeline", "feed", "usage", "host"] {
        app.wait_for(&format!("id:nav-{slug}")).unwrap();
        app.press(&format!("id:nav-{slug}")).unwrap();
        app.wait_for("id:page-title").unwrap();
        assert!(selected(&app, &format!("nav-{slug}")), "{slug} is current");
    }
    app.press("id:nav-group-architecture").unwrap();
    for (slug, title) in [
        ("structure", "Structure"),
        ("runtime", "Runtime"),
        ("data", "Data"),
        ("lenses", "Lenses"),
    ] {
        app.wait_for(&format!("id:nav-{slug}")).unwrap();
        app.press(&format!("id:nav-{slug}")).unwrap();
        assert_text(&mut app, "page-title", title);
        assert!(selected(&app, &format!("nav-{slug}")), "{slug} is current");
    }
    // Settings swaps the sidebar into Dedicated Settings navigation, and Back returns to Lenses.
    app.press("id:nav-settings").unwrap();
    app.wait_for("id:btn-settings-back").unwrap();
    app.wait_for("id:settings-overview").unwrap();
    app.wait_for("id:settings-connection").unwrap();
    app.wait_for("id:settings-devices").unwrap();
    assert_eq!(app.screen().count("id:nav-usage").unwrap(), 0);
    app.press("id:btn-settings-back").unwrap();
    app.wait_for("id:nav-group-code").unwrap();
    assert_text(&mut app, "page-title", "Lenses");
}

/// The phone's tabs are the places; Activity's and Insight's roots list their pages, each a
/// page pushed over the list.
#[test]
fn phone_tabs_reach_every_place_and_activity_page() {
    let mut app = preview(phone(), &[]);
    for (slug, title) in [("tasks", "Tasks"), ("home", "Home")] {
        app.press(&format!("id:tab-{slug}")).unwrap();
        assert_text(&mut app, "page-title", title);
    }
    app.press("id:tab-sessions").unwrap();
    app.wait_for("id:page-title").unwrap();

    app.press("id:tab-activity").unwrap();
    assert_text(&mut app, "page-title", "Activity");
    for slug in ["feed", "timeline", "usage", "artifacts"] {
        app.wait_for(&format!("id:nav-{slug}")).unwrap();
        app.press(&format!("id:nav-{slug}")).unwrap();
        app.wait_for_gone("id:nav-feed", Duration::from_secs(5))
            .unwrap();
        app.back().unwrap();
        app.wait_for("id:nav-feed").unwrap();
    }
    assert_eq!(app.screen().count("id:nav-system").unwrap(), 0);

    app.press("id:tab-insight").unwrap();
    assert_text(&mut app, "page-title", "Insight");
    for (slug, title) in [
        ("structure", "Structure"),
        ("runtime", "Runtime"),
        ("data", "Data"),
        ("lenses", "Lenses"),
    ] {
        app.wait_for(&format!("id:nav-{slug}")).unwrap();
        app.press(&format!("id:nav-{slug}")).unwrap();
        app.wait_for_gone("id:nav-structure", Duration::from_secs(5))
            .unwrap();
        app.wait_for(&format!("text:/^{title}$/")).unwrap();
        app.back().unwrap();
        app.wait_for("id:nav-structure").unwrap();
    }
}

/// The phone's Insight list had no address, so the entry under Runtime kept Settings': the
/// browser's Back opened Settings with a new entry and Forward could not bring Runtime back.
#[test]
fn phone_browser_back_and_forward_walk_the_insight_list_and_its_page() {
    let mut config = phone();
    config.storage = Some(MemoryStorage::new(std::iter::empty()));
    let mut app = Headless::start_at_page(config, "https://corral.test/").unwrap();
    app.wait_for("id:nav-settings").unwrap();
    app.press("id:btn-search").unwrap();
    app.type_text("id:palette-input", "Data: fixture").unwrap();
    app.press("text:Data: fixture").unwrap();
    app.wait_for_gone("id:palette-input", Duration::from_secs(5))
        .unwrap();
    app.press("id:nav-settings").unwrap();
    app.wait_for("id:settings-devices").unwrap();

    let url = |app: &mut Headless| app.browser().url().map(str::to_owned);
    app.press("id:tab-insight").unwrap();
    app.wait_for("id:insight-list").unwrap();
    assert_eq!(
        url(&mut app).as_deref(),
        Some("https://corral.test/insight")
    );
    app.press("id:nav-runtime").unwrap();
    app.wait_for_gone("id:nav-structure", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        url(&mut app).as_deref(),
        Some("https://corral.test/insight/runtime")
    );
    let entries = app.browser().entries().len();

    app.browser().back().unwrap();
    app.wait_for("id:nav-structure").unwrap();
    assert_eq!(
        url(&mut app).as_deref(),
        Some("https://corral.test/insight")
    );
    assert_eq!(app.screen().count("id:settings-devices").unwrap(), 0);
    assert_eq!(app.browser().entries().len(), entries);

    app.browser().forward().unwrap();
    app.wait_for_gone("id:nav-structure", Duration::from_secs(5))
        .unwrap();
    app.wait_for("text:/^Runtime$/").unwrap();
    assert_eq!(
        url(&mut app).as_deref(),
        Some("https://corral.test/insight/runtime")
    );
    assert_eq!(app.browser().entries().len(), entries);
}

/// The phone has no canvas map: with a project chosen, System lists the same nodes, and the
/// picked one's edges under it, which pick the other end.
#[test]
fn phone_system_lists_the_map_and_the_picked_nodes_edges() {
    let mut app = preview(phone(), &[]);
    app.press("id:tab-insight").unwrap();
    app.press("id:nav-structure").unwrap();
    app.press("id:system-pick-corral").unwrap();
    app.wait_for("id:system-tree").unwrap();
    app.press("id:node-c-crates-corral-facts").unwrap();
    app.wait_for("id:edge-line-0").unwrap();
    app.press("id:edge-line-0").unwrap();
    app.wait_for("id:inspector-title").unwrap();
}

/// Settings has no tab: the gear in the head opens it over the tab in view, and its sections
/// push their pages; Agents pushes the list of its parts, each part pushed in turn.
#[test]
fn phone_settings_open_from_the_gear_and_their_sections_push_their_pages() {
    let mut app = preview(phone(), &[]);
    app.press("id:tab-tasks").unwrap();
    app.press("id:nav-settings").unwrap();
    assert_text(&mut app, "page-title", "Settings");
    app.wait_for("id:settings-devices").unwrap();
    app.press("id:settings-agents").unwrap();
    assert_text(&mut app, "page-title", "Agents");
    app.press("id:settings-part-profiles").unwrap();
    assert_text(&mut app, "page-title", "Profiles");
    app.back().unwrap();
    assert_text(&mut app, "page-title", "Agents");
    app.back().unwrap();
    assert_text(&mut app, "page-title", "Settings");
    app.back().unwrap();
    assert_text(&mut app, "page-title", "Tasks");
}

/// Opens Agents › Capability sets on the phone: the list of Agents' parts, then the part.
fn open_capability_sets(app: &mut Headless) {
    app.press("id:settings-agents").unwrap();
    app.press("id:settings-part-caps").unwrap();
}

#[test]
fn pi_hosted_tools_form_saves_and_reopens_both_routes() {
    let mut app = preview(phone(), &[]);
    app.press("id:nav-settings").unwrap();
    // Hosted tools belong to a config: Capability sets shows the first, coding.
    open_capability_sets(&mut app);
    for (tool, provider, model) in [
        ("web-search", "openai-codex", "gpt-6.1-sol"),
        ("image-gen", "openai", "gpt-image-1"),
    ] {
        app.press(&format!("id:btn-pi-hosted-tools-{tool}-route"))
            .unwrap();
        app.press(&format!("id:seg-pi-hosted-tools-{tool}-{provider}"))
            .unwrap();
        app.type_text(&format!("id:field-pi-hosted-tools-{tool}-model"), model)
            .unwrap();
    }
    // The routes joined the configuration draft; the save bar sends them with the rest.
    app.press("id:btn-config-save").unwrap();
    app.wait_for("text:/Saved corral.toml/").unwrap();
    app.back().unwrap();
    app.back().unwrap();
    open_capability_sets(&mut app);
    for (tool, expected) in [("web-search", "gpt-6.1-sol"), ("image-gen", "gpt-image-1")] {
        let id = format!("id:field-pi-hosted-tools-{tool}-model");
        app.wait_for(&id).unwrap();
        assert_eq!(app.screen().input_text(&id).unwrap(), Some(expected));
    }
}

/// The draft is the Workspace sections' one: going from a profile back to its list, to Task
/// routing and to Projects keeps the edit and never asks; only leaving the Workspace sections
/// for the Settings list asks first.
#[test]
fn phone_profile_edits_survive_moving_between_workspace_parts_and_sections() {
    let mut app = preview(phone(), &[]);
    app.press("id:nav-settings").unwrap();
    app.press("id:settings-agents").unwrap();
    app.press("id:settings-part-profiles").unwrap();
    let row = "id:seg-config-profiles-pi-luna";
    let model = "id:field-config-profiles.pi-luna.model";
    app.press(row).unwrap();
    app.type_text(model, "-custom").unwrap();
    let drafted = app.screen().input_text(model).unwrap().unwrap().to_owned();
    assert_ne!(drafted, "luna");
    // The standard Back returns to the profile list, then to Agents' parts, without asking.
    app.back().unwrap();
    app.wait_for_gone(model, Duration::from_secs(5)).unwrap();
    app.wait_for(row).unwrap();
    app.back().unwrap();
    app.wait_for("id:settings-part-routing").unwrap();
    assert_eq!(app.screen().count("id:confirm").unwrap(), 0);
    app.press("id:settings-part-routing").unwrap();
    app.wait_for("id:btn-config-rule-add").unwrap();
    app.back().unwrap();
    app.press("id:settings-part-profiles").unwrap();
    app.press(row).unwrap();
    assert_eq!(
        app.screen().input_text(model).unwrap(),
        Some(drafted.as_str())
    );
    // From Agents' parts, Back leaves the Workspace sections, which asks first.
    app.back().unwrap();
    app.wait_for(row).unwrap();
    app.back().unwrap();
    app.wait_for("id:settings-part-routing").unwrap();
    app.back().unwrap();
    app.wait_for("id:confirm").unwrap();
}

/// On the desktop the Workspace sections share the draft and its save bar: moving from Agents
/// to Advanced and back keeps an unsaved edit, never asks, and the save bar still holds it;
/// leaving for a device section asks once.
#[test]
fn desktop_workspace_sections_share_the_draft_without_asking() {
    let mut app = preview(desktop(), &[("corral.destination", "settings")]);
    app.press("id:settings-agents").unwrap();
    app.press("id:tab-agents-1").unwrap();
    let row = "id:seg-config-profiles-pi-luna";
    let model = "id:field-config-profiles.pi-luna.model";
    app.press(row).unwrap();
    app.type_text(model, "-custom").unwrap();
    let drafted = app.screen().input_text(model).unwrap().unwrap().to_owned();
    app.press("id:settings-advanced").unwrap();
    app.wait_for("id:tab-advanced-0").unwrap();
    assert_eq!(app.screen().count("id:confirm").unwrap(), 0);
    assert!(
        app.screen().enabled("id:btn-config-save").unwrap(),
        "the save bar holds the edit made in Agents"
    );
    // Agents opens again at Profiles, the part it showed last, the edit still there.
    app.press("id:settings-agents").unwrap();
    app.wait_for(model).unwrap();
    assert_eq!(
        app.screen().input_text(model).unwrap(),
        Some(drafted.as_str())
    );
    app.press("id:settings-general").unwrap();
    app.wait_for("id:confirm").unwrap();
}

#[test]
fn disconnected_state_shows_no_healthy_segment_and_no_count() {
    for config in [desktop(), phone()] {
        let mut app = with_storage(config, &[]);
        app.wait_for("text:not connected").unwrap();
        // The destination says why it is empty and offers the way to connect and the preview.
        app.wait_for("id:btn-connect").unwrap();
        assert!(app.screen().count("id:btn-preview").unwrap() > 0);
        let texts = app.screen().texts();
        assert!(texts.contains(&"corrald"));
        assert!(texts.contains(&"not connected"));
        for healthy in ["healthy", "reachable"] {
            assert!(!texts.contains(&healthy), "disconnected shows {healthy}");
        }
        assert_eq!(app.screen().count("id:count-home").unwrap(), 0);
    }
}

/// A restart shows the place stored, and a slug the nine-destination app stored opens the
/// place that took its content over (except `inbox`, which is Activity › Inbox again).
#[test]
fn destination_is_restored_from_storage() {
    for (config, phone) in [(desktop(), false), (phone(), true)] {
        for stored in ["tasks", "plans", "review"] {
            let mut app = preview(config.clone(), &[("corral.destination", stored)]);
            app.wait_for("id:list-tasks").unwrap();
            assert_text(&mut app, "page-title", "Tasks");
        }
        let mut app = preview(config.clone(), &[("corral.destination", "now")]);
        if phone {
            assert_text(&mut app, "page-title", "Home");
        } else {
            app.wait_for("id:list-home").unwrap();
        }
        // `inbox` names Activity › Inbox now, no longer the former Home.
        let app = with_storage(config.clone(), &[("corral.destination", "inbox")]);
        let titles: Vec<String> = app
            .screen()
            .layout_nodes()
            .iter()
            .filter(|node| node.test_id.as_deref() == Some("page-title"))
            .filter_map(|node| node.text.as_ref().map(|text| text.text.text.clone()))
            .collect();
        assert!(
            !titles.is_empty() && titles.iter().all(|title| title == "Inbox"),
            "{titles:?}"
        );
    }
}

/// The one project scope narrows every place at once: scoping to a project from the sidebar's
/// switcher leaves Tasks without the other projects' rows, and All projects brings them back.
#[test]
fn the_scope_switcher_scopes_every_place_to_one_project() {
    let mut app = preview(desktop(), &[("corral.destination", "tasks")]);
    // T-8 is the corral project's.
    app.wait_for("id:task-T-8").unwrap();
    app.press("id:scope-open").unwrap();
    app.wait_for("id:scope-all").unwrap();
    app.press("id:scope-site").unwrap();
    app.wait_for_gone("id:task-T-8", Duration::from_secs(5))
        .unwrap();
    app.press("id:nav-home").unwrap();
    app.wait_for("id:list-home").unwrap();
    assert_eq!(app.screen().count("id:task-T-8").unwrap(), 0);
    app.press("id:scope-open").unwrap();
    app.wait_for("id:scope-all").unwrap();
    app.press("id:scope-all").unwrap();
    app.wait_for("id:task-T-8").unwrap();
}

/// The successor of the 80-column Inbox: at 80 × 24 Home keeps what needs you on the page, its
/// heading and its first row in view.
#[test]
fn terminal_80_columns_keeps_what_needs_you_in_view() {
    let mut app = preview(terminal_80(), &[]);
    app.wait_for("id:section-needs-you").unwrap();
    let nodes = app.screen().layout_nodes();
    for id in ["section-needs-you", "task-T-8"] {
        let node = nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("id:{id} is on the page"));
        let bounds = &node.bounds;
        assert!(
            bounds.size.height.0 > 0.0 && bounds.origin.y.0 + bounds.size.height.0 <= 384.0,
            "id:{id} is in view: {bounds:?}"
        );
    }
}

/// The folded terminal sidebar showed Insight only as its key `m`: its four pages, and which
/// one shows, were not in it. They follow the key while Insight shows, the current one marked.
#[test]
fn the_folded_terminal_sidebar_lists_insights_pages_and_marks_the_current_one() {
    let mut app = preview(terminal_80(), &[]);
    app.wait_for("id:nav-insight").unwrap();
    // Folded: the place is its key, without its name.
    assert_eq!(app.screen().count("text:/^Insight$/").unwrap(), 0);
    assert_eq!(app.screen().count("id:nav-runtime").unwrap(), 0);
    app.press("id:nav-insight").unwrap();
    app.wait_for("id:nav-runtime").unwrap();
    assert!(selected(&app, "nav-structure"));
    app.press("id:nav-runtime").unwrap();
    app.wait_for("text:/^Runtime$/").unwrap();
    assert!(selected(&app, "nav-runtime"));
    assert!(!selected(&app, "nav-structure"));
    assert!(selected(&app, "nav-insight"));
    for page in ["data", "lenses"] {
        app.wait_for(&format!("id:nav-{page}")).unwrap();
    }
}

/// The grouping switch asks the feed for the other grouping and redraws the lanes from its
/// answer: By run draws one lane per run, which By task does not have, and a live run's lane
/// opens its session page: T-15's headless run has no Pi host, so the page is its read-only log;
/// the first press selects the lane.
#[test]
fn timeline_grouping_redraws_the_lanes_from_the_feed() {
    let mut app = preview(terminal_80(), &[("corral.destination", "timeline")]);
    app.wait_for("id:lane-T-15").unwrap();
    assert_eq!(app.screen().count("id:lane-T-15/R1").unwrap(), 0);
    app.press("id:seg-group-1").unwrap();
    app.wait_for("id:lane-T-15/R1").unwrap();
    // The first press selects the lane and shows its inspector; the second opens it.
    app.press("id:lane-T-15/R1").unwrap();
    app.wait_for("id:inspector").unwrap();
    app.press("id:lane-T-15/R1").unwrap();
    app.wait_for("id:session-log").unwrap();
}

/// A redraw that replaced the Timeline's buttons would drop the keyboard focus: the Enter that
/// folds a plan or selects a lane must leave the focus on it, so the next Enter unfolds the
/// plan and opens the lane.
#[test]
fn timeline_keyboard_focus_survives_folding_a_plan_and_selecting_a_lane() {
    let mut config = terminal_80();
    config.viewport = Size::new(Points(1120.0), Points(704.0));
    let mut app = preview(config, &[("corral.destination", "timeline")]);
    app.wait_for("id:lane-T-11").unwrap();
    // A row leads with the focus mark while the keyboard is on it.
    let focused =
        |app: &Headless, id: &str| app.screen().count(&format!("id:{id} >> text:›")).unwrap() > 0;
    // The first plan's header, which holds T-11.
    let mut tabs = 0;
    while !focused(&app, "plan-T-1") {
        assert!(tabs < 40, "Tab reached no plan header");
        app.press_key("tab").unwrap();
        tabs += 1;
    }
    app.press_key("enter").unwrap();
    app.wait_for_gone("id:lane-T-11", Duration::from_secs(5))
        .unwrap();
    assert!(focused(&app, "plan-T-1"), "folding keeps the focus");
    app.press_key("enter").unwrap();
    app.wait_for("id:lane-T-11").unwrap();
    // The sample follows the real clock, so which of the plan's lanes precede T-11 varies.
    let mut tabs = 0;
    while !focused(&app, "lane-T-11") {
        assert!(tabs < 10, "Tab from the plan header reached no lane-T-11");
        app.press_key("tab").unwrap();
        tabs += 1;
    }
    app.press_key("enter").unwrap();
    app.wait_for("id:inspector").unwrap();
    assert!(
        selected(&app, "lane-T-11"),
        "Enter selects the focused lane"
    );
    assert!(focused(&app, "lane-T-11"), "selecting keeps the focus");
    app.press_key("enter").unwrap();
    app.wait_for("id:task-page").unwrap();
}

/// An 80 × 24 terminal reaches every part of Agents and Advanced: each sub-tab is in the strip,
/// and pressing it shows that part, titled by it.
#[test]
fn terminal_80_columns_reaches_every_workspace_part() {
    let mut app = preview(terminal_80(), &[("corral.destination", "settings")]);
    for (section, parts) in [
        (
            "agents",
            &[
                "Who runs what",
                "Profiles",
                "Capability sets",
                "Runtimes",
                "Task routing",
            ][..],
        ),
        (
            "advanced",
            &["Limits and defaults", "Artifacts", "File"][..],
        ),
    ] {
        app.press(&format!("id:settings-{section}")).unwrap();
        for (at, title) in parts.iter().enumerate() {
            app.press(&format!("id:tab-{section}-{at}")).unwrap();
            assert_text(&mut app, "page-title", title);
        }
    }
}

#[test]
fn skills_fixture_keeps_markdown_drafts_and_switches_read_only_builtins() {
    let mut app = preview(phone(), &[]);
    app.press("id:nav-settings").unwrap();
    open_capability_sets(&mut app);
    app.press("id:btn-pi-skill-0").unwrap();
    app.wait_for("id:field-pi-skill-markdown").unwrap();
    assert_eq!(app.screen().count("id:btn-pi-skill-save").unwrap(), 0);
    app.press("id:btn-pi-skill-toggle").unwrap();
    app.wait_for("text:Enable in this set").unwrap();
    app.press("id:btn-pi-skill-back").unwrap();

    app.press("id:btn-pi-skill-9").unwrap();
    assert_text(
        &mut app,
        "pi-skill-path",
        "/preview/configured/skills/notes/SKILL.md",
    );
    let field = "id:field-pi-skill-markdown";
    app.type_text(field, "Draft note").unwrap();
    let draft = app.screen().input_text(field).unwrap().unwrap().to_owned();
    assert!(draft.contains("Draft note"));
    // Another part and back: the skill's unsaved words are still there.
    app.back().unwrap();
    app.press("id:settings-part-who").unwrap();
    app.back().unwrap();
    app.press("id:settings-part-caps").unwrap();
    app.wait_for(field).unwrap();
    assert_eq!(
        app.screen().input_text(field).unwrap(),
        Some(draft.as_str())
    );
    app.press("id:btn-pi-skill-save").unwrap();
    app.press("id:btn-pi-skill-back").unwrap();
    app.press("id:btn-pi-skill-9").unwrap();
    app.wait_for(field).unwrap();
    assert_eq!(
        app.screen().input_text(field).unwrap(),
        Some(draft.as_str())
    );
}

/// A handoff's artifact opens from the Inbox: its row keeps the citation resolved while it
/// shows, so the press opens the artifact rather than only saying "looking up…" (T-2178).
#[test]
fn an_inbox_handoff_artifact_opens_the_artifact() {
    let mut app = preview(desktop(), &[("corral.destination", "inbox")]);
    app.wait_for("id:inbox-I-3").unwrap();
    app.press("id:inbox-I-3").unwrap();
    // The row names the artifact, so the report is told apart from what is attached with it.
    app.wait_for("text:/actions-menu-report\\.md/").unwrap();
    let cite = app
        .screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.clone())
        .find(|id| id.starts_with("cite-T-2:"))
        .expect("a citation row for the handoff's artifact");
    app.press(&format!("id:{cite}")).unwrap();
    app.wait_for("id:artifact-full").unwrap();
}
