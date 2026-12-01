use corral_protocol::config::{
    AutomationTrigger, ChangeDiff, ChangeEffects, ChangeField, ChangePreview, OwnerDecision,
    ProposalReview, ProposalState, ProposalStatus,
};
use corral_protocol::detail::{SessionItem, SessionMessage, SessionPage, SessionToolState};

use super::*;
use crate::model::daemon::{Feed, Operation};

const A: &str = "0123456789abcdef0123456789abcdef";
const B: &str = "fedcba9876543210fedcba9876543210";

fn bash(command: &str, output: &str) -> SessionItem {
    SessionItem::ToolCall {
        call_id: command.into(),
        name: "bash".into(),
        arguments: serde_json::json!({ "command": command }).to_string(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some(output.into()),
        result: None,
        elapsed_ms: None,
        diff: None,
        content: None,
    }
}

fn page(items: Vec<SessionItem>) -> SessionPage {
    SessionPage {
        id: "A-1".into(),
        role: "chat".into(),
        task: None,
        run: None,
        machine: None,
        messages: vec![SessionMessage {
            id: "m".into(),
            author: "assistant".into(),
            at: None,
            items,
            model: None,
            stop_reason: None,
            usage: None,
            input: None,
            attachments: Vec::new(),
        }],
        older: None,
        replyable: true,
        reply_refusal: None,
        host: Default::default(),
    }
}

/// A live transcript's call record holds the command and a later record the output.
#[test]
fn a_call_and_its_separate_result_pair_by_call_id() {
    let SessionItem::ToolCall { arguments, .. } =
        bash("corral-next config propose --file p.json", "")
    else {
        unreachable!();
    };
    let call = SessionItem::ToolCall {
        call_id: "c".into(),
        name: "bash".into(),
        arguments,
        summary: String::new(),
        state: SessionToolState::Running,
        paired: false,
        call: None,
        output: None,
        result: None,
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    let result = SessionItem::ToolCall {
        call_id: "c".into(),
        name: "bash".into(),
        arguments: String::new(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: false,
        call: None,
        output: Some(format!("{A}: pending (awaiting owner review)")),
        result: None,
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    assert_eq!(found(&page(vec![call, result])), vec![A.to_owned()]);
}

#[test]
fn only_proposal_commands_name_proposals_newest_first_once() {
    let found = found(&page(vec![
        bash("git log", &format!("commit {B}")),
        bash("git log --grep='config status'", &format!("{B}: pending")),
        bash(
            "corral-next config propose --file p.json",
            &format!("{A}: pending"),
        ),
        bash(
            "corral-next config status x",
            &format!("{{\"id\":\"{B}\",\"state\":\"saved\"}}"),
        ),
        // The documented assistant call puts a global flag before `config`.
        bash(
            "\"$CORRAL\" --json config status y",
            &serde_json::json!({ "id": A, "state": "saved" }).to_string(),
        ),
    ]));
    assert_eq!(found, vec![A.to_owned(), B.to_owned()]);
}

fn review(state: ProposalState, instructions: &str) -> ProposalReview {
    ProposalReview {
        status: ProposalStatus {
            id: A.into(),
            state,
            expires_at: "2026-12-01T13:00:00Z".into(),
            saved_revision: None,
        },
        base_revision: "base".into(),
        candidate_revision: "cand".into(),
        preview: ChangePreview {
            file: "corral.toml".into(),
            diff: vec![
                ChangeDiff::CreateAgent {
                    field: ChangeField::AutomationAgents,
                    id: "scout".into(),
                    profile: "pi".into(),
                    instructions: instructions.into(),
                },
                ChangeDiff::CreateRule {
                    field: ChangeField::AutomationRules,
                    id: "scout-48h".into(),
                    agent: "scout".into(),
                    enabled: true,
                    trigger: AutomationTrigger::UtcInterval {
                        every_hours: 48,
                        anchor: "2026-12-01T09:00:00Z".into(),
                    },
                    next_run_utc: Some("2026-12-03T09:00:00Z".into()),
                },
            ],
            effects: ChangeEffects {
                running_limit_before: 4,
                running_limit_after: 4,
                automation_may_schedule_after_save: true,
                automation_historical_catch_up: false,
                instruction_scope_enforced: false,
                sync_nudged_after_save: true,
                existing_facts_providers_may_run_after_save: false,
            },
        },
    }
}

fn answered(feed: &mut Feed, key: &Id, value: serde_json::Value) {
    feed.operations.insert(
        key.clone(),
        Operation {
            method: "m".into(),
            loading: false,
            value: Some(value),
            error: None,
            refusal: None,
        },
    );
}

fn decides(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(effect, Effect::Proposal { request: Request::Decide { id, .. }, .. } if id == A)
        })
        .count()
}

/// Apply is sent once, for the open proposal, only after its review shows it pending.
#[test]
fn apply_goes_once_and_only_for_a_pending_reviewed_proposal() {
    let mut feed = Feed::default();
    let mut state = State::default();
    state.act(Action::Open(A.into()), &feed);
    assert_eq!(
        decides(&state.act(Action::Decide(A.into(), OwnerDecision::Apply), &feed)),
        0
    );
    let key = state.reviews[A].latest.clone();
    let stale = review(ProposalState::Stale, "x");
    answered(&mut feed, &key, serde_json::to_value(&stale).unwrap());
    assert_eq!(
        decides(&state.act(Action::Decide(A.into(), OwnerDecision::Apply), &feed)),
        0
    );
    state.act(Action::Refresh, &feed);
    let key = state.reviews[A].latest.clone();
    let pending = review(ProposalState::Pending, "x");
    answered(&mut feed, &key, serde_json::to_value(&pending).unwrap());
    assert_eq!(
        decides(&state.act(Action::Decide(A.into(), OwnerDecision::Apply), &feed)),
        1
    );
    // A repeated press while the first is on its way sends nothing.
    assert_eq!(
        decides(&state.act(Action::Decide(A.into(), OwnerDecision::Apply), &feed)),
        0
    );
    // Nor a Reject once Apply answered, while the receipt's read still shows the pending one.
    let key = state.decisions[A].key.clone();
    let saved =
        serde_json::json!({"id": A, "state": "saved", "expires_at": "x", "saved_revision": "r"});
    answered(&mut feed, &key, saved);
    state.act(Action::Settled(A.into()), &feed);
    assert_eq!(
        decides(&state.act(Action::Decide(A.into(), OwnerDecision::Reject), &feed)),
        0
    );
}

/// Long instructions reach the sheet whole, and the scope says what is only instructed.
#[test]
fn the_sheet_keeps_full_instructions_and_separates_instructed_from_enforced() {
    let mut feed = Feed::default();
    feed.projects.insert(Id::from("corral"), Default::default());
    let instructions = format!("Check corral upstream. {}END", "detail ".repeat(900));
    let mut state = State::default();
    state.act(Action::Open(A.into()), &feed);
    let key = state.reviews[A].latest.clone();
    let value = serde_json::to_value(review(ProposalState::Pending, &instructions)).unwrap();
    answered(&mut feed, &key, value);
    let sheet = sheet(&state, &feed).unwrap();
    assert_eq!(sheet.decide, Decide::Offered);
    let SheetBody::Shown(shown) = sheet.body else {
        panic!("review not shown");
    };
    assert_eq!(
        shown.changes[0].instructions.as_deref(),
        Some(instructions.as_str())
    );
    assert!(
        shown
            .scope
            .iter()
            .any(|line| line.starts_with("Instructed") && line.contains("corral"))
    );
    assert!(shown.scope.iter().any(|line| line.starts_with("Enforced")));
}

/// A reconnect reads only the newest transcript page: proposals named earlier, more than the
/// dock lists, stay reopenable from that conversation.
#[test]
fn a_conversations_older_proposals_stay_reopenable_after_the_window_moves() {
    let feed = Feed::default();
    let mut state = State::default();
    let ids: Vec<String> = (0..5).map(|n| format!("{n:032x}")).collect();
    let newest_first: Vec<String> = ids.iter().rev().cloned().collect();
    state.act(
        Action::Seen {
            session: "A-1".into(),
            ids: newest_first.clone(),
        },
        &feed,
    );
    state.act(
        Action::Seen {
            session: "A-1".into(),
            ids: vec![newest_first[0].clone()],
        },
        &feed,
    );
    assert_eq!(state.known["A-1"], newest_first);
    state.act(Action::Open(ids[0].clone()), &feed);
    assert_eq!(state.open.as_deref(), Some(ids[0].as_str()));
}

/// A fresh connection keeps an older pending proposal in the dock's list even after more newer
/// (finished) proposals than the daemon's active cap, and Shown reads only what is on screen.
#[test]
fn a_fresh_connection_lists_an_older_proposal_behind_many_newer_ones() {
    let feed = Feed::default();
    let mut items = vec![bash(
        "corral-next config propose --file a.json",
        &format!("{A}: pending (awaiting owner review)"),
    )];
    for n in 0..16 {
        items.push(bash(
            &format!("corral-next config status {n}"),
            &format!("{n:032x}: rejected"),
        ));
    }
    let named = found(&page(items));
    let mut state = State::default();
    state.act(
        Action::Seen {
            session: "A-1".into(),
            ids: named,
        },
        &feed,
    );
    let known = &state.known["A-1"];
    assert_eq!(known.len(), 17);
    assert_eq!(known.last().map(String::as_str), Some(A));
    let shown: Vec<String> = known.iter().take(MAX_SHOWN).cloned().collect();
    assert_eq!(state.act(Action::Shown(shown), &feed).len(), MAX_SHOWN);
}

fn cache(page: SessionPage) -> crate::model::daemon::DetailCache {
    crate::model::daemon::DetailCache {
        transcript_seams: Default::default(),
        target: corral_protocol::detail::DetailRef::Session { id: "A-1".into() },
        pages: Vec::new(),
        loading: false,
        stale: false,
        error: None,
        merged: Some(corral_protocol::detail::DetailBody::Session(page)),
    }
}

/// A fresh connection reads a newest page naming no proposal; the owner scrolls back in the
/// conversation, which reads the older page into a reader window. Its pending proposal then
/// gets a dock line with Review, starting from no known proposal.
#[test]
fn scrolling_back_on_a_fresh_connection_finds_an_older_proposal() {
    let mut feed = Feed::default();
    feed.capabilities
        .insert(corral_protocol::config::CONFIG_CHANGE_SETS_V1.into());
    let head = cache(page(vec![bash("git status", "clean")]));
    feed.details
        .insert(crate::model::daemon::detail_key(&head.target), head);
    assert!(in_session(&feed, "A-1").is_empty());
    let older = cache(page(vec![bash(
        "\"$CORRAL\" --json config propose --file scout.json",
        &serde_json::json!({ "id": A, "state": "pending" }).to_string(),
    )]));
    feed.transcript_windows.insert(
        1,
        crate::model::daemon::ReaderPage {
            scope: "A-1".into(),
            cache: older,
            newer: false,
        },
    );
    let named = in_session(&feed, "A-1");
    assert_eq!(named, vec![A.to_owned()]);
    let mut state = State::default();
    state.act(
        Action::Seen {
            session: "A-1".into(),
            ids: named,
        },
        &feed,
    );
    assert_eq!(state.known["A-1"], vec![A.to_owned()]);
    assert_eq!(line(&state, &feed, A).id, A);
}
