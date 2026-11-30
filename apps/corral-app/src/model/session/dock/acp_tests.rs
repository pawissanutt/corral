use corral_protocol::app::ACP_WORKBENCH_V1;
use corral_protocol::detail::{CardKind, CardQuestion};
use corral_protocol::session_state::{Capability, SessionState};
use serde_json::json;

use crate::model::Id;
use crate::model::daemon::{Feed, Link, Operation};
use crate::model::effect::Effect;
use crate::model::session::questions_tests::{
    SESSION, answers, card, dock_of, feed_with, option, question,
};
use crate::model::session::{Action, DockAction, State};

const CARD: &str = "acp-question:g1:6f1c1e9e-7c0e-4d0b-9a57-2a6b1d0c4e11";

fn can(id: &str) -> Capability {
    Capability {
        id: id.into(),
        unavailable: None,
    }
}

/// An attended ACP build waiting on harness question `id` (`questions` shaped as given).
fn asking(id: &str, kind: CardKind, questions: Vec<CardQuestion>, workbench: bool) -> Feed {
    let mut feed = feed_with(
        card(id, kind, questions),
        SessionState {
            can: vec![can("acp_option"), can("questions"), can("cards")],
            ..Default::default()
        },
    );
    feed.link = Link::Up;
    if workbench {
        feed.capabilities.insert(ACP_WORKBENCH_V1.into());
    }
    feed.assistants.insert(
        SESSION.into(),
        serde_json::from_value(json!({
            "id": SESSION, "kind": "build", "title": "Test", "state": "waiting",
            "live_in": "daemon", "pending": 0, "rev": 1
        }))
        .unwrap(),
    );
    feed
}

fn choices(workbench: bool) -> Feed {
    asking(
        CARD,
        CardKind::Question,
        vec![question(vec![option("red"), option("blue")], false)],
        workbench,
    )
}

fn bring(state: &mut State, feed: &Feed, id: &str) {
    state.act(
        Action::Dock(DockAction::Bring {
            session: Id::from(SESSION),
            card: id.into(),
        }),
        feed,
    );
}

fn settled(feed: &mut Feed, effects: &[Effect], status: &str) {
    for effect in effects {
        if let Effect::SessionCardAnswer { key, .. } = effect {
            feed.operations.insert(
                key.clone(),
                Operation {
                    method: "session.card.answer".into(),
                    loading: false,
                    value: Some(json!({ "status": status })),
                    error: None,
                    refusal: None,
                },
            );
        }
    }
}

/// A harness question takes exactly one answer from this device: once sent, whatever came back,
/// Send and Decline never send another, so a lost reply cannot answer it twice.
#[test]
fn a_harness_question_is_answered_once_with_one_offered_choice() {
    let mut feed = choices(true);
    let mut state = State::default();
    bring(&mut state, &feed, CARD);
    let card = dock_of(&feed, &state).answer.unwrap();
    assert!(card.inert.is_none());
    assert!(card.decline.is_some());
    let pick = card.question.unwrap().options[1].action.clone().unwrap();
    state.act(pick, &feed);
    let send = dock_of(&feed, &state).answer.unwrap().send.unwrap();
    assert!(send.ready);
    let effects = state.act(send.action.clone(), &feed);
    let sent = answers(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].card, CARD);
    assert!(!sent[0].dismiss);
    assert_eq!(
        serde_json::to_value(&sent[0].answers).unwrap(),
        json!([{ "options": ["blue"] }])
    );

    settled(&mut feed, &effects, "missing");
    assert!(answers(&state.act(send.action, &feed)).is_empty());
    let decline = Action::Dock(DockAction::Dismiss {
        session: Id::from(SESSION),
        card: CARD.into(),
    });
    assert!(answers(&state.act(decline, &feed)).is_empty());
    let line = &dock_of(&feed, &state).questions.unwrap().items[0];
    assert!(line.action.is_none());
}

/// Dismiss on a harness question is its decline, sent once as `dismiss`; it never just closes
/// the card leaving the harness waiting for its timeout.
#[test]
fn dismissing_a_harness_question_declines_it_once() {
    let feed = asking(
        CARD,
        CardKind::Question,
        vec![question(Vec::new(), true)],
        true,
    );
    let mut state = State::default();
    bring(&mut state, &feed, CARD);
    let decline = dock_of(&feed, &state).answer.unwrap().decline.unwrap();
    let sent = answers(&state.act(decline.clone(), &feed));
    assert_eq!(sent.len(), 1);
    assert!(sent[0].dismiss);
    assert!(sent[0].answers.is_empty());
    assert!(answers(&state.act(decline, &feed)).is_empty());
}

/// A typed answer over the host's 1 KiB bound is never sent, nor cut short.
#[test]
fn an_overlong_typed_answer_is_not_sent() {
    let feed = asking(
        CARD,
        CardKind::Question,
        vec![question(Vec::new(), true)],
        true,
    );
    let mut state = State::default();
    bring(&mut state, &feed, CARD);
    let words = dock_of(&feed, &state)
        .answer
        .unwrap()
        .question
        .unwrap()
        .words
        .unwrap();
    state.act(words.with("x".repeat(1025)), &feed);
    let send = dock_of(&feed, &state).answer.unwrap().send.unwrap();
    assert!(!send.ready);
    assert!(answers(&state.act(send.action, &feed)).is_empty());
    let words = dock_of(&feed, &state)
        .answer
        .unwrap()
        .question
        .unwrap()
        .words
        .unwrap();
    state.act(words.with("teal".into()), &feed);
    let send = dock_of(&feed, &state).answer.unwrap().send.unwrap();
    let sent = answers(&state.act(send.action, &feed));
    assert_eq!(sent[0].answers[0].text.as_deref(), Some("teal"));
    assert!(sent[0].answers[0].options.is_empty());
}

/// A question the host's live state no longer briefs cannot be answered from a card body still
/// held from an earlier read.
#[test]
fn a_stale_harness_question_is_refused() {
    let mut feed = choices(true);
    let mut state = State::default();
    bring(&mut state, &feed, CARD);
    let pick = dock_of(&feed, &state)
        .answer
        .unwrap()
        .question
        .unwrap()
        .options[0]
        .action
        .clone()
        .unwrap();
    state.act(pick, &feed);
    let send = dock_of(&feed, &state).answer.unwrap().send.unwrap();
    let live = feed.live.get_mut(SESSION).unwrap();
    let mut briefed = live.state.clone().unwrap();
    briefed.cards.clear();
    live.replace_state(Some(Box::new(briefed)));
    assert!(answers(&state.act(send.action, &feed)).is_empty());
}

/// Without `acp.workbench.v1`, or for a card whose id does not name a harness question, an ACP
/// session's question stays unanswerable; a harness question never takes a permission answer.
#[test]
fn only_a_workbench_feed_answers_harness_questions_and_never_as_permissions() {
    let old = choices(false);
    let mut state = State::default();
    bring(&mut state, &old, CARD);
    let card = dock_of(&old, &state).answer.unwrap();
    assert!(card.inert.is_some());
    assert!(card.decline.is_none());
    assert!(
        dock_of(&old, &state).questions.unwrap().items[0]
            .action
            .is_none()
    );

    let unnamed = asking(
        "q-1",
        CardKind::Question,
        vec![question(vec![option("red")], false)],
        true,
    );
    assert!(
        dock_of(&unnamed, &State::default())
            .questions
            .unwrap()
            .items[0]
            .action
            .is_none()
    );

    let posing = asking(
        CARD,
        CardKind::Permission,
        vec![question(vec![option("allow_once"), option("deny")], false)],
        true,
    );
    let mut state = State::default();
    bring(&mut state, &posing, CARD);
    let allow = Action::Dock(DockAction::ChoosePermission {
        session: Id::from(SESSION),
        card: CARD.into(),
        option: "allow_once".into(),
    });
    assert!(answers(&state.act(allow, &posing)).is_empty());
}
