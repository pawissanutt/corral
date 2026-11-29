//! The owner's Inbox for questions a session host holds as live cards (`docs/guide/inbox.md`):
//! the chats' and builds' current questions become items as their rows are read, and a card
//! answered through `session.card.answer` keeps the answer its host confirmed. A task run's
//! question is the task's block, bound to its card by the engine's sync.
use std::hash::{DefaultHasher, Hash, Hasher};

use anyhow::Result;
use corral_engine::inbox::SessionCard;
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

/// Open an item for each card a chat or build holds and close those its session no longer
/// holds. Skips the engine while the rows hold the same cards as the last pass.
pub(crate) fn reconcile(shared: &Shared, rows: &[(AssistantRow, Vec<PendingCard>)]) -> Result<()> {
    let cards: Vec<SessionCard> = rows
        .iter()
        .flat_map(|(row, pending)| {
            pending.iter().map(move |pending| SessionCard {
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
    // A probe that failed or a host not running says nothing about the card: keep it open.
    let sessions: Vec<String> = rows
        .iter()
        .map(|(row, _)| row)
        .filter(|row| {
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
        .map(|row| row.id.clone())
        .collect();
    let mut hasher = DefaultHasher::new();
    (&sessions, &cards).hash(&mut hasher);
    let fingerprint = hasher.finish();
    let mut last = shared
        .inbox_cards
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if *last == Some(fingerprint) {
        return Ok(());
    }
    shared.engine()?.inbox_session_cards(&sessions, &cards)?;
    *last = Some(fingerprint);
    Ok(())
}

/// Record the outcome of a card the host confirmed as answered; a dismissal, a stale or an
/// already answered card answers nothing and records nothing.
pub(crate) fn answered(
    shared: &Shared,
    session: &str,
    card: &str,
    answers: &[CardAnswer],
    reply: &SessionCardAnswered,
) -> Result<()> {
    // `started` and `preparing` are an exit or plan review the host accepted and carries out.
    if !matches!(
        reply.status.as_str(),
        "delivered" | "answered" | "started" | "preparing"
    ) {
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
    shared.engine()?.inbox_card_answered(
        session,
        card,
        &choices,
        Some(text.as_str()).filter(|text| !text.is_empty()),
    )?;
    Ok(())
}
