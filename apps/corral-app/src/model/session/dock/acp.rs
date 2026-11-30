//! An ACP harness's question (elicitation), answered as an ordinary owner question but on its
//! own guard, apart from permission requests: a card is a harness question only by its kind
//! (`Question`) and its id (`acp-question:`), never by its title. It is answerable only on a
//! connection with `acp.workbench.v1`, while the host's live state still briefs it and its
//! `questions` capability is available, and only in the shape the host can deliver: one
//! question with at most eight distinct choices or free text of at most 1 KiB. This device
//! sends one answer or one decline per card and never another, whatever came back.

use std::collections::BTreeSet;

use corral_protocol::app::ACP_WORKBENCH_V1;
use corral_protocol::detail::{CardKind, CardQuestion, SessionCard};
use corral_protocol::session_host::CardAnswer;

use crate::model::Id;
use crate::model::daemon::{Feed, Link, Operation};
use crate::model::effect::Effect;
use crate::model::hue::Hue;
use crate::model::session::{Cx, Host, State, Ui};

use super::{CardDraft, DockAction, card, send, sending};

pub(in crate::model::session) const QUESTION_PREFIX: &str = "acp-question:";
/// The longest typed answer the host delivers, in bytes.
pub(in crate::model::session) const MAX_TEXT: usize = 1024;
const MAX_CHOICES: usize = 8;
/// Settled cards remembered per session; a new request has a new id.
const REMEMBERED: usize = 64;

/// Whether card `id` of `session` takes the harness question guard: every question of an ACP
/// session, and any card whose id names it a harness question.
pub(in crate::model::session) fn governed(feed: &Feed, session: &str, id: &str) -> bool {
    id.starts_with(QUESTION_PREFIX) || crate::model::agents::is_acp(feed, session)
}

/// Whether the read card's shape is one the host can take an answer to.
fn deliverable(card: &SessionCard) -> bool {
    let [question] = card.questions.as_slice() else {
        return false;
    };
    let ids: BTreeSet<&str> = question.options.iter().map(|o| o.id.as_str()).collect();
    !question.multi
        && !question.note_on_picks
        && question.options.len() <= MAX_CHOICES
        && ids.len() == question.options.len()
        && (question.options.is_empty() == question.free_text)
}

/// Why this app never answers the governed card `id` from this connection: no workbench, an id
/// that does not name a harness question, an answer already sent from this device. None for a
/// card that is not governed.
pub(in crate::model::session) fn refused(cx: &Cx<'_>, id: &str) -> Option<String> {
    if !governed(cx.feed, cx.id.as_str(), id) {
        return None;
    }
    if !cx.feed.capable(ACP_WORKBENCH_V1) {
        return Some("this connection cannot answer harness questions".into());
    }
    if !id.starts_with(QUESTION_PREFIX) {
        return Some("this app cannot answer this kind of card".into());
    }
    if cx.ui.dock.permission_settled.contains(id) {
        return Some("this device already answered; nothing more is sent".into());
    }
    None
}

/// Why the governed card `id` cannot be answered now; none for a card that is not governed or
/// that can be.
pub(in crate::model::session) fn unavailable(cx: &Cx<'_>, id: &str) -> Option<String> {
    if !governed(cx.feed, cx.id.as_str(), id) {
        return None;
    }
    if let Some(why) = refused(cx, id) {
        return Some(why);
    }
    if cx.feed.link != Link::Up || cx.host != Host::Running {
        return Some("the live host must be running to take an answer".into());
    }
    let Some(state) = cx.state.filter(|state| {
        state
            .cards
            .iter()
            .any(|brief| brief.id == id && brief.kind == CardKind::Question)
    }) else {
        return Some("this question no longer waits".into());
    };
    match state.can.iter().find(|entry| entry.id == "questions") {
        Some(entry) => {
            if let Some(why) = &entry.unavailable {
                return Some(super::super::acp_permission::literal(why));
            }
        }
        None => return Some("the host is not accepting harness questions".into()),
    }
    match card(cx.feed, cx.id.as_str(), id) {
        Some(card) if card.kind != CardKind::Question || !deliverable(card) => {
            Some("the harness asked in a form this app cannot answer".into())
        }
        _ => None,
    }
}

/// Why typed `text` (as sent, trimmed and nonempty) is outside what the host takes for
/// `question`: at most 1 KiB, and within the asker's bounds in Unicode scalar values (at least
/// one when it set no minimum). None when the host takes it.
fn out_of_bounds(question: &CardQuestion, text: &str) -> Option<String> {
    if text.len() > MAX_TEXT {
        return Some("Longer than 1 KiB; shorten it to send".into());
    }
    let chars = text.chars().count();
    let count = |bound: u32| usize::try_from(bound).unwrap_or(usize::MAX);
    let least = question.min_chars.unwrap_or(1).max(1);
    if chars < count(least) {
        return Some(format!("At least {least} characters; add more to send"));
    }
    match question.max_chars {
        Some(most) if chars > count(most) => {
            Some(format!("At most {most} characters; shorten it to send"))
        }
        _ => None,
    }
}

/// Why the draft's typed answer to the harness question `card` would not be taken by the host,
/// so Send stays off: none for a choice, no text yet, or text the host takes.
pub(in crate::model::session) fn text_bound(
    card: &SessionCard,
    draft: &CardDraft,
) -> Option<String> {
    let question = card.questions.first()?;
    let text = draft.text(0).trim();
    (draft.picks(0).is_empty() && question.free_text && !text.is_empty())
        .then(|| out_of_bounds(question, text))
        .flatten()
}

/// The one answer the draft gives: one offered choice, or nonempty text the host takes
/// ([`out_of_bounds`]).
fn answer(card: &SessionCard, draft: &CardDraft) -> Result<CardAnswer, String> {
    let question = card.questions.first().ok_or("the question is not here")?;
    let picks = draft.picks(0);
    let text = draft.text(0).trim();
    match picks {
        [pick] if text.is_empty() => question
            .options
            .iter()
            .any(|option| option.id == *pick && option.unavailable.is_none())
            .then(|| CardAnswer {
                options: vec![pick.clone()],
                text: None,
            })
            .ok_or_else(|| "that choice is no longer offered".into()),
        [] if question.free_text && !text.is_empty() => match out_of_bounds(question, text) {
            Some(why) => Err(why),
            None => Ok(CardAnswer {
                options: Vec::new(),
                text: Some(text.to_owned()),
            }),
        },
        _ => Err("choose one answer first".into()),
    }
}

/// Reads the settled reply to this device's answer to card `id`. Only a harness question that
/// corrald or the host definitively refused (a typed refusal: nothing was taken, the question
/// still waits) is answerable again, so the owner can correct the answer or decline; a reply,
/// or an outcome that is unconfirmed or unknown, keeps it settled and nothing is sent again.
pub(in crate::model::session) fn answered(ui: &mut Ui, id: &str, operation: &Operation) {
    if question_id(id) && operation.refusal.is_some() {
        ui.dock.permission_settled.remove(id);
    }
}

fn settle(ui: &mut Ui, id: &str) {
    let settled = &mut ui.dock.permission_settled;
    if settled.len() >= REMEMBERED
        && let Some(older) = settled.iter().next().cloned()
    {
        settled.remove(&older);
    }
    settled.insert(id.to_owned());
}

/// Sends this device's one answer (`decline`: its one decline) to the harness question `id`,
/// or says why nothing was sent.
pub(in crate::model::session) fn respond(
    state: &mut State,
    session: &Id,
    id: &str,
    decline: bool,
    feed: &Feed,
) -> Vec<Effect> {
    let ui = state.ui(session.as_str());
    if sending(ui, feed, id) {
        return Vec::new();
    }
    let facts = crate::model::session::Facts::of(feed, session);
    let env = crate::model::effect::Env {
        conn: crate::model::effect::Conn::Healthy,
        form: crate::model::nav::Form::Desktop,
    };
    let cx = Cx::new(feed, ui, session, env, &facts);
    let sent = match unavailable(&cx, id) {
        Some(why) => Err(why),
        None if decline => Ok(Vec::new()),
        None => match card(feed, session.as_str(), id) {
            Some(card) => {
                let draft = ui.dock.drafts.get(id).cloned().unwrap_or_default();
                answer(card, &draft).map(|answer| vec![answer])
            }
            None => Err("the question is not read yet".to_owned()),
        },
    };
    match sent {
        Ok(answers) => {
            settle(state.ui_mut(session), id);
            send(state, session, id, answers, decline)
        }
        Err(why) => {
            let what = if decline { "Decline" } else { "Answer" };
            state.ui_mut(session).notices.push(
                Hue::Held,
                format!("{what} not sent: {why}"),
                feed.now,
            );
            Vec::new()
        }
    }
}

/// A harness question's id never names a permission request, whatever kind it is briefed as.
pub(in crate::model::session) fn question_id(id: &str) -> bool {
    id.starts_with(QUESTION_PREFIX)
}

/// A card answered only on this guard: one whose id names a harness question, or a question of
/// an ACP session.
fn harness_question(feed: &Feed, session: &Id, id: &str) -> bool {
    question_id(id)
        || (super::kind(feed, session.as_str(), id) == Some(CardKind::Question)
            && governed(feed, session.as_str(), id))
}

/// The card an action that answers names, and whether it declines (`Some(true)`), answers
/// (`Some(false)`) or would answer on a generic path (`None`).
fn answering(action: &DockAction) -> Option<(&Id, &str, Option<bool>)> {
    match action {
        DockAction::Submit { session, card } => Some((session, card, Some(false))),
        DockAction::Dismiss { session, card } => Some((session, card, Some(true))),
        DockAction::Choose { session, card, .. } | DockAction::Own { session, card } => {
            Some((session, card, None))
        }
        _ => None,
    }
}

/// Whether `action` answers a harness question, which takes it on this guard ([`route`]).
pub(super) fn routes(action: &DockAction, feed: &Feed) -> bool {
    answering(action).is_some_and(|(session, id, _)| harness_question(feed, session, id))
}

/// A harness question's dock action instead of the generic paths: Send gives its one answer,
/// Dismiss its one decline, and a docked choice or own-words mode never answers it.
pub(super) fn route(state: &mut State, action: &DockAction, feed: &Feed) -> Vec<Effect> {
    match answering(action) {
        Some((session, id, Some(decline))) => respond(state, session, id, decline, feed),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
