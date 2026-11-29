use super::*;

// These profiles only name an existing harness; none of these tests launch it.
const PROFILES: &str = r#"
[defaults]
profile = 'pi-opus'
[profiles.pi-opus]
harness = 'pi'
[profiles.pi-sonnet]
harness = 'pi'
"#;

const MENU: &str = r#"
[routing_labels.general]
description = 'General work'
[routing_labels.ui]
description = 'Interface work'
aliases = ['UI', 'frontend']
"#;

const REPRO_RULES: &str = r#"
[[routing]]
label = 'ui'
size = ['s']
difficulty = ['routine']
profile = 'pi-sonnet'
[[routing]]
label = 'ui'
size = ['s']
profile = 'pi-opus'
"#;

fn build_config(rules: &str, menu: &str) -> Config {
    Config::parse(&format!("{rules}\n{PROFILES}\n{menu}")).unwrap()
}

fn task(tags: &[&str]) -> Task {
    Task {
        id: "T-2167".into(),
        title: "Tighten Corral App transcript spacing and wrap long owner questions".into(),
        size: Some("s".into()),
        tags: tags.iter().map(|tag| (*tag).into()).collect(),
        ..Task::default()
    }
}

fn blocked(config: &Config, task: &Task, flag: Option<&str>, actionable: bool) {
    let error = match config.resolve_worker_route(task, flag) {
        Ok(_) => panic!("expected routing refusal"),
        Err(error) => error,
    };
    let refusal = crate::as_refusal(&error).expect("routing failure must be a Refusal");
    assert!(!refusal.reason.trim().is_empty());
    if actionable {
        assert!(!refusal.next.is_empty(), "refusal must offer a next action");
    }
}

#[test]
fn repro_specialist_difficulty_and_unrelated_tags() {
    let config = build_config(REPRO_RULES, MENU);
    let mut task = task(&["ui", "bug", "accessibility"]);
    for (difficulty, profile, index) in [
        (Some(TaskDifficulty::Standard), "pi-opus", 1),
        (Some(TaskDifficulty::Routine), "pi-sonnet", 0),
        (None, "pi-opus", 1),
    ] {
        task.difficulty = difficulty;
        let route = config.resolve_worker_route(&task, None).unwrap();
        assert_eq!(route.profile, profile);
        assert_eq!(route.label.as_deref(), Some("ui"));
        assert!(matches!(route.reason, RouteReason::Rule { index: i } if i == index));
    }
}

#[test]
fn aliases_are_exact_and_same_category_counts_only_once() {
    let config = build_config(REPRO_RULES, MENU);
    let route = config
        .resolve_worker_route(&task(&["ui", "UI", "frontend", "bug"]), None)
        .unwrap();
    assert_eq!(route.label.as_deref(), Some("ui"));
    assert_eq!(route.profile, "pi-opus");
    assert!(matches!(route.reason, RouteReason::Rule { index: 1 }));

    // Mixed case not in the menu is unrelated, rather than an implicit alias.
    let error = config
        .resolve_worker_route(&task(&["Ui", "bug"]), None)
        .unwrap_err();
    let refusal = crate::as_refusal(&error).unwrap();
    assert!(refusal.reason.contains("general") && refusal.reason.contains("ui"));
    assert_eq!(refusal.next.len(), 2);
    for (next, label) in refusal.next.iter().zip(["general", "ui"]) {
        let Op::Edit { edit, .. } = &next.op else {
            panic!("expected a routing tag edit");
        };
        assert_eq!(edit.tags.as_deref().unwrap(), ["Ui", "bug", label]);
    }
}

#[test]
fn general_and_unscoped_rules_share_config_order() {
    let rules = r#"
[[routing]]
label = 'general'
size = ['s']
profile = 'pi-sonnet'
[[routing]]
size = ['s']
profile = 'pi-opus'
"#;
    let config = build_config(rules, MENU);
    for tags in [&["general"][..], &["general", "bug"]] {
        let route = config.resolve_worker_route(&task(tags), None).unwrap();
        assert_eq!(route.label.as_deref(), Some("general"));
        assert_eq!(route.profile, "pi-sonnet");
        assert!(matches!(route.reason, RouteReason::Rule { index: 0 }));
    }
    let reversed = build_config(
        r#"
[[routing]]
size = ['s']
profile = 'pi-opus'
[[routing]]
label = 'general'
size = ['s']
profile = 'pi-sonnet'
"#,
        MENU,
    );
    let route = reversed
        .resolve_worker_route(&task(&["general"]), None)
        .unwrap();
    assert_eq!(route.profile, "pi-opus");
    assert!(matches!(route.reason, RouteReason::Rule { index: 0 }));
}

#[test]
fn conflicts_and_unmatched_specialist_are_actionable_and_fail_closed() {
    let rules = r#"
[[routing]]
size = ['s']
profile = 'pi-sonnet'
[[routing]]
label = 'ui'
size = ['l']
profile = 'pi-opus'
"#;
    let menu = format!("{MENU}\n[routing_labels.infra]\ndescription = 'Infrastructure'\n");
    let config = build_config(rules, &menu);
    blocked(&config, &task(&["ui"]), None, true); // no unscoped or default fallback
    blocked(&config, &task(&["general", "ui"]), None, true);
    blocked(&config, &task(&["UI", "infra"]), None, true);
}

#[test]
fn overrides_precede_policy_but_unknown_override_never_falls_back() {
    let config = build_config(REPRO_RULES, MENU);
    let mut task = task(&["general", "ui"]);
    task.profile = Some("pi-sonnet".into());
    let route = config.resolve_worker_route(&task, Some("pi-opus")).unwrap();
    assert_eq!(route.profile, "pi-opus");
    assert!(matches!(route.reason, RouteReason::DispatchOverride));
    let route = config.resolve_worker_route(&task, None).unwrap();
    assert_eq!(route.profile, "pi-sonnet");
    assert!(matches!(route.reason, RouteReason::SavedOverride));
    blocked(&config, &task, Some("missing"), false);
    task.profile = Some("missing".into());
    blocked(&config, &task, None, false);
}

#[test]
fn selected_unknown_rule_profile_refuses_instead_of_trying_next_rule() {
    let rules = r#"
[[routing]]
label = 'ui'
profile = 'missing'
[[routing]]
label = 'ui'
profile = 'pi-opus'
"#;
    let text = format!("{rules}\n{PROFILES}\n{MENU}");
    let dir = tempfile::tempdir().unwrap();
    assert!(Config::check(dir.path(), &text).is_err());
    let path = dir.path().join("corral.toml");
    std::fs::write(&path, &text).unwrap();
    let config = Config::load(&path).unwrap();
    blocked(&config, &task(&["ui"]), None, false);
}

#[test]
fn routing_filters_are_anded_and_first_matching_rule_wins() {
    let rules = r#"
[[routing]]
label = 'ui'
size = ['s']
difficulty = ['routine']
project = 'app'
kind = ['feature']
title_regex = 'transcript'
profile = 'pi-sonnet'
[[routing]]
label = 'ui'
profile = 'pi-opus'
"#;
    let projects = "[projects.app]\npath = '.'\n";
    let config = build_config(&format!("{rules}\n{projects}"), MENU);
    let mut good = task(&["ui"]);
    good.project = Some("app".into());
    good.kind = Some("feature".into());
    good.difficulty = Some(TaskDifficulty::Routine);
    let route = config.resolve_worker_route(&good, None).unwrap();
    assert_eq!(route.profile, "pi-sonnet");
    assert!(matches!(route.reason, RouteReason::Rule { index: 0 }));
    let mut cases = Vec::new();
    let mut t = good.clone();
    t.size = Some("l".into());
    cases.push(t);
    let mut t = good.clone();
    t.difficulty = Some(TaskDifficulty::Standard);
    cases.push(t);
    let mut t = good.clone();
    t.project = None;
    cases.push(t);
    let mut t = good.clone();
    t.kind = None;
    cases.push(t);
    let mut t = good.clone();
    t.title = "Unrelated".into();
    cases.push(t);
    for task in cases {
        let route = config.resolve_worker_route(&task, None).unwrap();
        assert_eq!(route.profile, "pi-opus");
        assert!(matches!(route.reason, RouteReason::Rule { index: 1 }));
    }
}

#[test]
fn project_and_workspace_defaults_apply_to_general() {
    let text = format!("{PROFILES}\n[projects.app]\npath = '.'\nprofile = 'pi-sonnet'\n{MENU}");
    let config = Config::parse(&text).unwrap();
    let mut task = task(&["general"]);
    task.project = Some("app".into());
    let route = config.resolve_worker_route(&task, None).unwrap();
    assert_eq!(route.profile, "pi-sonnet");
    assert_eq!(route.label.as_deref(), Some("general"));
    assert!(matches!(route.reason, RouteReason::ProjectDefault));
    task.project = None;
    let route = config.resolve_worker_route(&task, None).unwrap();
    assert_eq!(route.profile, "pi-opus");
    assert!(matches!(route.reason, RouteReason::WorkspaceDefault));
}

#[test]
fn another_workspace_defines_its_own_categories() {
    let rules = "[[routing]]\nlabel = 'infra'\nprofile = 'pi-sonnet'\n";
    let menu = "[routing_labels.general]\ndescription = 'General'\n[routing_labels.infra]\ndescription = 'Infrastructure'\n";
    let config = build_config(rules, menu);
    let route = config
        .resolve_worker_route(&task(&["infra", "ui"]), None)
        .unwrap();
    assert_eq!(route.label.as_deref(), Some("infra"));
    assert_eq!(route.profile, "pi-sonnet");
    blocked(&config, &task(&["ui"]), None, true);
}

#[test]
fn legacy_rules_and_defaults_ignore_tags() {
    let rules = "[[routing]]\nsize = ['s']\nprofile = 'pi-sonnet'\n";
    let config = build_config(rules, "");
    let mut task = task(&["ui", "general"]);
    let route = config.resolve_worker_route(&task, None).unwrap();
    assert_eq!(route.profile, "pi-sonnet");
    assert_eq!(route.label, None);
    assert!(matches!(route.reason, RouteReason::Rule { index: 0 }));
    task.size = Some("l".into());
    let route = config.resolve_worker_route(&task, None).unwrap();
    assert_eq!(route.profile, "pi-opus");
    assert_eq!(route.label, None);
    assert!(matches!(route.reason, RouteReason::WorkspaceDefault));
}

#[test]
fn invalid_menus_and_noncanonical_selectors_fail_check_and_load() {
    let cases = [
        // Opt-in requires general.
        ("", "[routing_labels.ui]\ndescription = 'UI'\n"),
        // The same tag cannot identify two categories.
        (
            "",
            "[routing_labels.general]\ndescription = 'General'\naliases = ['shared']\n[routing_labels.ui]\ndescription = 'UI'\naliases = ['shared']\n",
        ),
        // Aliases and unknown labels are not canonical rule selectors.
        ("[[routing]]\nlabel = 'UI'\nprofile = 'pi-opus'\n", MENU),
        ("[[routing]]\nlabel = 'infra'\nprofile = 'pi-opus'\n", MENU),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    for (rules, menu) in cases {
        let text = format!("{rules}\n{PROFILES}\n{menu}");
        assert!(Config::check(dir.path(), &text).is_err(), "{text}");
        std::fs::write(&path, &text).unwrap();
        assert!(Config::load(&path).is_err(), "{text}");
    }
}

#[test]
fn draft_preview_matches_the_filed_task_and_reads_back_the_menu() {
    let config = build_config(REPRO_RULES, MENU);
    let mut filed = task(&["UI", "bug"]);
    filed.difficulty = Some(TaskDifficulty::Standard);
    let draft = RouteDraft {
        title: filed.title.clone(),
        size: filed.size.clone(),
        difficulty: filed.difficulty,
        tags: filed.tags.clone(),
        ..RouteDraft::default()
    };
    let readback = config.route_readback(Some(&draft));
    assert_eq!(readback.route, Some(config.worker_route_preview(&filed)));
    assert!(matches!(
        readback.route,
        Some(WorkerRoutePreview::Resolved { ref profile, label: Some(ref label), .. })
            if profile == "pi-opus" && label == "ui"
    ));
    let labels = readback.labels.unwrap();
    assert_eq!(labels[1].label, "ui");
    assert_eq!(labels[1].aliases, ["UI", "frontend"]);
    assert!(build_config(REPRO_RULES, "").routing_menu().is_none());
}

/// Readback carries profile names and menu entries whole; sizes no bounded reply can carry were
/// accepted and then broke the preview or were shown shortened, so config refuses them.
#[test]
fn config_refuses_identifiers_too_large_to_read_back_whole() {
    let long = "p".repeat(PROFILE_NAME_BYTES + 1);
    let problems = Config::parse(&format!(
        "[profiles.{long}]\nharness = 'pi'\n{MENU}\n[routing_labels.big]\ndescription = '{}'\n",
        "d".repeat(ROUTING_ENTRY_BYTES)
    ))
    .unwrap()
    .validate(std::path::Path::new("."));
    let said = |key: &str| {
        problems
            .iter()
            .any(|problem| format!("{problem}").contains(key))
    };
    assert!(
        said("profiles.p") && said("routing_labels.big"),
        "{problems:?}"
    );
    let fits = build_config(REPRO_RULES, MENU).validate(std::path::Path::new("."));
    assert!(
        fits.iter()
            .all(|problem| !format!("{problem}").contains("bytes"))
    );
}
