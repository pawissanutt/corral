//! A model chosen in a new Ask thread before its first message rides that send, and only that.
use corral_protocol::assistant::ASSISTANT_START_PROFILE_V1;
use corral_protocol::rows::SettingsSnapshot;
use corral_protocol::session_state::SendPolicy;
use serde_json::json;

use super::{Action, Cx, Facts, PickerAction, PickerKind, SessionRole, State, model_picker};
use crate::model::Id;
use crate::model::assistant::{QUICK, quick_id};
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::health::daemon_env;
use crate::model::nav::Form;

fn new_thread(capable: bool) -> Feed {
    let mut feed = Feed::default();
    feed.settings = Some(SettingsSnapshot {
        config: json!({
            "profiles": {
                "pi-sol": {"harness": "pi", "model": "openai/gpt-6.2-sol", "effort": "medium"},
                "pi-alt": {"harness": "pi", "model": "anthropic/claude-alt", "effort": "high"}
            }
        })
        .as_object()
        .unwrap()
        .clone(),
        ask_chat_profile: Some("pi-sol".into()),
        ..Default::default()
    });
    if capable {
        feed.capabilities.insert(ASSISTANT_START_PROFILE_V1.into());
    }
    feed
}

const FACTS: Facts = Facts {
    role: SessionRole::Assistant,
    task: None,
};

fn quick() -> Id {
    Id::from(QUICK)
}

fn pick(state: &mut State, feed: &Feed, profile: &str) -> Vec<Effect> {
    let action = PickerAction::Pick {
        session: quick(),
        model: profile.into(),
    };
    state.act(Action::Picker(action), feed)
}

/// The composer's model, effort and draft.
fn composer(state: &State, feed: &Feed) -> (Option<String>, Option<String>, String) {
    let id = quick();
    let env = daemon_env(feed, Form::Desktop);
    let cx = Cx::new(feed, state.ui(QUICK), &id, env, &FACTS);
    (cx.model(), cx.effort(), state.ui(QUICK).draft.clone())
}

/// The profile the send of `text` names; it goes out exactly once.
fn send(state: &mut State, feed: &Feed, text: &str) -> Option<String> {
    let send = Action::Send {
        session: quick(),
        text: text.into(),
        policy: SendPolicy::Steer,
        attachments: Vec::new(),
        restore: None,
    };
    match state.act(send, feed).as_slice() {
        [Effect::SessionSend { send, .. }] => send.profile.clone(),
        other => panic!("{text}: the message goes out once: {other:?}"),
    }
}

#[test]
fn a_profile_chosen_before_any_session_starts_nothing_and_rides_the_first_send() {
    let feed = new_thread(true);
    let mut state = State::default();
    state.ui_mut(&quick()).draft = "draft words".into();
    let open = PickerAction::Open {
        session: quick(),
        kind: PickerKind::Model,
    };
    assert_eq!(state.act(Action::Picker(open), &feed), Vec::new());
    let id = quick();
    let env = daemon_env(&feed, Form::Desktop);
    let cx = Cx::new(&feed, state.ui(QUICK), &id, env, &FACTS);
    let picker = model_picker(&cx).expect("the list opens");
    assert_eq!(picker.unavailable, None);
    let rows: Vec<_> = picker
        .rows
        .iter()
        .map(|row| (row.label.as_str(), row.action.is_some()))
        .collect();
    assert_eq!(rows, [("pi-alt", true), ("pi-sol", true)]);

    // Choosing, and revising the choice, sends nothing and keeps the draft.
    assert_eq!(pick(&mut state, &feed, "pi-sol"), Vec::new());
    assert_eq!(pick(&mut state, &feed, "pi-alt"), Vec::new());
    assert_eq!(
        composer(&state, &feed),
        (
            Some("anthropic/claude-alt".into()),
            Some("high".into()),
            "draft words".into()
        )
    );
    assert_eq!(send(&mut state, &feed, "first"), Some("pi-alt".into()));
    // A refused first send is retried on the same choice, never on the default.
    assert_eq!(send(&mut state, &feed, "again"), Some("pi-alt".into()));
}

#[test]
fn without_a_choice_the_default_applies_and_a_choice_is_never_dropped() {
    let feed = new_thread(true);
    let mut state = State::default();
    assert_eq!(composer(&state, &feed).1.as_deref(), Some("medium"));
    assert_eq!(send(&mut state, &feed, "first"), None);

    // A thread another device started meanwhile: the choice still rides the send, so corrald
    // refuses it rather than answering on that thread's profile.
    let sample = crate::model::preview::feed(0, String::new(), String::new(), None);
    let chat = Id::from(quick_id(&sample).expect("the sample has a quick chat"));
    let mut started = new_thread(true);
    let mut row = sample.assistants.get(&chat).unwrap().clone();
    row.state = corral_protocol::rows::AssistantState::Ready;
    row.wait = None;
    row.question_id = None;
    started.assistants.insert(chat, row);
    let mut state = State::default();
    state.ui_mut(&quick()).picker.start = Some("pi-alt".into());
    assert_eq!(send(&mut state, &started, "next"), Some("pi-alt".into()));

    // A daemon that would ignore the choice gets no send: the draft stays and the choice clears.
    let old = new_thread(false);
    let mut state = State::default();
    state.ui_mut(&quick()).draft = "kept".into();
    state.ui_mut(&quick()).picker.start = Some("pi-alt".into());
    assert_eq!(composer(&state, &old).1.as_deref(), Some("medium"));
    let refused = Action::Send {
        session: quick(),
        text: "kept".into(),
        policy: SendPolicy::Steer,
        attachments: Vec::new(),
        restore: None,
    };
    assert_eq!(state.act(refused, &old), Vec::new());
    assert_eq!(state.ui(QUICK).draft, "kept");
    assert_eq!(send(&mut state, &old, "then"), None);
}

#[test]
fn after_a_failed_first_launch_no_choice_means_the_default_and_a_choice_can_be_revised() {
    let mut feed = new_thread(true);
    let sample = crate::model::preview::feed(0, String::new(), String::new(), None);
    let chat = Id::from(quick_id(&sample).expect("the sample has a quick chat"));
    let mut row = sample.assistants.get(&chat).unwrap().clone();
    row.state = corral_protocol::rows::AssistantState::Cold;
    row.wait = None;
    row.question_id = None;
    row.model = None;
    row.effort = None;
    row.profile = Some("pi-alt".into());
    row.fresh = true;
    feed.assistants.insert(chat, row);
    let mut state = State::default();
    state.ui_mut(&quick()).draft = "kept draft".into();
    // A restarted app (or another device) holds no choice: the composer shows the configured
    // default, not the profile the failed launch held, and its send names none, so corrald
    // starts on the default.
    assert_eq!(
        composer(&state, &feed),
        (
            Some("openai/gpt-6.2-sol".into()),
            Some("medium".into()),
            "kept draft".into()
        )
    );
    assert_eq!(send(&mut state, &feed, "kept draft"), None);
    // The picker is still offered, so the owner can choose again and retry on that choice.
    let open = PickerAction::Open {
        session: quick(),
        kind: PickerKind::Model,
    };
    state.act(Action::Picker(open), &feed);
    let id = quick();
    let env = daemon_env(&feed, Form::Desktop);
    let cx = Cx::new(&feed, state.ui(QUICK), &id, env, &FACTS);
    let picker = model_picker(&cx).expect("the list opens");
    assert_eq!(picker.unavailable, None);
    assert_eq!(picker.rows.len(), 2);
    assert_eq!(pick(&mut state, &feed, "pi-alt"), Vec::new());
    assert_eq!(
        composer(&state, &feed).0.as_deref(),
        Some("anthropic/claude-alt")
    );
    assert_eq!(send(&mut state, &feed, "again"), Some("pi-alt".into()));
}
