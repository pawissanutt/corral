use super::*;
use crate::model::inbox::{InboxKind, InboxResolution, InboxView, NewHandoff};

fn list(cx: &Fixture, view: InboxView, words: Option<&str>) -> Vec<crate::model::inbox::InboxItem> {
    cx.engine
        .store
        .inbox_items(view, Some("project"), words, 50)
        .unwrap()
}

/// Needs Me and Inbox share one action: acknowledging or reading the question cannot
/// satisfy it, and answering it leaves one searchable outcome and nothing open.
#[test]
fn a_blocking_question_is_answered_once_and_kept_in_history() {
    let cx = Fixture::new(&[]);
    let id = cx.backlog("pick an option");
    let worker = cx.dispatch(&id);
    cx.runner.set_status(
        worker.session.as_ref().unwrap(),
        SessionStatus::Blocked {
            excerpt: "Which option?".into(),
        },
    );
    cx.apply(Op::Sync, false);
    cx.apply(Op::Sync, false);
    let open = list(&cx, InboxView::ToReview, None);
    assert_eq!(open.len(), 1, "one block opens one item: {open:?}");
    let item = &open[0];
    assert_eq!(item.kind, InboxKind::Question);
    assert_eq!(item.summary.as_deref(), Some("Which option?"));

    let refusal = cx
        .engine
        .apply(
            Op::InboxAcknowledge {
                id: item.id.clone(),
            },
            false,
        )
        .unwrap_err();
    assert!(as_refusal(&refusal).is_some());
    cx.apply(
        Op::InboxRead {
            id: item.id.clone(),
            read: true,
        },
        false,
    );
    assert_eq!(cx.task(&id).status, Status::Blocked);
    assert!(list(&cx, InboxView::ToReview, None)[0].read.is_some());

    cx.apply(
        Op::Reply {
            id: id.clone(),
            text: "option one".into(),
            block: None,
        },
        false,
    );
    assert!(list(&cx, InboxView::ToReview, None).is_empty());
    let history = list(&cx, InboxView::History, Some("OPTION one"));
    assert_eq!(history.len(), 1);
    let outcome = history[0].outcome.as_ref().unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Answered);
    assert_eq!(outcome.note.as_deref(), Some("option one"));
}

/// A retried handoff is one item; acknowledging it moves it to History.
#[test]
fn a_handoff_is_idempotent_by_key_and_acknowledged() {
    let cx = Fixture::new(&[]);
    let id = cx.backlog("audit");
    let handoff = NewHandoff {
        task: Some(id.clone()),
        title: "Routing audit ready".into(),
        key: Some("audit-1".into()),
        ..NewHandoff::default()
    };
    let first = cx.apply(
        Op::InboxHandoff {
            handoff: handoff.clone(),
        },
        false,
    );
    let again = cx.apply(
        Op::InboxHandoff {
            handoff: handoff.clone(),
        },
        false,
    );
    let item = first.inbox.unwrap();
    assert_eq!(again.inbox.unwrap().id, item.id);
    assert_eq!(item.project.as_deref(), Some("project"));
    let conflict = NewHandoff {
        title: "something else".into(),
        ..handoff
    };
    assert!(
        cx.engine
            .apply(Op::InboxHandoff { handoff: conflict }, false)
            .is_err()
    );

    cx.apply(
        Op::InboxAcknowledge {
            id: item.id.clone(),
        },
        false,
    );
    assert!(list(&cx, InboxView::ToReview, None).is_empty());
    let history = list(&cx, InboxView::History, Some("routing"));
    assert_eq!(
        history[0].outcome.as_ref().unwrap().resolution,
        InboxResolution::Acknowledged
    );
}

/// A manual block is a required action like any other: a second block supersedes the first,
/// and dropping the task settles it as dropped, though the task is written before its event.
#[test]
fn a_manual_block_opens_one_question_and_dropping_settles_it() {
    let cx = Fixture::new(&[]);
    let id = cx.backlog("held by the owner");
    let block = || Op::Move {
        id: id.clone(),
        status: Status::Blocked,
    };
    cx.apply(block(), true);
    cx.apply(block(), true);
    let open = list(&cx, InboxView::ToReview, None);
    assert_eq!(open.len(), 1, "one open question per task: {open:?}");
    assert_eq!(
        list(&cx, InboxView::History, None)[0]
            .outcome
            .as_ref()
            .unwrap()
            .resolution,
        InboxResolution::Superseded
    );
    cx.apply(Op::Drop { id: id.clone() }, false);
    assert!(list(&cx, InboxView::ToReview, None).is_empty());
    let dropped = list(&cx, InboxView::History, None);
    assert_eq!(
        dropped[0].outcome.as_ref().unwrap().resolution,
        InboxResolution::Dropped,
        "{dropped:?}"
    );
}

/// The reply a block offers answers that block once: a repeat (another surface, a retry after
/// reconnecting) and a stale answer to a replaced block are refused before anything is sent.
#[test]
fn a_block_bound_reply_is_delivered_once_and_never_to_a_newer_block() {
    let cx = Fixture::new(&[]);
    let id = cx.backlog("two questions");
    let worker = cx.dispatch(&id);
    let session = worker.session.as_ref().unwrap();
    let ask = |question: &str| {
        cx.runner.set_status(
            session,
            SessionStatus::Blocked {
                excerpt: question.into(),
            },
        );
        cx.apply(Op::Sync, false);
        match &cx.task(&id).blocked.unwrap().next[0].op {
            Op::Reply { block, .. } => block.expect("a block binds its reply"),
            other => panic!("{other:?}"),
        }
    };
    let answer = |block: u64, text: &str| {
        cx.engine.apply(
            Op::Reply {
                id: id.clone(),
                text: text.into(),
                block: Some(block),
            },
            false,
        )
    };
    let first = ask("Which option?");
    answer(first, "option one").unwrap();
    let sent = cx.runner.sends().len();
    assert!(as_refusal(&answer(first, "option one").unwrap_err()).is_some());
    cx.runner.set_status(session, SessionStatus::Working);
    cx.apply(Op::Sync, false);
    let second = ask("And the colour?");
    assert_ne!(first, second);
    assert!(as_refusal(&answer(first, "option one").unwrap_err()).is_some());
    assert_eq!(
        cx.runner.sends().len(),
        sent,
        "refused answers send nothing"
    );
    answer(second, "blue").unwrap();
    let history = list(&cx, InboxView::History, None);
    let answered: Vec<_> = history
        .iter()
        .filter_map(|item| item.outcome.as_ref()?.note.as_deref())
        .collect();
    assert_eq!(answered, ["blue", "option one"]);
    assert!(list(&cx, InboxView::ToReview, None).is_empty());
}

/// A store whose Inbox table predates its card columns still opens, and gains them.
#[test]
fn an_inbox_table_without_card_columns_is_upgraded_on_open() {
    let root = crate::tests::tempdir();
    let path = root.path().join("store.sqlite");
    drop(crate::Store::open(&path).unwrap());
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "DROP INDEX inbox_card; ALTER TABLE inbox DROP COLUMN card;
             ALTER TABLE inbox DROP COLUMN card_session;",
        )
        .unwrap();
    drop(connection);
    let store = crate::Store::open(&path).unwrap();
    let columns: i64 = store
        .connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('inbox') WHERE name IN ('card','card_session')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(columns, 2);
}

/// A worker's words recorded before approvals were told apart may be an approval's command:
/// backfilling its block keeps them out of the Inbox and its search.
#[test]
fn a_legacy_worker_block_is_backfilled_without_its_words() {
    const MARKER: &str = "LEGACY-MARKER-91b2";
    let root = crate::tests::tempdir();
    let path = root.path().join("store.sqlite");
    let store = crate::Store::open(&path).unwrap();
    let mut task = crate::tests::task("T-001");
    task.status = Status::Blocked;
    task.blocked = Some(crate::review::worker_blocked(
        "T-001",
        format!("Allow this bash command once?\nrm -rf /tmp/{MARKER}"),
    ));
    store.insert_task(&task).unwrap();
    store
        .transaction(|store| {
            store.append_event(&crate::events::NewEvent {
                task: Some("T-001".into()),
                run: None,
                kind: EventKind::Blocked,
                actor: Actor::Auto,
                detail: serde_json::json!({}),
            })
        })
        .unwrap();
    drop(store);
    let store = crate::Store::open(&path).unwrap();
    let open = store
        .inbox_items(InboxView::ToReview, None, None, 50)
        .unwrap();
    assert_eq!(open.len(), 1, "the block is backfilled: {open:?}");
    assert!(!serde_json::to_string(&open).unwrap().contains(MARKER));
    for view in [InboxView::ToReview, InboxView::History] {
        assert!(
            store
                .inbox_items(view, None, Some(MARKER), 50)
                .unwrap()
                .is_empty()
        );
    }
}

/// A worker's card answered after a newer block superseded it keeps that answer as its
/// outcome, once, and the newer block stays for its own card.
#[test]
fn a_confirmed_answer_reaches_its_superseded_card_once() {
    let cx = Fixture::new(&[]);
    let id = cx.backlog("asks twice");
    let worker = cx.dispatch(&id);
    let session = format!("{id}_{}", worker.id);
    let block = |question: &str, card: &str| {
        let card = crate::model::inbox::InboxCard {
            session: session.clone(),
            id: card.into(),
            approval: false,
        };
        cx.engine
            .store
            .transaction(|store| {
                let mut task = store.require_task(&id)?;
                cx.engine.block_in_bound(
                    store,
                    &mut task,
                    Some(&worker.id),
                    crate::review::worker_blocked(&id, question.into()),
                    Actor::Auto,
                    Some(card),
                )
            })
            .unwrap();
    };
    block("First?", "q-1");
    block("Second?", "q-2");
    let choice = ["a".to_owned()];
    let first = cx.engine.inbox_card_answered(
        &session,
        "q-1",
        &choice,
        None,
        &crate::inbox::CardScope::default(),
    );
    assert!(first.unwrap().is_some());
    let replay = cx.engine.inbox_card_answered(
        &session,
        "q-1",
        &choice,
        None,
        &crate::inbox::CardScope::default(),
    );
    assert!(
        replay.unwrap().is_none(),
        "a replayed confirmation records nothing"
    );
    assert_eq!(
        cx.task(&id).status,
        Status::Blocked,
        "the newer block stays"
    );
    let open = list(&cx, InboxView::ToReview, None);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].card.as_ref().unwrap().id, "q-2");
    let answered = list(&cx, InboxView::History, None);
    let q1 = answered
        .iter()
        .find(|item| item.card.as_ref().is_some_and(|card| card.id == "q-1"))
        .unwrap();
    assert_eq!(
        q1.outcome.as_ref().unwrap().resolution,
        InboxResolution::Answered
    );
}

fn build_card(card: &str) -> crate::inbox::SessionCard {
    crate::inbox::SessionCard {
        session: "B-1".into(),
        card: card.into(),
        approval: false,
        project: Some("project".into()),
        task: None,
        title: "Build B-1 asks you".into(),
        summary: None,
    }
}

fn seen(ended: bool) -> Vec<crate::inbox::SessionSeen> {
    vec![crate::inbox::SessionSeen {
        session: "B-1".into(),
        ended,
    }]
}

fn held(cx: &Fixture, card: &str) -> crate::model::inbox::InboxItem {
    let mut items = list(cx, InboxView::ToReview, None);
    items.extend(list(cx, InboxView::History, None));
    items
        .into_iter()
        .find(|item| item.card.as_ref().is_some_and(|held| held.id == card))
        .unwrap()
}

/// A plan approval the host is still preparing is no decision yet, and its card leaving proves
/// nothing: only the host's word on that exact attempt settles it. A late reply for an earlier
/// attempt never replaces a later one, and an ended session stops what it never started.
#[test]
fn a_plan_approval_is_the_outcome_only_once_its_host_says_it_started() {
    use crate::inbox::AttemptEnd;
    let cx = Fixture::new(&[]);
    let engine = &cx.engine;
    let scope = crate::inbox::CardScope::default();
    let attempt = |card: &str, epoch: &str, choice: &str| {
        engine
            .inbox_card_attempt("B-1", card, "h", epoch, &[choice.to_owned()], None, &scope)
            .unwrap()
    };
    let settle = |card: &str, epoch: &str, end| {
        engine
            .inbox_attempt_settled("B-1", card, "h", epoch, end)
            .unwrap()
    };
    engine
        .inbox_session_cards(&seen(false), &[build_card("plan-1")])
        .unwrap();
    assert!(attempt("plan-1", "2", "execute").is_some());
    assert!(
        attempt("plan-1", "1", "older").is_none(),
        "a late earlier reply is ignored"
    );
    engine.inbox_session_cards(&seen(false), &[]).unwrap();
    assert!(held(&cx, "plan-1").open(), "absence alone settles nothing");
    assert!(settle("plan-1", "2", AttemptEnd::Started).is_some());
    let decided = held(&cx, "plan-1").outcome.unwrap();
    assert_eq!(decided.resolution, InboxResolution::Answered);
    assert_eq!(decided.note.as_deref(), Some("execute"));

    engine
        .inbox_session_cards(&seen(false), &[build_card("plan-2")])
        .unwrap();
    attempt("plan-2", "3", "execute");
    settle("plan-2", "3", AttemptEnd::NotStarted);
    let dropped = held(&cx, "plan-2");
    assert!(
        dropped.open() && dropped.attempt.is_none(),
        "a failed attempt is no decision"
    );
    engine.inbox_session_cards(&seen(false), &[]).unwrap();
    assert_eq!(
        held(&cx, "plan-2").outcome.unwrap().resolution,
        InboxResolution::Resumed
    );

    engine
        .inbox_session_cards(&seen(false), &[build_card("plan-3")])
        .unwrap();
    attempt("plan-3", "4", "execute");
    engine.inbox_session_cards(&seen(true), &[]).unwrap();
    assert!(
        held(&cx, "plan-3").open(),
        "an ended session waits for the attempt's word"
    );
    settle("plan-3", "4", AttemptEnd::Ended);
    assert_eq!(
        held(&cx, "plan-3").outcome.unwrap().resolution,
        InboxResolution::Stopped
    );
}

/// A card answered before any pass saw it is filed under its session's project, so filtering
/// by project finds it whichever came first; an ended session's cards are stopped, not answered.
#[test]
fn an_early_answer_keeps_its_project_and_an_ended_session_stops_its_cards() {
    let cx = Fixture::new(&[]);
    let engine = &cx.engine;
    let scope = crate::inbox::CardScope {
        project: Some("project".into()),
        task: None,
    };
    let choice = ["land".to_owned()];
    engine
        .inbox_card_answered("B-1", "exit-1", &choice, None, &scope)
        .unwrap();
    assert_eq!(list(&cx, InboxView::History, Some("land")).len(), 1);

    engine
        .inbox_session_cards(&seen(false), &[build_card("q-1")])
        .unwrap();
    engine.inbox_session_cards(&seen(true), &[]).unwrap();
    let stopped = list(&cx, InboxView::History, None)
        .into_iter()
        .find(|item| item.card.as_ref().is_some_and(|card| card.id == "q-1"))
        .unwrap();
    assert_eq!(
        stopped.outcome.unwrap().resolution,
        InboxResolution::Stopped
    );
}
