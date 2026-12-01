use super::*;
use corral_protocol::app::{ACP_SETTINGS_V1, SESSION_ACP_V1};
use serde_json::json;

#[test]
fn submitting_code_sends_only_the_trusted_code_start_fields() {
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    let project = feed.projects.keys().next().unwrap().to_string();
    let mut state = Start::default();
    let mut ids = IdSupply::default();
    let filter = ProjectFilter::default();
    for action in [
        StartAction::OpenCode,
        StartAction::Project(project.clone()),
        StartAction::Name(" Check the docs ".into()),
        StartAction::Model(ModelPick::Model("provider/model".into())),
        StartAction::Effort(Some("low".into())),
    ] {
        assert!(state.act(action, &mut ids, &feed, &filter).is_empty());
    }
    let effects = state.act(StartAction::Submit, &mut ids, &feed, &filter);
    let [effect @ Effect::CodeStart { key, start }] = effects.as_slice() else {
        panic!("expected a Code start");
    };
    assert_eq!(
        start,
        &CodeStart {
            project: project.clone(),
            name: Some("Check the docs".into()),
            model: Some("provider/model".into()),
            effort: Some("low".into()),
            profile: None,
            harness_profile: None,
            acp_mode: None,
        }
    );
    crate::model::preview::effect(&mut feed, effect).unwrap();
    let reply = feed
        .operations
        .get(key.as_str())
        .unwrap()
        .decode::<AssistantRow>()
        .unwrap();
    let build = reply.build.unwrap();
    assert_eq!(build.mode, corral_protocol::build::BuildMode::Code);
    assert_eq!(build.worktree, build.repo_root);
    assert!(form(&state, &feed, &filter).unwrap().warning.is_some());
}

fn acp_feed() -> (Feed, String) {
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    let project = feed.projects.keys().next().unwrap().to_string();
    feed.capabilities
        .extend([SESSION_ACP_V1.into(), ACP_SETTINGS_V1.into()]);
    let settings = feed.settings.as_mut().unwrap();
    settings.config = json!({
        "harnesses": { "agy": { "acp_argv": ["agy", "acp", "--literal=$x"] } },
        "profiles": { "external": { "harness": "agy", "mode": "default", "model": "acp/only", "effort": "auto-effort" } },
        "build": { "profiles": { "external": { "model": "pi/model", "effort": "low" } } }
    }).as_object().unwrap().clone();
    (feed, project)
}

const OVERRIDES: [(acp::Field, &str, &str, &str); 3] = [
    (acp::Field::Mode, "mode", "default", "custom mode"),
    (acp::Field::Model, "model", "acp/only", "Opaque Model  "),
    (
        acp::Field::Effort,
        "thought_level",
        "auto-effort",
        "vendor:hard",
    ),
];

fn with_probe(feed: &mut Feed) {
    let options = OVERRIDES.map(|(_, category, current, alternative)| json!({
        "id": format!("agent.{category}"), "name": category, "category": category,
        "current_value": current,
        "values": [{"id": current, "name": "Default"}, {"id": alternative, "name": "Alternative"}]
    }));
    feed.settings.as_mut().unwrap().acp_probes = serde_json::from_value(json!([{
        "profile": "external", "probed_at": "2026-10-14T08:00:00Z",
        "outcome": { "status": "ok", "settings": {
            "requested": {"mode": "default", "model": "acp/only", "effort": "auto-effort"},
            "options": options
        }}
    }]))
    .unwrap();
}

fn picked(feed: &Feed, project: String, code: bool) -> Start {
    let mut state = Start {
        open: true,
        code,
        project: Some(project),
        ..Start::default()
    };
    act(
        &mut state,
        feed,
        StartAction::Harness(Some("external".into())),
    );
    state
}

fn act(state: &mut Start, feed: &Feed, action: StartAction) -> Vec<Effect> {
    state.act(
        action,
        &mut IdSupply::default(),
        feed,
        &ProjectFilter::default(),
    )
}

fn sheet(state: &Start, feed: &Feed) -> NewBuildForm {
    form(state, feed, &ProjectFilter::default()).unwrap()
}

#[test]
fn same_named_pi_and_acp_profiles_are_independent_and_acp_inherits_unprobed() {
    let (feed, project) = acp_feed();
    let mut pi = Start {
        open: true,
        project: Some(project),
        model: ModelPick::Profile("external".into()),
        effort: Some("low".into()),
        ..Start::default()
    };
    let shown = sheet(&pi, &feed);
    assert!(shown.profile.choices[0].selected);
    let models = shown.model.unwrap().choices;
    assert!(
        models
            .iter()
            .any(|row| row.selected && row.id == "seg-build-model-profile-external")
    );
    assert!(!models.iter().any(|row| row.label == "acp/only"));
    let mut external = pi.clone();
    let effects = act(&mut pi, &feed, StartAction::Submit);
    let [Effect::BuildStart { start, .. }] = effects.as_slice() else {
        panic!("expected a Pi build");
    };
    assert_eq!(start.profile.as_deref(), Some("external"));
    assert!(start.harness_profile.is_none() && start.acp_mode.is_none());
    act(
        &mut external,
        &feed,
        StartAction::Harness(Some("external".into())),
    );
    let shown = sheet(&external, &feed);
    assert!(shown.model.is_none() && shown.effort.is_none());
    let options = shown.acp.unwrap();
    assert!(
        options
            .argv
            .unwrap()
            .contains("[\"agy\",\"acp\",\"--literal=$x\"]")
    );
    assert!(options.fields[0].note.contains("default"));
    let effects = act(&mut external, &feed, StartAction::Submit);
    let [Effect::BuildStart { start, .. }] = effects.as_slice() else {
        panic!("expected an ACP build");
    };
    assert_eq!(start.harness_profile.as_deref(), Some("external"));
    assert!(!start.here);
    assert!(start.profile.is_none() && start.fallback.is_empty());
    assert!(start.acp_mode.is_none() && start.model.is_none() && start.effort.is_none());
}

#[test]
fn code_sends_exact_catalog_ids_and_warns_about_selected_checkout() {
    let (mut feed, project) = acp_feed();
    with_probe(&mut feed);
    let path = feed.projects[project.as_str()]
        .effective
        .as_ref()
        .unwrap()
        .path
        .display()
        .to_string();
    let mut state = picked(&feed, project.clone(), true);
    for (index, (_, _, _, id)) in OVERRIDES.into_iter().enumerate() {
        let model = sheet(&state, &feed).acp.unwrap();
        let row = model.fields[index]
            .choices
            .iter()
            .find(|row| row.label.contains(id))
            .unwrap();
        let Action::Start(action) = row.action.clone() else {
            panic!("expected a start choice");
        };
        assert!(act(&mut state, &feed, action).is_empty());
    }
    let shown = sheet(&state, &feed);
    assert!(shown.place.explain.contains(&path));
    assert!(shown.warning.unwrap().contains("permissions"));
    let options = shown.acp.unwrap();
    assert!(options.probe.contains("Last probe"));
    assert!(options.fields[0].note.contains("custom mode"));
    assert!(
        options.fields[0]
            .note
            .contains("Last probe reported: default")
    );
    let effects = act(&mut state, &feed, StartAction::Submit);
    let [Effect::CodeStart { start, .. }] = effects.as_slice() else {
        panic!("expected ACP Code");
    };
    assert_eq!(start.project, project);
    assert_eq!(start.harness_profile.as_deref(), Some("external"));
    assert_eq!(start.acp_mode.as_deref(), Some("custom mode"));
    assert_eq!(start.model.as_deref(), Some("Opaque Model  "));
    assert_eq!(start.effort.as_deref(), Some("vendor:hard"));
}

/// An older daemon reads a start without `harness_profile` as Pi, so the single `profile`
/// field goes only to one that advertises `build.profile.v1`.
#[test]
fn acp_code_sends_profile_only_to_a_capable_daemon() {
    let (mut feed, project) = acp_feed();
    let mut older = picked(&feed, project.clone(), true);
    let effects = act(&mut older, &feed, StartAction::Submit);
    let [Effect::CodeStart { start, .. }] = effects.as_slice() else {
        panic!("expected ACP Code");
    };
    assert_eq!(start.harness_profile.as_deref(), Some("external"));
    assert!(start.profile.is_none());
    feed.capabilities
        .insert(corral_protocol::build::BUILD_PROFILE_V1.into());
    let mut capable = picked(&feed, project, true);
    let effects = act(&mut capable, &feed, StartAction::Submit);
    let [Effect::CodeStart { start, .. }] = effects.as_slice() else {
        panic!("expected ACP Code");
    };
    assert_eq!(start.profile.as_deref(), Some("external"));
    assert!(start.harness_profile.is_none());
}

#[test]
fn a_build_in_the_checkout_warns_like_code() {
    let (feed, project) = acp_feed();
    let mut state = picked(&feed, project, false);
    state.place = Place::Worktree;
    assert!(sheet(&state, &feed).warning.is_none());
    state.place = Place::Checkout;
    assert!(sheet(&state, &feed).warning.is_some());
}

#[test]
fn stale_override_is_visible_and_refused_until_explicitly_cleared() {
    let (mut feed, project) = acp_feed();
    with_probe(&mut feed);
    let mut state = picked(&feed, project, false);
    act(
        &mut state,
        &feed,
        StartAction::AcpOption(acp::Field::Effort, Some("vendor:hard".into())),
    );
    feed.settings.as_mut().unwrap().acp_probes.clear();
    let shown = sheet(&state, &feed);
    let stale = &shown.acp.unwrap().fields[2].choices[1];
    assert!(stale.selected && stale.unavailable.is_some());
    assert_eq!(stale.label, "vendor:hard");
    assert!(shown.start.unavailable.is_some());
    assert!(act(&mut state, &feed, StartAction::Submit).is_empty());
    act(
        &mut state,
        &feed,
        StartAction::AcpOption(acp::Field::Effort, None),
    );
    assert!(!act(&mut state, &feed, StartAction::Submit).is_empty());
}

#[test]
fn explicit_acp_never_falls_back_if_capability_or_settings_change() {
    let (mut feed, project) = acp_feed();
    let mut state = picked(&feed, project.clone(), false);
    feed.capabilities.remove(SESSION_ACP_V1);
    let shown = sheet(&state, &feed);
    assert!(shown.profile.choices[1].selected && shown.profile.choices[1].unavailable.is_some());
    assert!(shown.start.unavailable.unwrap().contains(SESSION_ACP_V1));
    assert!(act(&mut state, &feed, StartAction::Submit).is_empty());
    feed.capabilities.insert(SESSION_ACP_V1.into());
    feed.settings
        .as_mut()
        .unwrap()
        .config
        .get_mut("harnesses")
        .unwrap()["agy"]["acp_argv"][0] = json!("replacement");
    let shown = sheet(&state, &feed);
    assert!(shown.profile.choices[1].selected && shown.start.unavailable.is_some());
    assert!(act(&mut state, &feed, StartAction::Submit).is_empty());
    // Even if the profile disappears before its button's action is handled, don't start Pi.
    feed.settings.as_mut().unwrap().config.remove("profiles");
    let mut raced = picked(&feed, project, false);
    let shown = sheet(&raced, &feed);
    assert!(shown.profile.choices[1].selected && shown.profile.choices[1].unavailable.is_some());
    assert!(act(&mut raced, &feed, StartAction::Submit).is_empty());
}
