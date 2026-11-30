//! The owner's Inbox for questions a session host holds as live cards (`docs/guide/inbox.md`):
//! the chats' and builds' current questions become items as their rows are read, and a card
//! answered through `session.card.answer` keeps the answer its host confirmed. A task run's
//! question is the task's block, bound to its card by the engine's sync.
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::atomic::Ordering,
};

use anyhow::Result;
use corral_engine::inbox::{AttemptEnd, CardScope, SessionCard, SessionSeen};
use corral_protocol::{
    rows::{AssistantRow, AssistantState},
    session_host::{CardAnswer, SessionCardAnswered},
};

use crate::state::Shared;

/// A card a session's host holds now: every pending one, not only the one its row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingCard {
    pub card: String,
    /// The question's words, only when its host said it is not an approval.
    pub summary: Option<String>,
    pub approval: bool,
}

/// The cards a session's host holds now, and whether that list is all of them: a host lists
/// at most a few, so a card missing from a full list may still be held.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HeldCards {
    pub cards: Vec<PendingCard>,
    pub complete: bool,
}

/// How long a closed, idle review may say nothing of an attempt before it counts as not
/// started: the host records a start as it admits it, so silence after this is final.
const ATTEMPT_GRACE: jiff::SignedDuration = jiff::SignedDuration::from_secs(120);

/// How many cards a host lists at most (`briefedCards`, `PENDING_MAX`).
pub(crate) const LISTED_MAX: usize = 8;

/// Open an item for each card a chat or build holds and close those its session no longer
/// holds. Skips the engine while the rows hold the same cards as the last pass.
pub(crate) fn reconcile(shared: &Shared, rows: &[(AssistantRow, HeldCards)]) -> Result<()> {
    let cards: Vec<SessionCard> = rows
        .iter()
        .flat_map(|(row, held)| {
            held.cards.iter().map(move |pending| SessionCard {
                session: row.id.clone(),
                card: pending.card.clone(),
                approval: pending.approval,
                project: row.build.as_ref().and_then(|build| build.project.clone()),
                task: row.focus.clone(),
                title: format!("{} asks you", row.title),
                summary: pending.summary.clone(),
            })
        })
        .collect();
    // A probe that failed, a host not running or a list cut short says nothing about a card
    // missing from it: keep its item open.
    let sessions: Vec<SessionSeen> = rows
        .iter()
        .filter(|(_, held)| held.complete)
        .filter(|(row, _)| {
            matches!(
                row.state,
                AssistantState::Waiting
                    | AssistantState::Ready
                    | AssistantState::Working
                    | AssistantState::Paused
                    | AssistantState::Failed
                    | AssistantState::Ended
            )
        })
        .map(|(row, _)| SessionSeen {
            session: row.id.clone(),
            // Ended by the owner: its cards will never be answered, which is not an answer.
            ended: row.state == AssistantState::Ended,
        })
        .collect();
    let mut hasher = DefaultHasher::new();
    (&sessions, &cards).hash(&mut hasher);
    let fingerprint = hasher.finish();
    let last = || {
        shared
            .inbox_cards
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    };
    let attempts = shared.inbox_attempts.load(Ordering::Acquire);
    if attempts == 0 && *last() == Some(fingerprint) {
        return Ok(());
    }
    // Not held across the engine: a pass waiting on the store must not stall another reader's
    // rows. Two passes at once write the same changes, and the engine skips unchanged ones.
    let engine = shared.engine()?;
    engine.inbox_session_cards(&sessions, &cards)?;
    *last() = Some(fingerprint);
    if attempts != 0 {
        let ended: Vec<&str> = sessions
            .iter()
            .filter(|seen| seen.ended)
            .map(|seen| seen.session.as_str())
            .collect();
        settle_attempts(shared, &engine, &ended, attempts)?;
    }
    Ok(())
}

/// Ask each attempt's host what became of it, by its exact card and epoch.
fn settle_attempts(
    shared: &Shared,
    engine: &corral_engine::Engine,
    ended: &[&str],
    seen: u64,
) -> Result<()> {
    let open = engine.store.inbox_open_attempts()?;
    for (session, card, attempt) in &open {
        let end = match crate::sessions::forward::plan_status(shared, session, card) {
            Ok(done) => done.plan_status.and_then(|status| {
                if status.host != attempt.host {
                    // A new host instance never carried this attempt out.
                    return Some(AttemptEnd::NotStarted);
                }
                if status.started.as_deref() == Some(attempt.epoch.as_str()) {
                    return Some(AttemptEnd::Started);
                }
                let failed = status
                    .failures
                    .iter()
                    .any(|failure| failure.epoch == attempt.epoch);
                let silent = !status.open
                    && !status.pending
                    && jiff::Timestamp::now().duration_since(attempt.at) > ATTEMPT_GRACE;
                (failed || silent).then_some(AttemptEnd::NotStarted)
            }),
            // Only an ended session's silence settles it; an unreadable live host says nothing.
            Err(_) => ended
                .contains(&session.as_str())
                .then_some(AttemptEnd::Ended),
        };
        if let Some(end) = end {
            engine.inbox_attempt_settled(session, card, &attempt.host, &attempt.epoch, end)?;
            // A dropped attempt leaves its card for the next pass to settle.
            *shared
                .inbox_cards
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = None;
        }
    }
    // An attempt recorded since `seen` was read moved the counter: it stays for the next pass.
    if open.is_empty() || engine.store.inbox_open_attempts()?.is_empty() {
        let _ =
            shared
                .inbox_attempts
                .compare_exchange(seen, 0, Ordering::AcqRel, Ordering::Acquire);
    }
    Ok(())
}

/// Record the outcome of a card whose host took this request's own answer; a dismissal, a
/// stale card or a status another answer left behind records nothing.
pub(crate) fn answered(
    shared: &Shared,
    session: &crate::sessions::Session,
    card: &str,
    answers: &[CardAnswer],
    dismiss: bool,
    reply: &SessionCardAnswered,
) -> Result<()> {
    // A dismissal is never an answer, whatever the host does with it.
    if dismiss || reply.accepted != Some(true) {
        return Ok(());
    }
    let choices: Vec<String> = answers
        .iter()
        .flat_map(|answer| answer.options.iter().cloned())
        .collect();
    let text = answers
        .iter()
        .filter_map(|answer| answer.text.as_deref())
        .collect::<Vec<_>>()
        .join("; ");
    let text = Some(text.as_str()).filter(|text| !text.is_empty());
    // The resolved session: an alias (`quick`, `T-1/R1`) names the same cards as its id.
    let scope = CardScope {
        project: crate::builds::project_of(shared, &session.id),
        task: session.task.clone(),
    };
    let session = session.id.as_str();
    let engine = shared.engine()?;
    match (
        reply.status.as_str(),
        &reply.approval_host,
        &reply.approval_epoch,
    ) {
        // `started` is an exit or plan the host accepted and carries out.
        ("delivered" | "answered" | "started", _, _) => {
            engine.inbox_card_answered(session, card, &choices, text, &scope)?;
        }
        // A plan approval being prepared can still fail: kept as this attempt until the host
        // reports how it ended.
        ("preparing", Some(host), Some(epoch)) => {
            if engine
                .inbox_card_attempt(session, card, host, epoch, &choices, text, &scope)?
                .is_some()
            {
                shared.inbox_attempts.fetch_add(1, Ordering::AcqRel);
            }
        }
        _ => {}
    }
    Ok(())
}
