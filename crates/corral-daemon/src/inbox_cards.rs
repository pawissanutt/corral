//! The owner's Inbox for questions a session host holds as live cards (`docs/guide/inbox.md`):
//! the chats' and builds' current questions become items as their rows are read, and a card
//! answered through `session.card.answer` keeps the answer its host confirmed. A task run's
//! question is the task's block, bound to its card by the engine's sync.
use std::hash::{DefaultHasher, Hash, Hasher};

use anyhow::Result;
use corral_engine::inbox::{CardScope, SessionCard, SessionSeen};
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
    /// The answer attempts its host reports failed, as (host, epoch): a plan approval that
    /// was `preparing` and did not start.
    pub failed: Vec<(String, String)>,
}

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
        .map(|(row, held)| SessionSeen {
            session: row.id.clone(),
            // Ended by the owner: its cards will never be answered, which is not an answer.
            ended: row.state == AssistantState::Ended,
            failed: held.failed.clone(),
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
    if *last() == Some(fingerprint) {
        return Ok(());
    }
    // Not held across the engine: a pass waiting on the store must not stall another reader's
    // rows. Two passes at once write the same changes, and the engine skips unchanged ones.
    shared.engine()?.inbox_session_cards(&sessions, &cards)?;
    *last() = Some(fingerprint);
    Ok(())
}

/// Record the outcome of a card whose host took this request's own answer; a dismissal, a
/// stale card or a status another answer left behind records nothing.
pub(crate) fn answered(
    shared: &Shared,
    session: &str,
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
    // The session's project and focus, as a pass over its rows would find them.
    let scope = CardScope {
        project: crate::builds::project_of(shared, session),
        task: crate::assistant::focus_of(shared, session),
    };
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
            engine.inbox_card_attempt(session, card, host, epoch, &choices, text, &scope)?;
        }
        _ => {}
    }
    Ok(())
}
