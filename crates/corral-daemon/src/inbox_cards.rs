//! The owner's Inbox for questions a session host holds as live cards (`docs/guide/inbox.md`):
//! the chats' and builds' current questions become items as their rows are read, and a card
//! answered through `session.card.answer` keeps the outcome its host confirmed. A task run's
//! question is the task's block, bound to its card by the engine's sync.
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::atomic::{AtomicU64, Ordering},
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

/// Whether answer attempts may wait for their host's word, safe for overlapping passes: every
/// recorded attempt takes a new generation that is never reused, and a pass that found none
/// open marks only the generation it read as checked. A stale pass can never hide a newer
/// attempt, and a new daemon starts with one unchecked generation, since attempts kept before
/// a restart are in the store.
#[derive(Debug)]
pub(crate) struct AttemptHint {
    recorded: AtomicU64,
    checked: AtomicU64,
}

impl Default for AttemptHint {
    fn default() -> Self {
        Self {
            recorded: AtomicU64::new(1),
            checked: AtomicU64::new(0),
        }
    }
}

impl AttemptHint {
    /// The generation a pass should check, if any is unchecked; read before the store.
    pub(crate) fn pending(&self) -> Option<u64> {
        let recorded = self.recorded.load(Ordering::Acquire);
        (recorded > self.checked.load(Ordering::Acquire)).then_some(recorded)
    }

    /// An attempt was just persisted.
    pub(crate) fn record(&self) {
        self.recorded.fetch_add(1, Ordering::AcqRel);
    }

    /// A pass that read `generation` found no attempt open.
    pub(crate) fn checked_through(&self, generation: u64) {
        self.checked.fetch_max(generation, Ordering::AcqRel);
    }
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
    let attempts = shared.inbox_attempts.pending();
    if attempts.is_none() && *last() == Some(fingerprint) {
        return Ok(());
    }
    // Not held across the engine: a pass waiting on the store must not stall another reader's
    // rows. Two passes at once write the same changes, and the engine skips unchanged ones.
    let engine = shared.engine()?;
    engine.inbox_session_cards(&sessions, &cards)?;
    *last() = Some(fingerprint);
    if let Some(generation) = attempts {
        let ended: Vec<&str> = sessions
            .iter()
            .filter(|seen| seen.ended)
            .map(|seen| seen.session.as_str())
            .collect();
        settle_attempts(shared, &engine, &ended, generation)?;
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
    // An attempt recorded since `seen` was read took a later generation: it stays unchecked.
    if open.is_empty() || engine.store.inbox_open_attempts()?.is_empty() {
        shared.inbox_attempts.checked_through(seen);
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
    // Workbench history needs only the outcome (and any selected option), not a second
    // durable copy of free text the owner sent to the harness.
    let text = (!card.starts_with(crate::sessions::acp::QUESTION_PREFIX)).then(|| {
        answers
            .iter()
            .filter_map(|answer| answer.text.as_deref())
            .collect::<Vec<_>>()
            .join("; ")
    });
    let text = text.as_deref().filter(|text| !text.is_empty());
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
                shared.inbox_attempts.record();
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::AttemptHint;

    /// Two overlapping passes both read the same generation and find nothing open; one marks
    /// it checked, an attempt is then recorded, and the other, stale, marks its generation
    /// checked too. The new attempt must stay pending.
    #[test]
    fn a_stale_pass_never_hides_a_newer_attempt() {
        let hint = AttemptHint::default();
        let first = hint.pending().expect("a new daemon checks the store once");
        let second = hint.pending().unwrap();
        hint.checked_through(first);
        assert_eq!(hint.pending(), None);
        hint.record();
        hint.checked_through(second);
        assert!(
            hint.pending().is_some(),
            "the attempt recorded meanwhile is not hidden"
        );
        let third = hint.pending().unwrap();
        hint.checked_through(third);
        assert_eq!(hint.pending(), None);
    }
}
