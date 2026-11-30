use super::*;
use corral_types::inbox::{InboxItem, InboxResolution, InboxView};

const MARKER: &str = "SECRET-MARKER-c41d";

fn inbox(client: &mut Client, history: bool, filter: Option<&str>) -> Vec<InboxItem> {
    let reply: DetailReply = client.ok(
        wire::app::DETAIL_GET,
        json!({"kind": "inbox", "history": history, "filter": filter}),
    );
    match reply.body {
        Some(DetailBody::Inbox(page)) => page.rows,
        other => panic!("expected an Inbox page: {other:?}"),
    }
}

/// The daemon-backed journey of a chat's blocking question: Needs Me and the Inbox name the
/// host's card; answering it through the card operation, then reconnecting and answering again,
/// leaves one delivered answer, no blocker and one searchable outcome, and the approval's
/// payload is kept in neither the item nor its search.
#[test]
fn a_chat_question_answered_on_its_card_leaves_one_outcome_after_reconnecting() {
    let (fixture, placement) = chat_fixture();
    crate::topics::start_session_live(fixture.shared()).unwrap();
    let path = fixture.unix_server();
    let mut owner = Client::connect(&path);
    let sent: SessionSent = owner.ok(SESSION_SEND, quick_send("first", "first chat"));
    text(&mut watch(&path, &sent.session), "assistant live text");
    let state = placement.state(&sent.session);
    state.lock().unwrap().questions = vec![json!({
        "id": "q-1", "card": "q-1", "approval": true,
        "question": format!("Allow this bash command once?\ncat /tmp/{MARKER}"),
    })];

    let rows = crate::assistant::rows(fixture.shared(), true).unwrap();
    assert_eq!(
        rows[0].question_id.as_deref(),
        Some("q-1"),
        "Needs Me shows the card"
    );
    let open = inbox(&mut owner, false, None);
    assert_eq!(open.len(), 1, "{open:?}");
    let card = open[0].card.as_ref().unwrap();
    assert_eq!(
        (card.session.as_str(), card.id.as_str()),
        (sent.session.as_str(), "q-1")
    );

    let answer =
        json!({"id": sent.session, "card": "q-1", "answers": [{"options": ["allow_once"]}]});
    let first: SessionCardAnswered = owner.ok(SESSION_CARD_ANSWER, &answer);
    assert_eq!(first.status, "delivered");
    drop(owner);

    let mut again = Client::connect(&path);
    let repeated: SessionCardAnswered = again.ok(SESSION_CARD_ANSWER, &answer);
    assert_eq!(
        repeated.status, "missing",
        "the host holds no such card any more"
    );
    let delivered = state
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|(command, _)| command == "card_answer")
        .count();
    assert_eq!(
        delivered, 2,
        "both attempts reached the host, which answered once"
    );

    let rows = crate::assistant::rows(fixture.shared(), true).unwrap();
    assert_ne!(rows[0].state, wire::rows::AssistantState::Waiting);
    assert!(
        inbox(&mut again, false, None).is_empty(),
        "no blocker remains"
    );
    let history = inbox(&mut again, true, Some("allow_once"));
    assert_eq!(history.len(), 1, "{history:?}");
    let outcome = history[0].outcome.as_ref().unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Answered);
    for history in [false, true] {
        assert!(inbox(&mut again, history, Some(MARKER)).is_empty());
    }
    assert!(!serde_json::to_string(&history).unwrap().contains(MARKER));
    end(&mut again, &sent.session);
}

/// Stop the chat's fake host before the fixture tears down, as the other chat tests do: a
/// host still serving would wait on a connection the daemon never finishes.
fn end(owner: &mut Client, session: &str) {
    owner.ok::<Value>(
        ASSISTANT_SESSION,
        AssistantSessionOp::End {
            session: session.into(),
        },
    );
}

/// Every card a session holds is its own item: answering the second of two pending cards
/// leaves the first in To review, a card answered in the session itself moves to History, and
/// a card answered before any pass saw it is still recorded once.
#[test]
fn every_pending_card_keeps_its_own_item_and_outcome() {
    let (fixture, placement) = chat_fixture();
    crate::topics::start_session_live(fixture.shared()).unwrap();
    let path = fixture.unix_server();
    let mut owner = Client::connect(&path);
    let sent: SessionSent = owner.ok(SESSION_SEND, quick_send("first", "first chat"));
    text(&mut watch(&path, &sent.session), "assistant live text");
    let state = placement.state(&sent.session);
    let question =
        |id: &str, words: &str| json!({"id": id, "card": id, "approval": false, "question": words});
    state.lock().unwrap().questions = vec![
        question("q-1", "Which branch?"),
        question("q-2", "Which colour?"),
    ];
    let pass = || crate::assistant::rows(fixture.shared(), true).unwrap();
    let cards = |items: &[InboxItem]| -> Vec<String> {
        let mut cards: Vec<_> = items
            .iter()
            .filter_map(|item| Some(item.card.as_ref()?.id.clone()))
            .collect();
        cards.sort();
        cards
    };
    pass();
    assert_eq!(cards(&inbox(&mut owner, false, None)), ["q-1", "q-2"]);

    let second: SessionCardAnswered = owner.ok(
        SESSION_CARD_ANSWER,
        json!({"id": sent.session, "card": "q-2", "answers": [{"options": ["blue"]}]}),
    );
    assert_eq!(second.status, "delivered");
    pass();
    assert_eq!(
        cards(&inbox(&mut owner, false, None)),
        ["q-1"],
        "q-1 still waits"
    );
    let answered = inbox(&mut owner, true, Some("blue"));
    assert_eq!(cards(&answered), ["q-2"]);

    // q-1 is answered in the session itself; q-3 is asked and answered before any pass.
    state.lock().unwrap().questions = vec![question("q-3", "Which name?")];
    let third: SessionCardAnswered = owner.ok(
        SESSION_CARD_ANSWER,
        json!({"id": sent.session, "card": "q-3", "answers": [{"options": ["mine"]}]}),
    );
    assert_eq!(third.status, "delivered");
    pass();
    assert!(inbox(&mut owner, false, None).is_empty());
    let history = inbox(&mut owner, true, None);
    assert_eq!(cards(&history), ["q-1", "q-2", "q-3"], "{history:?}");
    let resolution = |card: &str| {
        history
            .iter()
            .find(|item| item.card.as_ref().is_some_and(|held| held.id == card))
            .and_then(|item| item.outcome.as_ref())
            .map(|outcome| outcome.resolution)
    };
    assert_eq!(resolution("q-1"), Some(InboxResolution::Resumed));
    assert_eq!(resolution("q-2"), Some(InboxResolution::Answered));
    assert_eq!(resolution("q-3"), Some(InboxResolution::Answered));
    end(&mut owner, &sent.session);
}

/// A build's exit the host accepted and carries out (`started`) is the owner's decision, kept
/// with the chosen option, not a card that merely went away; a dismissal records nothing.
#[test]
fn an_accepted_build_exit_is_recorded_with_its_choice() {
    let (fixture, _placement) = chat_fixture();
    let answers = [corral_protocol::session_host::CardAnswer {
        options: vec!["land".into()],
        text: None,
    }];
    let build = crate::sessions::Session {
        acp: None,
        id: "B-test".into(),
        role: "build",
        task: None,
        run: None,
        dir: None,
        session: None,
        transcript: None,
        ended: false,
        unreachable: false,
    };
    let reply = SessionCardAnswered {
        status: "started".into(),
        accepted: Some(true),
        approval_epoch: None,
        approval_host: None,
    };
    crate::inbox_cards::answered(fixture.shared(), &build, "exit-0", &answers, true, &reply)
        .unwrap();
    crate::inbox_cards::answered(fixture.shared(), &build, "exit-1", &answers, false, &reply)
        .unwrap();
    let mut owner = Client::connect(&fixture.unix_server());
    let history = inbox(&mut owner, true, Some("land"));
    assert_eq!(
        history.len(),
        1,
        "a dismissal is not an answer: {history:?}"
    );
    let outcome = history[0].outcome.as_ref().unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Answered);
    assert_eq!(outcome.note.as_deref(), Some("land"));
}

/// Ending a chat settles its waiting question as stopped, not answered, rather than leaving it
/// in To review pointing at a card no host will ever show again.
#[test]
fn ending_a_chat_stops_its_waiting_question() {
    let (fixture, placement) = chat_fixture();
    crate::topics::start_session_live(fixture.shared()).unwrap();
    let path = fixture.unix_server();
    let mut owner = Client::connect(&path);
    let sent: SessionSent = owner.ok(SESSION_SEND, quick_send("first", "first chat"));
    text(&mut watch(&path, &sent.session), "assistant live text");
    placement.state(&sent.session).lock().unwrap().questions = vec![json!({
        "id": "q-1", "card": "q-1", "approval": false, "question": "Which branch?",
    })];
    crate::assistant::rows(fixture.shared(), true).unwrap();
    assert_eq!(inbox(&mut owner, false, None).len(), 1);
    end(&mut owner, &sent.session);
    crate::assistant::rows(fixture.shared(), true).unwrap();
    assert!(inbox(&mut owner, false, None).is_empty());
    let history = inbox(&mut owner, true, None);
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(
        history[0].outcome.as_ref().unwrap().resolution,
        InboxResolution::Stopped
    );
}

/// A plan approval the host takes and prepares is kept as that attempt until the host's own
/// plan status for that card and epoch says it started: the card leaving proves nothing, and a
/// reported failure is no decision.
#[test]
fn a_preparing_plan_approval_is_decided_by_its_host_status() {
    let (fixture, placement) = chat_fixture();
    crate::topics::start_session_live(fixture.shared()).unwrap();
    let path = fixture.unix_server();
    let mut owner = Client::connect(&path);
    let sent: SessionSent = owner.ok(SESSION_SEND, quick_send("first", "first chat"));
    text(&mut watch(&path, &sent.session), "assistant live text");
    let state = placement.state(&sent.session);
    let approve = |owner: &mut Client, card: &str| -> SessionCardAnswered {
        owner.ok(
            SESSION_CARD_ANSWER,
            json!({"id": sent.session, "card": card, "answers": [{"options": ["execute"]}],
                "expected_model": "fake"}),
        )
    };
    let status = |card: &str, started: Option<&str>, failed: bool| {
        let failures = if failed {
            json!([{"epoch": "1", "error": "not started"}])
        } else {
            json!([])
        };
        let mut status = json!({"card": card, "host": "fake-host", "epoch": "1",
            "pending": false, "open": false, "failures": failures});
        if let Some(started) = started {
            status["started"] = json!(started);
        }
        status
    };
    let pass = || crate::assistant::rows(fixture.shared(), true).unwrap();
    let item = |owner: &mut Client, card: &str| {
        let mut items = inbox(owner, false, None);
        items.extend(inbox(owner, true, None));
        items
            .into_iter()
            .find(|item| item.card.as_ref().is_some_and(|held| held.id == card))
    };

    assert_eq!(approve(&mut owner, "plan-1").status, "preparing");
    pass();
    assert!(
        item(&mut owner, "plan-1").unwrap().open(),
        "preparing is no decision"
    );
    let started = status("plan-1", Some("1"), false);
    state.lock().unwrap().plans.insert("plan-1".into(), started);
    pass();
    let decided = item(&mut owner, "plan-1").unwrap().outcome.unwrap();
    assert_eq!(decided.resolution, InboxResolution::Answered);
    assert_eq!(decided.note.as_deref(), Some("execute"));

    approve(&mut owner, "plan-2");
    let failed = status("plan-2", None, true);
    state.lock().unwrap().plans.insert("plan-2".into(), failed);
    pass();
    pass();
    let failed = item(&mut owner, "plan-2").unwrap();
    assert_ne!(
        failed.outcome.map(|outcome| outcome.resolution),
        Some(InboxResolution::Answered),
        "a failed attempt is no approval"
    );
    end(&mut owner, &sent.session);
}

/// A plan attempt kept before corrald restarts is still asked about afterwards: the restarted
/// daemon finds it in the store and the host's matching start makes it the one decision, with
/// no further answer to wake it.
#[test]
fn a_plan_attempt_kept_before_a_restart_is_decided_after_it() {
    let (fixture, placement) = chat_fixture();
    crate::topics::start_session_live(fixture.shared()).unwrap();
    let path = fixture.unix_server();
    let mut owner = Client::connect(&path);
    let sent: SessionSent = owner.ok(SESSION_SEND, quick_send("first", "first chat"));
    text(&mut watch(&path, &sent.session), "assistant live text");
    let state = placement.state(&sent.session);
    let preparing: SessionCardAnswered = owner.ok(
        SESSION_CARD_ANSWER,
        json!({"id": sent.session, "card": "plan-1", "answers": [{"options": ["execute"]}],
            "expected_model": "fake"}),
    );
    assert_eq!(preparing.status, "preparing");

    // A new daemon state over the same store: nothing in memory says an attempt waits.
    let runner = placement.clone();
    let factory: crate::state::RunnerFactory =
        Arc::new(move || Box::new(runner.clone()) as Box<dyn corral_engine::Runner>);
    let restarted =
        Arc::new(crate::state::Shared::new(fixture.root().to_path_buf(), Some(factory)).unwrap());
    state.lock().unwrap().plans.insert(
        "plan-1".into(),
        json!({"card": "plan-1", "host": "fake-host", "epoch": "1", "pending": false,
            "open": false, "failures": [], "started": "1"}),
    );
    crate::assistant::rows(&restarted, true).unwrap();

    let engine = restarted.engine().unwrap();
    let open = engine
        .store
        .inbox_items(InboxView::ToReview, None, None, 50)
        .unwrap();
    assert!(open.is_empty(), "no attempt stays open: {open:?}");
    let decided = engine
        .store
        .inbox_items(InboxView::History, None, Some("execute"), 50)
        .unwrap();
    assert_eq!(decided.len(), 1, "{decided:?}");
    assert_eq!(
        decided[0].outcome.as_ref().unwrap().resolution,
        InboxResolution::Answered
    );
    let answers = state
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|(command, _)| command == "card_answer")
        .count();
    assert_eq!(answers, 1, "nothing answered again to wake the pass");
    end(&mut owner, &sent.session);
}
