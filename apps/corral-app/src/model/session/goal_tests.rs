//! The owner's `/goal`: one typed host action from the composer and the `/` menu, offered only on
//! the owner's Build and chat sessions, and the host's goal brief on the status line.

use corral_protocol::session_host::{SessionAction, SessionActionRequest};
use corral_protocol::session_state::{
    Capability, GoalBrief, GoalCompletion, GoalState, SendPolicy, SessionState,
};

use super::status::goal_tag;
use super::{Action, CommandAction, Cx, Facts, SessionRole, State, Ui, actions, slash};
use crate::model::Id;
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::health::daemon_env;
use crate::model::hue::Hue;
use crate::model::nav::Form;
use crate::model::session::transcript::LiveSession;

/// A build mid-turn whose host holds goals: goal commands still answer without a model call.
fn goal_build(id: &Id) -> Feed {
    let mut feed = Feed::default();
    let mut live = LiveSession::default();
    live.replace_state(Some(Box::new(SessionState {
        open: true,
        can: ["send", "goal"]
            .into_iter()
            .map(|id| Capability {
                id: id.into(),
                unavailable: None,
            })
            .collect(),
        ..SessionState::default()
    })));
    feed.live.insert(id.clone(), live);
    feed
}

/// `/goal …` typed with the menu closed would reach the model as chat text; it is the host's
/// typed goal action, with the words after `/goal` as its command.
#[test]
fn typed_goal_is_the_host_goal_action_not_a_message() {
    let id = Id::from("B-k3x9");
    let feed = goal_build(&id);
    let mut state = State::default();
    for (draft, command) in [("/goal pause", "pause"), ("/goal", "")] {
        state.act(
            Action::Draft {
                session: id.clone(),
                text: draft.into(),
            },
            &feed,
        );
        let effects = state.act(
            Action::Send {
                session: id.clone(),
                text: draft.into(),
                policy: SendPolicy::Steer,
                attachments: vec![],
                restore: None,
            },
            &feed,
        );
        assert!(
            matches!(effects.as_slice(), [Effect::SessionAction {
                request: SessionActionRequest { action: SessionAction::Goal { command: sent }, .. }, ..
            }] if sent == command),
            "{draft} → {effects:?}"
        );
        assert!(state.ui(&id).draft.is_empty());
        assert!(state.ui(&id).echoes.is_empty());
    }
}

/// Without the host's `goal` capability the text is not claimed as a goal action.
#[test]
fn typed_goal_without_the_capability_is_not_a_goal_action() {
    let id = Id::from("B-k3x9");
    let mut feed = goal_build(&id);
    let live = feed.live.get_mut(&id).expect("the host is live");
    live.state
        .as_mut()
        .expect("state")
        .can
        .retain(|can| can.id != "goal");
    let mut state = State::default();
    let effects = state.act(
        Action::Send {
            session: id.clone(),
            text: "/goal pause".into(),
            policy: SendPolicy::Steer,
            attachments: vec![],
            restore: None,
        },
        &feed,
    );
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::SessionAction {
            request: SessionActionRequest {
                action: SessionAction::Goal { .. },
                ..
            },
            ..
        }
    )));
}

/// The `/` menu's Goal row carries the typed words to the same action, mid-turn.
#[test]
fn the_slash_menu_goal_row_sends_its_words() {
    let id = Id::from("B-k3x9");
    let feed = goal_build(&id);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui {
        draft: "/goal set pause the export".into(),
        ..Ui::default()
    };
    let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
    let menu = slash(&cx, &actions(&cx)).expect("`/goal` opens the menu");
    let row = menu
        .rows
        .iter()
        .find(|row| row.command == "/goal")
        .expect("the menu lists Goal");
    assert!(
        row.unavailable.is_none(),
        "status and pause stay available mid-turn"
    );
    assert!(row.run.iter().any(|action| matches!(action,
        Action::Command(CommandAction::Host { action: SessionAction::Goal { command }, .. })
            if command == "set pause the export")));

    let child = Ui {
        to: Some("reader".into()),
        ..ui
    };
    let cx = Cx::new(&feed, &child, &id, daemon_env(&feed, Form::Desktop), &facts);
    assert!(
        !slash(&cx, &actions(&cx))
            .is_some_and(|menu| menu.rows.iter().any(|row| row.command == "/goal"))
    );
}

/// A worker's, reviewer's or Code run never offers a goal, whatever its host declares.
#[test]
fn only_owner_build_and_chat_sessions_offer_a_goal() {
    let id = Id::from("B-k3x9");
    let feed = goal_build(&id);
    for (role, offered) in [
        (SessionRole::Build, true),
        (SessionRole::Assistant, true),
        (SessionRole::Worker, false),
        (SessionRole::Reviewer, false),
        (SessionRole::Code, false),
    ] {
        let facts = Facts {
            role: role.clone(),
            task: None,
        };
        let ui = Ui::default();
        let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
        assert_eq!(
            actions(&cx).rows().any(|row| row.id == "act-goal"),
            offered,
            "{role:?}"
        );
    }
}

/// The status line shows the host's goal brief as reported, and nothing without one.
#[test]
fn the_status_line_shows_the_reported_goal() {
    let mut state = SessionState::default();
    assert_eq!(goal_tag(&state), None);
    state.goal = Some(GoalBrief {
        state: GoalState::Paused,
        objective: "Fix the export regression".into(),
        reason: Some("no new evidence twice".into()),
        completion: None,
        attempts: 3,
        limit: 8,
    });
    let tag = goal_tag(&state).expect("a goal shows");
    assert_eq!(tag.text, "Goal paused · no new evidence twice · 3/8 turns");
    assert_eq!(tag.objective, "Fix the export regression");
    assert_eq!(tag.hue, Hue::Held);
    let goal = state.goal.as_mut().expect("goal");
    goal.state = GoalState::Met;
    goal.completion = Some(GoalCompletion::OwnerAccepted);
    assert_eq!(
        goal_tag(&state).expect("met").text,
        "Goal met · owner accepted"
    );
}
