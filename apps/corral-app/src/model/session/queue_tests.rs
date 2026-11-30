use corral_protocol::session_host::{QueueWithdrawn, SESSION_QUEUE_WITHDRAW, WithdrawOutcome};
use corral_protocol::session_state::{InputOrigin, QueuedInput, SendPolicy, SessionState};

use super::transcript::LiveSession;
use super::{Action, DockAction, State};
use crate::model::Id;
use crate::model::daemon::{Feed, Operation};
use crate::model::effect::Effect;

/// Edit takes a queued input back to rework it: the whole text the host returns (not the
/// clipped line the queue lists) must land in the draft, above what the owner was typing.
#[test]
fn withdrawing_puts_the_text_back_in_the_draft() {
    let session = Id::from("B-k3x9");
    let mut feed = Feed::default();
    let mut live = LiveSession::default();
    live.replace_state(Some(Box::new(SessionState {
        queue: vec![QueuedInput {
            key: "app-1".into(),
            policy: SendPolicy::FollowUp,
            origin: InputOrigin::Owner,
            text: "also update the docs".into(),
            bytes: 300,
            to: None,
            actions: vec!["withdraw".into()],
        }],
        queue_total: 1,
        ..SessionState::default()
    })));
    feed.live.insert(session.clone(), live);
    let mut state = State::default();
    state.act(
        Action::Draft {
            session: session.clone(),
            text: "and the changelog".into(),
        },
        &feed,
    );

    let effects = state.act(
        Action::Dock(DockAction::Withdraw {
            session: session.clone(),
            key: "app-1".into(),
            edit: true,
        }),
        &feed,
    );
    let Some(Effect::SessionQueue { key, .. }) = effects.first() else {
        panic!("Edit sent no withdraw: {effects:?}");
    };
    let whole = "also update the docs, the README and every example under docs/";
    feed.operations.insert(
        key.clone(),
        Operation {
            method: SESSION_QUEUE_WITHDRAW.into(),
            loading: false,
            value: Some(
                serde_json::to_value(QueueWithdrawn {
                    outcome: WithdrawOutcome::Withdrawn,
                    turn: None,
                    text: Some(whole.into()),
                })
                .unwrap(),
            ),
            error: None,
            refusal: None,
        },
    );
    state.settle(&feed);

    let draft = &state.ui(session.as_str()).draft;
    assert!(draft.starts_with(whole), "draft: {draft}");
    assert!(draft.ends_with("and the changelog"), "draft: {draft}");
}

fn queued(key: &str) -> QueuedInput {
    QueuedInput {
        key: key.into(),
        policy: SendPolicy::FollowUp,
        origin: InputOrigin::Owner,
        text: format!("follow-up {key}"),
        bytes: 12,
        to: None,
        actions: vec!["withdraw".into()],
    }
}

/// Two queued rows under a docked card pushed the page's content out of sight: while a card
/// waits the queue is its one header line, and pressing it shows the rows.
#[test]
fn the_queue_folds_when_a_card_is_waiting() {
    use super::questions_tests::{SESSION, card, dock_of, feed_with, option, question};
    use corral_protocol::detail::CardKind;

    let waiting = SessionState {
        queue: vec![queued("app-1"), queued("app-2")],
        queue_total: 2,
        ..SessionState::default()
    };
    let child = card(
        "c-1",
        CardKind::ChildQuestion,
        vec![question(vec![option("yes")], false)],
    );
    let feed = feed_with(child, waiting.clone());
    let mut state = State::default();
    let shown = dock_of(&feed, &state).queue.expect("the queue shows");
    assert!(!shown.open);

    state.act(shown.toggle, &feed);
    assert!(dock_of(&feed, &state).queue.is_some_and(|queue| queue.open));

    // With no card waiting, a short queue shows its rows by itself.
    let mut quiet = Feed::default();
    let mut live = LiveSession::default();
    live.replace_state(Some(Box::new(waiting)));
    quiet.live.insert(Id::from(SESSION), live);
    assert!(
        dock_of(&quiet, &State::default())
            .queue
            .is_some_and(|queue| queue.open)
    );
}

/// An open ACP turn whose host takes no steer offered Steer as Enter on desktop and in a
/// terminal, which the host refused, so the owner had to find Queue. Queue is the one submit on
/// every form, Enter included, and Enter queues exactly once; with queuing refused, the host's
/// reason shows and nothing leaves.
#[test]
fn enter_queues_once_on_a_busy_acp_turn_without_steer() {
    use corral_protocol::session_state::Capability;

    use super::{Cx, Facts, SessionRole, Ui, composer};
    use crate::model::daemon::Link;
    use crate::model::effect::{Conn, Env};
    use crate::model::nav::Form;

    let id = Id::from("B-acp");
    let busy = |follow_up: Option<&str>| {
        let mut feed = Feed {
            link: Link::Up,
            ..Feed::default()
        };
        let mut live = LiveSession::default();
        let can = [
            ("acp_option", None),
            ("cancel", None),
            ("send", Some("a turn is open")),
            ("follow_up", follow_up),
        ];
        live.replace_state(Some(Box::new(SessionState {
            open: true,
            can: can
                .into_iter()
                .map(|(id, why)| Capability {
                    id: id.into(),
                    unavailable: why.map(str::to_owned),
                })
                .collect(),
            ..SessionState::default()
        })));
        feed.live.insert(id.clone(), live);
        feed
    };
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui {
        draft: "and the docs".into(),
        ..Ui::default()
    };
    let feed = busy(None);
    for form in [Form::Desktop, Form::Terminal, Form::Phone] {
        let env = Env {
            conn: Conn::Healthy,
            form,
        };
        let shown = composer(&Cx::new(&feed, &ui, &id, env, &facts)).expect("composes");
        assert_eq!(
            (shown.send.id, shown.send.policy, &shown.send.unavailable),
            ("btn-queue", SendPolicy::FollowUp, &None),
            "{form:?}"
        );
        assert!(shown.queue.is_none(), "{form:?}: one submit");
        if form != Form::Phone {
            assert!(shown.keys.contains(&("⏎", "queue")), "{form:?}");
        }
    }
    // Enter sends with the primary button's policy.
    let mut state = State::default();
    state.act(
        Action::Draft {
            session: id.clone(),
            text: ui.draft.clone(),
        },
        &feed,
    );
    let effects = state.act(
        Action::Send {
            session: id.clone(),
            text: ui.draft.clone(),
            policy: SendPolicy::FollowUp,
            attachments: Vec::new(),
            restore: None,
        },
        &feed,
    );
    let sends: Vec<SendPolicy> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SessionSend { send, .. } => Some(send.policy),
            _ => None,
        })
        .collect();
    assert_eq!(sends, [SendPolicy::FollowUp]);

    let full = busy(Some("the queue is full"));
    let env = Env {
        conn: Conn::Healthy,
        form: Form::Desktop,
    };
    let shown = composer(&Cx::new(&full, &ui, &id, env, &facts)).expect("composes");
    assert_eq!(shown.send.id, "btn-queue");
    assert_eq!(shown.send.unavailable.as_deref(), Some("the queue is full"));
}
