use corral_protocol::acp::{AcpProbeOutcome, AcpSessionSettings};
use corral_protocol::app::SETTINGS_V1;
use corral_protocol::rows::SettingsSnapshot;

use super::*;
use crate::model::daemon::Operation;
use crate::model::effect::Effect;
use crate::model::settings::{document::ListEdit, editor::Edit};

const ORIGINAL: &str = "# owner note\n[defaults]\nprofile = 'pi'\n[projects.app]\npath = 'app'\n";
const CONFIGURED: &str =
    "[harnesses.agy]\nacp_argv = ['agy', 'acp', '--sandbox']\n[profiles.agy]\nharness = 'agy'\n";

fn loaded(toml: &str) -> State {
    State {
        config: Editor {
            saved: Some(toml.into()),
            draft: toml.into(),
            revision: Some("original".into()),
            ..Editor::default()
        },
        ..State::default()
    }
}

fn live() -> Feed {
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    feed.capabilities
        .extend([SETTINGS_V1.into(), ACP_SETTINGS_V1.into()]);
    feed.settings = Some(SettingsSnapshot {
        revision: Some("original".into()),
        ..SettingsSnapshot::default()
    });
    assert!(feed.ready());
    feed
}

#[test]
fn acp_presets_are_independent_draft_edits_not_default_changes() {
    let mut state = loaded(ORIGINAL);
    let feed = Feed::default();
    state.add_acp_preset(Preset::AgyAuto, &feed);
    let doc = document::parse(&state.config.draft).unwrap();
    assert!(!is_acp(&doc, "agy"));
    assert!(is_acp(&doc, "agy-auto"));
    assert_eq!(state.config.saved.as_deref(), Some(ORIGINAL));
    assert!(state.config.dirty());
    assert!(state.config.chosen.is_empty());
    for preset in [Preset::Agy, Preset::OpenCode] {
        state.add_acp_preset(preset, &feed);
    }
    let doc = document::parse(&state.config.draft).unwrap();
    assert!(state.config.draft.starts_with(ORIGINAL));
    assert_eq!(
        document::names(&doc, "profiles"),
        ["agy-auto", "agy", "opencode"]
    );
    assert_eq!(
        document::lines(document::get(
            &doc,
            &Path::entry("harnesses", "agy", "acp_argv")
        )),
        ["agy", "acp", "--sandbox"]
    );
    assert_eq!(
        document::lines(document::get(
            &doc,
            &Path::entry("harnesses", "opencode", "acp_argv")
        )),
        ["opencode", "acp"]
    );
    let mode = |name| {
        document::get(&doc, &Path::entry("profiles", name, "acp_mode")).and_then(Item::as_str)
    };
    assert_eq!(mode("agy-auto"), Some("auto"));
    assert_eq!(mode("agy"), None);
    assert_eq!(mode("opencode"), None);
    state.discard_config();
    assert_eq!(state.config.draft, ORIGINAL);
}

#[test]
fn acp_preset_refuses_to_replace_existing_harness_or_activate_routing() {
    for file in [
        "[harnesses.agy]\ncommand = 'something else'\n",
        "[profiles.agy-auto]\nharness = 'pi'\n",
        "[profiles.existing]\nharness = 'agy'\n",
        "[[routing]]\nprofile = 'agy-auto'\n",
        "[defaults]\nprofile = 'agy-auto'\n",
    ] {
        let mut state = loaded(file);
        state.add_acp_preset(Preset::AgyAuto, &Feed::default());
        assert_eq!(state.config.draft, file);
        assert!(state.config.problem.is_some());
    }
}

#[test]
fn acp_argv_and_option_ids_are_literal_and_save_uses_the_draft_base_revision() {
    let mut state = loaded(CONFIGURED);
    let feed = live();
    let path = Path::entry("harnesses", "agy", "acp_argv");
    let literal = "two words; $HOME {task}";
    state.edit_config(Edit::List(path.clone(), ListEdit::Add));
    state.edit_config(Edit::List(path.clone(), ListEdit::Set(3, literal.into())));
    state.edit_config(Edit::List(path.clone(), ListEdit::Add));
    let id = "vendor opaque: ID  ";
    let model = Path::entry("profiles", "agy", "model");
    state.edit_config(Edit::Text(model.clone(), id.into()));
    let [
        Effect::Config {
            key,
            put: Some(text),
        },
    ] = &*state.save_config()
    else {
        panic!("save should emit exactly one config.put");
    };
    let mut external = feed;
    external.settings.as_mut().unwrap().revision = Some("elsewhere".into());
    assert!(state.config.changed_elsewhere(&external));
    assert_eq!(state.config.save_revision(key), Some("original"));
    let doc = document::parse(text).unwrap();
    assert_eq!(
        document::lines(document::get(&doc, &path)),
        ["agy", "acp", "--sandbox", literal, ""]
    );
    assert_eq!(document::get(&doc, &model).and_then(Item::as_str), Some(id));
}

#[test]
fn acp_probe_gates_on_explicit_saved_matching_profile_and_live_capability() {
    let mut feed = live();
    let mut state = loaded(CONFIGURED);
    assert!(state.begin_acp_probe(&feed, "pi", false).is_none());
    assert!(state.begin_acp_probe(&feed, "agy", true).is_none());
    feed.capabilities.remove(ACP_SETTINGS_V1);
    assert!(state.begin_acp_probe(&feed, "agy", false).is_none());
    feed.capabilities.insert(ACP_SETTINGS_V1.into());
    let mode = Path::entry("profiles", "agy", "acp_mode");
    state.edit_config(Edit::Text(mode, "auto".into()));
    assert!(state.begin_acp_probe(&feed, "agy", false).is_none());
    state.discard_config();
    let argv = Path::entry("harnesses", "agy", "acp_argv");
    state.edit_config(Edit::List(argv, ListEdit::Set(0, "different".into())));
    assert!(state.begin_acp_probe(&feed, "agy", false).is_none());
    state.discard_config();
    feed.settings.as_mut().unwrap().revision = Some("elsewhere".into());
    assert!(state.begin_acp_probe(&feed, "agy", false).is_none());
    feed.settings.as_mut().unwrap().revision = Some("original".into());
    state.edit_config(Edit::Typed(
        Path::of(&["limits", "running"]),
        super::super::editor::Typed::Number,
        "5".into(),
    ));
    assert_eq!(
        state
            .begin_acp_probe(&feed, "agy", false)
            .unwrap()
            .1
            .profile,
        "agy"
    );
    assert!(state.begin_acp_probe(&feed, "agy", false).is_none());
}

#[test]
fn acp_probe_reply_belongs_only_to_the_requested_saved_revision() {
    let mut feed = live();
    let mut state = loaded(CONFIGURED);
    let (key, _) = state.begin_acp_probe(&feed, "agy", false).unwrap();
    let probe = AcpProbe {
        profile: "agy".into(),
        probed_at: "2026-01-02T03:04:05Z".into(),
        outcome: AcpProbeOutcome::Ok {
            settings: AcpSessionSettings::default(),
        },
    };
    feed.operations.insert(
        key,
        Operation {
            method: corral_protocol::acp::HARNESS_ACP_PROBE.into(),
            loading: false,
            value: Some(serde_json::to_value(&probe).unwrap()),
            error: None,
            refusal: None,
        },
    );
    state.acp_probe.settle(&feed);
    assert_eq!(
        state
            .acp_probe
            .observe(&state.config, &feed, "agy", false)
            .last,
        Some(probe.clone())
    );
    state.config.revision = Some("elsewhere".into());
    feed.settings.as_mut().unwrap().revision = Some("elsewhere".into());
    assert!(
        state
            .acp_probe
            .observe(&state.config, &feed, "agy", false)
            .last
            .is_none()
    );
    // The new daemon snapshot may retain the old observation if the effective profile matched.
    feed.settings
        .as_mut()
        .unwrap()
        .acp_probes
        .push(probe.clone());
    assert_eq!(
        state
            .acp_probe
            .observe(&state.config, &feed, "agy", false)
            .last,
        Some(probe)
    );
}
