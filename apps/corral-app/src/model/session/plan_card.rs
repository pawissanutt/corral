//! A board-plan confirmation's whole text. Its card is clipped to a bounded frame, which can cut
//! off routing menu entries and task predictions; while the card is clipped the dock reads the
//! whole text from the host (`BuildPlanCard`, paged, joined in offset order) and shows it in the
//! card's place, so the owner reads everything before choosing File, without another step.

use corral_protocol::detail::{CardKind, DetailBody, DetailRef, SessionCard};

use crate::model::daemon::Feed;
use crate::model::hue::Hue;

use super::dock::{self, CardsRead};
use super::tabs::load;
use super::{Action, Can, Cx, Host};

/// The host part the whole text is served by.
const CAPABILITY: &str = "board_plan_card";

pub fn target(session: &str, card: &str) -> DetailRef {
    DetailRef::BuildPlanCard {
        id: session.to_owned(),
        card: card.to_owned(),
    }
}

/// The whole text of `card`, once every byte of it has been read and its last read did not
/// fail: a failed reread must not pass an older text off as current.
pub(super) fn whole<'f>(feed: &'f Feed, session: &str, card: &str) -> Option<&'f str> {
    let cache = feed
        .detail(&target(session, card))
        .filter(|cache| cache.error.is_none())?;
    match cache.body()? {
        DetailBody::BuildPlanTask(page)
            if page.key == card && page.offset == 0 && page.body.len() as u64 == page.bytes =>
        {
            Some(page.body.as_str())
        }
        _ => None,
    }
}

/// Clipped board-plan cards whose whole text is not read yet.
fn clipped<'a>(cx: &'a Cx<'_>) -> impl Iterator<Item = &'a str> + 'a {
    cx.state
        .map(|state| state.cards.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|brief| brief.kind == CardKind::BoardPlan)
        .filter(|brief| {
            dock::card(cx.feed, cx.id.as_str(), &brief.id).is_some_and(|card| card.body_more)
        })
        .filter(|brief| whole(cx.feed, cx.id.as_str(), &brief.id).is_none())
        .map(|brief| brief.id.as_str())
}

/// Whether corrald and the host can serve a confirmation's whole text: an older corrald
/// (without `route.preview.v1`) or host cannot, and filing then proceeds as before.
pub(super) fn servable(cx: &Cx<'_>) -> bool {
    cx.feed.capable(corral_protocol::app::ROUTE_PREVIEW_V1)
        && !matches!(cx.can(CAPABILITY), Can::Absent | Can::Unavailable(_))
}

/// The reads clipped board-plan confirmations need: each once, while the host serves them.
pub(super) fn fetches(cx: &Cx<'_>) -> Vec<Action> {
    if !servable(cx) {
        return Vec::new();
    }
    clipped(cx)
        .filter_map(|card| load(cx, Ok(target(cx.id.as_str(), card)), Some(CAPABILITY)))
        .collect()
}

/// Whether filing `card` waits: its whole text, routing included, can be read but is not yet.
/// A confirmation that cannot be read whole (an older corrald or host) does not wait.
pub(super) fn waits(feed: &Feed, session: &str, card: &SessionCard) -> bool {
    let served = feed
        .live
        .get(session)
        .and_then(|live| live.state.as_ref())
        .filter(|state| !state.can.is_empty())
        .is_none_or(|state| {
            state
                .can
                .iter()
                .any(|can| can.id == CAPABILITY && can.unavailable.is_none())
        });
    card.kind == CardKind::BoardPlan
        && card.body_more
        && served
        && feed.capable(corral_protocol::app::ROUTE_PREVIEW_V1)
        && whole(feed, session, &card.id).is_none()
}

pub(super) const WAITING: &str =
    "read the whole plan, routing included, before filing it; Not now leaves it pending";

/// Whether filing `card` waits, which `read` then says.
pub(super) fn unread(cx: &Cx<'_>, card: &str) -> bool {
    dock::card(cx.feed, cx.id.as_str(), card)
        .is_some_and(|card| waits(cx.feed, cx.id.as_str(), card))
}

/// Where the read of a clipped confirmation's whole text stands; `None` once read or unclipped.
pub(super) fn read(cx: &Cx<'_>, card: &str) -> Option<CardsRead> {
    clipped(cx).find(|id| *id == card)?;
    let target = target(cx.id.as_str(), card);
    if let Some(error) = cx
        .feed
        .detail(&target)
        .and_then(|cache| cache.error.as_ref())
    {
        let why = if error.message.is_empty() {
            error.code.as_str()
        } else {
            error.message.as_str()
        };
        return Some(CardsRead {
            words: format!(
                "The rest of this plan, routing included, could not be read ({why}); filing \
                 waits until it is."
            ),
            hue: Hue::Fail,
            retry: Some(Action::Refresh(target)),
        });
    }
    if !cx.feed.capable(corral_protocol::app::ROUTE_PREVIEW_V1) {
        return Some(CardsRead {
            words: "This corrald does not serve the rest of this plan; its terminal shows it."
                .into(),
            hue: Hue::Held,
            retry: None,
        });
    }
    let words = match cx.can(CAPABILITY) {
        Can::Absent => "This host does not serve the rest of this plan; its terminal shows it.",
        Can::Unavailable(_) => "The rest of this plan cannot be read now.",
        Can::Yes | Can::Unknown if cx.host != Host::Running => {
            "The rest of this plan can be read once the host runs."
        }
        Can::Yes | Can::Unknown => {
            "Reading the rest of this plan, routing included; filing waits until it is…"
        }
    };
    Some(CardsRead {
        words: words.into(),
        hue: Hue::Held,
        retry: None,
    })
}

#[cfg(test)]
mod tests {
    use corral_protocol::detail::BuildPlanTaskPage;
    use corral_protocol::session_state::SessionState;

    use super::super::questions_tests::{SESSION, answers, card, feed_with, option, question};
    use super::super::{Action, DockAction, State};
    use super::*;
    use crate::model::Id;
    use crate::model::daemon::{ClientError, DetailCache, detail_key};
    use crate::model::health::daemon_env;
    use crate::model::nav::Form;

    /// A clipped confirmation hid routing menu entries the owner never saw before filing: the
    /// docked card must hold File until its whole text is read, keep a failed read recoverable
    /// (its error and Retry show), then show the whole text in the card's place.
    #[test]
    fn a_clipped_board_plan_confirmation_waits_for_its_whole_text_and_recovers_a_failed_read() {
        let mut clipped = card(
            "board-1",
            CardKind::BoardPlan,
            vec![question(vec![option("file")], false)],
        );
        clipped.body = Some("Routing labels\ngeneral — Ordinary".into());
        clipped.body_more = true;
        let mut feed = feed_with(clipped, SessionState::default());
        feed.capabilities
            .insert(corral_protocol::app::ROUTE_PREVIEW_V1.into());
        feed.link = crate::model::daemon::Link::Up;
        let session = Id::from(SESSION);
        let mut state = State::default();
        state.act(
            Action::Dock(DockAction::Bring {
                session: session.clone(),
                card: "board-1".into(),
            }),
            &feed,
        );
        let choice = |feed: &Feed, state: &State| {
            super::super::page(feed, state, &session, daemon_env(feed, Form::Desktop))
                .dock
                .choice
                .expect("the docked confirmation")
        };
        let chosen = |shown: &super::super::choice::ChoiceCard| {
            shown.options.iter().any(|option| option.action.is_some())
        };
        let shown = choice(&feed, &state);
        assert!(shown.more && shown.read.is_some() && shown.inert.is_none() && !chosen(&shown));
        let file = Action::Dock(DockAction::Choose {
            session: session.clone(),
            card: "board-1".into(),
            option: "file".into(),
        });
        assert!(answers(&state.act(file, &feed)).is_empty());

        let target = target(SESSION, "board-1");
        let cached = |error, merged| DetailCache {
            transcript_seams: Default::default(),
            target: target.clone(),
            pages: Vec::new(),
            loading: false,
            stale: false,
            error,
            merged,
        };
        feed.details.insert(
            detail_key(&target),
            cached(
                Some(ClientError {
                    code: "unavailable".into(),
                    message: "host busy".into(),
                }),
                None,
            ),
        );
        let shown = choice(&feed, &state);
        let read = shown.read.clone().expect("the failed read");
        assert!(read.words.contains("host busy") && shown.inert.is_none() && !chosen(&shown));
        assert_eq!(read.retry, Some(Action::Refresh(target.clone())));

        let whole = "Routing labels\ngeneral — Ordinary\nui — Interface work";
        let page = DetailBody::BuildPlanTask(BuildPlanTaskPage {
            key: "board-1".into(),
            body: whole.into(),
            bytes: whole.len() as u64,
            offset: 0,
        });
        feed.details
            .insert(detail_key(&target), cached(None, Some(page)));
        let shown = choice(&feed, &state);
        assert_eq!(shown.body.as_deref(), Some(whole));
        assert!(!shown.more && shown.read.is_none() && chosen(&shown));
    }
}
