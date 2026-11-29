//! The owner's Inbox for questions a session host holds as live cards (`docs/guide/inbox.md`):
//! the chats' and builds' current questions become items as their rows are read, and a card
//! answered through `session.card.answer` keeps the answer its host confirmed. A task run's
//! question is the task's block, bound to its card by the engine's sync.
use std::hash::{DefaultHasher, Hash, Hasher};

use anyhow::Result;
use corral_engine::inbox::SessionCard;
use corral_protocol::{
    rows::{AssistantKind, AssistantRow, AssistantState},
    session_host::{CardAnswer, SessionCardAnswered},
};

use crate::state::Shared;

/// Open an item for each card a waiting chat or build shows and close those its session no
/// longer shows. Skips the engine while the rows show the same cards as the last pass.
pub(crate) fn reconcile(shared: &Shared, rows: &[AssistantRow]) -> Result<()> {
    let cards: Vec<SessionCard> = rows
        .iter()
        .filter(|row| row.state == AssistantState::Waiting)
        .filter_map(|row| {
            Some(SessionCard {
                session: row.id.clone(),
                card: row.question_id.clone()?,
                approval: false,
                project: None,
                task: row.focus.clone(),
                title: format!("{} asks you", row.title),
                // A chat's question is the host's own words, approvals already reduced to
                // their kind; a build's card title is not, so it stays on the card.
                summary: (row.kind != AssistantKind::Build)
                    .then(|| row.wait.as_ref().map(|wait| wait.text.clone()))
                    .flatten(),
            })
        })
        .collect();
    // A probe that failed or a host not running says nothing about the card: keep it open.
    let sessions: Vec<String> = rows
        .iter()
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
    if !matches!(reply.status.as_str(), "delivered" | "answered") {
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
