use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    thread,
};

use corral_types::inbox::{APPROVAL_SUMMARY, InboxCard, InboxResolution, InboxView};

use super::*;

const MARKER: &str = "SECRET-MARKER-7f3a";

/// Observe one Pi state through the host socket, as sync does.
fn observe(f: &Fixture, run: &mut Run, state: Value) -> Observation {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let socket = dir.path().join("host.sock");
    if let Some(SessionRef::Pi { socket: path, .. }) = &mut run.session {
        *path = socket.clone();
    }
    f.engine.store.update_run(run).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let host = thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&connection).read_line(&mut line).unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        writeln!(
            connection,
            "{}",
            json!({"id": request["id"], "version": 2, "ok": true, "result": state})
        )
        .unwrap();
    });
    let (status, paused, activity) = f
        .engine
        .session_runner()
        .observe_activity(run.session.as_ref().unwrap())
        .unwrap();
    host.join().unwrap();
    Observation {
        status: Some(status),
        paused,
        activity,
    }
}

fn items(f: &Fixture, view: InboxView, words: Option<&str>) -> Vec<corral_types::inbox::InboxItem> {
    f.engine.store.inbox_items(view, None, words, 50).unwrap()
}

/// A worker's tool approval is the task's block bound to the host's own card: its payload is
/// kept nowhere durable, an ordinary reply cannot satisfy it, and only the card's confirmed
/// answer settles it, once.
#[test]
fn a_tool_approval_is_bound_to_its_card_and_never_kept() {
    let (f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let state = json!({
        "paused": false, "turn": {"open": false}, "last_error": null,
        "owner_questions": [{"card": "q-approve", "approval": true,
            "question": format!("Allow this bash command once?\nrm -rf /tmp/{MARKER}")}],
        "activity": {"settled": true, "busy": false, "waiting": true, "turn": 1, "inputs": {}},
    });
    let sample = observe(&f, &mut run, state);
    f.sample(&run, 1, sample);
    let task = f.engine.store.require_task("T-001").unwrap();
    assert_eq!(task.status, Status::Blocked);
    let open = items(&f, InboxView::ToReview, None);
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        open[0].card,
        Some(InboxCard {
            session: "T-001_R1".into(),
            id: "q-approve".into(),
            approval: true,
        })
    );
    assert_eq!(open[0].summary.as_deref(), Some(APPROVAL_SUMMARY));

    // Ordinary text is not consent: refused before anything is sent.
    let reply = f.engine.apply(
        Op::Reply {
            id: "T-001".into(),
            text: "yes".into(),
            block: None,
        },
        false,
    );
    assert!(crate::as_refusal(&reply.unwrap_err()).is_some());

    // The daemon records the answer its host confirmed on that card, and only once.
    let choice = ["allow_once".to_owned()];
    let answered = f
        .engine
        .inbox_card_answered(
            "T-001_R1",
            "q-approve",
            &choice,
            Some(MARKER),
            &crate::inbox::CardScope::default(),
        )
        .unwrap();
    assert!(answered.is_some());
    let again = f
        .engine
        .inbox_card_answered(
            "T-001_R1",
            "q-approve",
            &choice,
            None,
            &crate::inbox::CardScope::default(),
        )
        .unwrap();
    assert!(again.is_none(), "a duplicate answer records nothing");
    assert_eq!(
        f.engine.store.require_task("T-001").unwrap().status,
        Status::Running,
        "the confirmed answer ends the block Needs Me shows"
    );

    // A sample taken before the host saw the answer, from a host that does not classify its
    // questions, neither asks the answered card again nor keeps its words.
    let stale = json!({
        "paused": false, "turn": {"open": false}, "last_error": null,
        "owner_questions": [{"card": "q-approve",
            "question": format!("Allow this bash command once?\nrm -rf /tmp/{MARKER}")}],
        "activity": {"settled": true, "busy": false, "waiting": true, "turn": 1, "inputs": {}},
    });
    let sample = observe(&f, &mut run, stale);
    f.sample(&run, 2, sample);
    assert!(
        items(&f, InboxView::ToReview, None).is_empty(),
        "the answered card stays answered"
    );

    // The next poll finds the worker idle, not working: nothing blocks it again.
    f.sample(&run, 3, idle());
    assert_eq!(
        f.engine.store.require_task("T-001").unwrap().status,
        Status::Running
    );
    assert!(items(&f, InboxView::ToReview, None).is_empty());
    let history = items(&f, InboxView::History, Some("allow_once"));
    assert_eq!(history.len(), 1, "{history:?}");
    let outcome = history[0].outcome.as_ref().unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Answered);
    assert_eq!(outcome.note.as_deref(), Some("allow_once"));

    for view in [InboxView::ToReview, InboxView::History] {
        assert!(items(&f, view, Some(MARKER)).is_empty());
    }
    let kept: i64 = f
        .engine
        .store
        .connection
        .query_row(
            "SELECT (SELECT COUNT(*) FROM inbox WHERE document LIKE ?1 OR search LIKE ?1)
                  + (SELECT COUNT(*) FROM events WHERE detail LIKE ?1)
                  + (SELECT COUNT(*) FROM tasks WHERE document LIKE ?1)",
            [format!("%{MARKER}%")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, 0, "the approval's payload stays on its live card");
}
