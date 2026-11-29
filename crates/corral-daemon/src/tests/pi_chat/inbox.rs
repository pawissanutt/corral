use super::*;
use corral_types::inbox::{InboxItem, InboxResolution};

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
}
