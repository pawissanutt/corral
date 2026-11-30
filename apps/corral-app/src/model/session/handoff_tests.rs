use corral_protocol::rows::{
    AssistantKind, AssistantLocation, AssistantRow, AssistantState, BuildFacts,
};
use corral_protocol::session_state::{Capability, SessionState};

use super::State;
use super::find_tests::{message, prose, thinking, tool};
use super::handoff::{MAX_BYTES, Origin, handoff, origin_for, recovery_for};
use super::transcript::{LiveSession, MessageItem, MessageKind, More, Picture, Transcript};
use crate::model::Id;
use crate::model::commands;
use crate::model::daemon::Feed;

fn origin() -> Origin {
    Origin {
        session: "B-4".into(),
        branch: Some("build/auth".into()),
        base: Some("main".into()),
    }
}

/// The handoff keeps the newest messages that fit, back in the order they were written, says
/// it was truncated, and never carries thinking, tool rows or attachments.
#[test]
fn handoff_keeps_the_newest_messages_in_order_and_says_it_was_truncated() {
    let big = "x".repeat(6 * 1024);
    let mut messages = vec![message(
        "m0",
        MessageKind::Bubble,
        vec![prose("OLDEST request that cannot fit")],
    )];
    for n in 1..=4 {
        messages.push(message(
            &format!("m{n}"),
            if n % 2 == 0 {
                MessageKind::Agent
            } else {
                MessageKind::Bubble
            },
            vec![
                thinking("SECRET reasoning"),
                tool("SECRET-TOOL cargo test"),
                MessageItem::Picture(Picture {
                    label: "SECRET.png".into(),
                    uri: None,
                    note: None,
                    more: More::Whole,
                    action: None,
                }),
                prose(&format!("MSG{n} {big}")),
            ],
        ));
    }
    let shown = handoff(&Transcript::of_messages(messages), &origin());
    assert!(shown.text.len() <= MAX_BYTES);
    assert!(shown.copyable && shown.truncated);
    assert!(
        shown.text.contains("B-4")
            && shown.text.contains("build/auth")
            && shown.text.contains("main")
    );
    assert!(shown.text.contains("Truncated"));
    assert!(
        !shown.text.contains("SECRET"),
        "no thinking, tools or attachments"
    );
    assert!(
        !shown.text.contains("OLDEST"),
        "older messages give way to newer ones"
    );
    let at = |what: &str| shown.text.find(what);
    assert!(at("MSG4").is_some() && at("MSG3").is_some());
    assert!(at("MSG3") < at("MSG4"), "shown in the order written");
}

/// A conversation with no owner or agent words offers nothing to copy.
#[test]
fn handoff_without_conversation_text_disables_copy() {
    let quiet = Transcript::of_messages(vec![
        message("q", MessageKind::Quiet, vec![prose("model → opus")]),
        message(
            "a",
            MessageKind::Agent,
            vec![thinking("only thinking"), tool("ls")],
        ),
    ]);
    let shown = handoff(&quiet, &origin());
    assert!(!shown.copyable && shown.text.is_empty() && shown.empty.is_some());
    let whole = handoff(
        &Transcript::of_messages(vec![message("m", MessageKind::Bubble, vec![prose("hi")])]),
        &origin(),
    );
    assert!(whole.copyable && !whole.truncated && !whole.text.contains("Truncated"));
}

fn acp_feed(id: &str, state: SessionState, assistant_state: AssistantState) -> Feed {
    let mut feed = Feed::default();
    let build: BuildFacts = serde_json::from_value(serde_json::json!({
        "harness": "acp", "name": "auth", "worktree": "/tree", "repo_root": "/repo",
        "branch": "build/auth", "base": "main", "here": false,
        "children": {"live": 0, "waiting": 0, "total": 0}
    }))
    .expect("build facts");
    let row = AssistantRow {
        id: id.into(),
        kind: AssistantKind::Build,
        title: "auth".into(),
        state: assistant_state,
        live_in: AssistantLocation::Daemon,
        profile: None,
        connection: None,
        focus: None,
        pending: 0,
        turn: None,
        cost_usd: None,
        cost_basis: None,
        wait: None,
        question_id: None,
        rev: 1,
        model: None,
        effort: None,
        created: None,
        updated: None,
        build: Some(build),
        fresh: false,
    };
    feed.assistants.insert(Id::from(id), row);
    let mut live = LiveSession::default();
    live.replace_state(Some(Box::new(state)));
    feed.live.insert(Id::from(id), live);
    feed
}

/// A stopped ACP host offers the retained transcript, Copy handoff and New build, and no run
/// control acts on the lost session; a running one offers no recovery.
#[test]
fn lost_acp_host_offers_recovery_and_no_live_actions() {
    let id = Id::from("B-4");
    let state = State::default();
    let lost = SessionState {
        last_error: Some("agent process exited".into()),
        can: vec![Capability {
            id: "send".into(),
            unavailable: Some("the ACP host is not running".into()),
        }],
        ..SessionState::default()
    };
    let feed = acp_feed("B-4", lost, AssistantState::Cold);
    let env = crate::model::health::daemon_env(&feed, crate::model::nav::Form::Desktop);
    let offered = recovery_for(&feed, &state, &id, env).expect("a lost host offers recovery");
    assert_eq!(offered.new_build, commands::Action::NewBuild);
    assert_eq!(offered.reason.as_deref(), Some("agent process exited"));
    assert!(
        crate::model::agents::controls(&feed, id.as_str()).is_empty(),
        "no live control is offered for the lost session"
    );
    let from = origin_for(&feed, &state, &id, env);
    assert_eq!(
        (
            from.session.as_str(),
            from.branch.as_deref(),
            from.base.as_deref()
        ),
        ("B-4", Some("build/auth"), Some("main"))
    );
    let transcript =
        Transcript::of_messages(vec![message("m", MessageKind::Bubble, vec![prose("hi")])]);
    assert!(
        handoff(&transcript, &from).copyable,
        "the retained words can be handed off"
    );

    let running = acp_feed("B-4", SessionState::default(), AssistantState::Ready);
    assert_eq!(recovery_for(&running, &state, &id, env), None);
}
