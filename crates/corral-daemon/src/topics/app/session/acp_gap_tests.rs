use std::sync::Arc;

use corral_protocol::{
    self as wire, rpc,
    subscription::{SessionLiveKind, SubDelta},
};
use serde_json::json;

use super::{event, lock, page, service};
use crate::topics::app::session::{
    reader::{Sources, poll},
    subscriber::{Subscriber, subscribe},
};

#[test]
fn acp_shared_live_buffer_projects_only_workbench_clients_the_new_state_and_parts() {
    use super::{bound_state, event_bytes};
    let watches = service();
    let scope = Arc::<str>::from("B-acptest");
    let mut old = subscribe(Arc::clone(&watches), Arc::clone(&scope), 7, None).unwrap();
    let mut current = subscribe(Arc::clone(&watches), scope, 7, None).unwrap();
    current.acp_workbench = true;
    let state = serde_json::from_value(json!({
        "mode":"headless", "turn":1, "open":true, "paused":false,
        "queue_total":0, "children":{"live":0,"waiting":0,"total":0},
        "jobs":{"live":0,"waiting":0,"total":0},
        "usage":{"tokens":0,"context_tokens":0,"context_window":0,"cost_partial":true,"reported":false},
        "acp_observation":{"title":"Harness title"},
        "cards":[{"kind":"permission","id":"acp-permission:g:p","title":"Permission"},
                 {"kind":"question","id":"acp-question:g:q","title":"Question"}],
        "can":[{"id":"cards"},{"id":"attachments"},{"id":"commands"},{"id":"plan"},
               {"id":"changes"},{"id":"questions"},{"id":"text_attachments"}]
    }))
    .unwrap();
    let mut live = page(1, 1, 2, false);
    live.acp = true;
    live.state = Some(bound_state(state).unwrap());
    let mut commands = event(1, 1, false);
    commands.kind = SessionLiveKind::LivePart {
        part: "commands".into(),
    };
    live.events[0] = (commands.clone(), event_bytes(&commands).unwrap());
    lock(&old.watch.entry).publish(live);
    let receive = |subscriber: &mut Subscriber| {
        let frame = subscriber.next(7, false, true, false).unwrap().unwrap();
        serde_json::from_slice::<rpc::Notification<SubDelta>>(&frame.payload)
            .unwrap()
            .params
    };
    let SubDelta::Session {
        state: Some(old),
        events: old_events,
        cursor: old_cursor,
        ..
    } = receive(&mut old)
    else {
        panic!("missing legacy state");
    };
    let SubDelta::Session {
        state: Some(current),
        events: current_events,
        cursor: current_cursor,
        ..
    } = receive(&mut current)
    else {
        panic!("missing workbench state");
    };
    assert_eq!(
        old.can
            .iter()
            .map(|cap| cap.id.as_str())
            .collect::<Vec<_>>(),
        ["cards", "attachments"]
    );
    assert_eq!(current.can.len(), 7);
    assert_eq!(old.cards[0].id, "acp-permission:g:p");
    assert_eq!(old.cards.len(), 1);
    assert_eq!(current.cards.len(), 2);
    assert!(old.acp_observation.is_none() && current.acp_observation.is_some());
    assert_eq!(old_events, current_events[1..]);
    assert_eq!(old_cursor.rev, current_cursor.rev);
}

#[test]
fn acp_live_ring_gap_resyncs_transcript_and_loss_invalidates_controls() {
    use crate::tests::{Fixture, fake_host::FakeAcp};
    use corral_protocol::subscription::TranscriptOp;

    let fixture = Fixture::new();
    let shared = fixture.shared();
    let host = FakeAcp::start(shared, false, FakeAcp::INSTANCE);
    let watches = service();
    let mut subscriber = subscribe(Arc::clone(&watches), FakeAcp::ID.into(), 7, None).unwrap();
    let mut sources = Sources::default();
    let mut visit = || {
        poll(
            &watches,
            &mut sources,
            |scope, reader| reader.read(shared, scope),
            || false,
        )
    };
    let next = |subscriber: &mut Subscriber| {
        let frame = subscriber.next(7, false, true, true).unwrap().unwrap();
        let page = serde_json::from_slice::<rpc::Notification<SubDelta>>(&frame.payload)
            .unwrap()
            .params;
        if let SubDelta::Session { cursor, .. } = &page {
            subscriber.ack(cursor.clone()).unwrap();
        }
        page
    };
    visit();
    let SubDelta::Session {
        gap: Some(gap),
        state: Some(state),
        transcript,
        ..
    } = next(&mut subscriber)
    else {
        panic!("missing ACP initial reconciliation");
    };
    assert!(gap.reconcile);
    assert_eq!(gap.missing, 2);
    assert_eq!(state.usage.reported, Some(false));
    assert!(state.usage.cost_usd.is_none());
    assert!(
        state
            .can
            .iter()
            .any(|cap| cap.id == "send" && cap.unavailable.is_none())
    );
    assert!(
        transcript
            .iter()
            .any(|op| matches!(op, TranscriptOp::Reset { .. }))
    );
    assert!(
        transcript
            .iter()
            .any(|op| matches!(op, TranscriptOp::Append { text, .. } if text == "streamed"))
    );

    let mut ring = host.live_page.lock().unwrap();
    let state = ring["state"].clone();
    *ring = json!({"last":4,"next":4,"more":false,"state":state, "events":[{
        "seq":4,"at":"2026-11-18T12:00:01Z","kind":"live_turn","turn":1,
        "state":"ended","aborted":true,"stop_reason":"transport_lost"
    }]});
    drop(ring);
    visit();
    let SubDelta::Session { events, .. } = next(&mut subscriber) else {
        panic!("missing ACP turn end");
    };
    assert!(matches!(&events[0].kind, SessionLiveKind::LiveTurn {
        state: wire::subscription::SessionLiveTurnState::Ended { stop_reason: Some(reason), aborted: true, .. }, ..
    } if reason == "transport_lost"));

    drop(host);
    visit();
    let SubDelta::Session {
        generation: None,
        gap: Some(_),
        state: Some(state),
        transcript,
        ..
    } = next(&mut subscriber)
    else {
        panic!("missing ACP loss state");
    };
    assert!(!state.open && state.queue.is_empty());
    assert!(state.can.iter().all(|cap| cap.unavailable.is_some()));
    assert_eq!(state.usage.reported, Some(false));
    assert!(
        state
            .last_error
            .as_deref()
            .unwrap()
            .contains("delivery unknown")
    );
    assert!(transcript.iter().any(|op| matches!(op, TranscriptOp::Put { message, .. } if message.id.ends_with("/entry/answer"))));
}
