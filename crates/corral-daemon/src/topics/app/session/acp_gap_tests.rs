use std::sync::Arc;

use corral_protocol::{
    self as wire, rpc,
    subscription::{SessionLiveKind, SubDelta},
};
use serde_json::json;

use super::service;
use crate::topics::app::session::{
    reader::{Sources, poll},
    subscriber::{Subscriber, subscribe},
};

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
