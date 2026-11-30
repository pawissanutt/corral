//! Owner decisions for an exact held ACP request. Never use the generic choice or text paths.

use corral_protocol::acp::{
    AcpPermissionChoice, AcpPermissionDecision, AcpPermissionReason, AcpPermissionReceipt,
};
use corral_protocol::detail::{CardKind, SessionCard};
use corral_protocol::session_host::{CardAnswer, SessionCardAnswered};

use crate::model::Id;
use crate::model::daemon::{Feed, Link, Operation};
use crate::model::effect::{Conn, Effect, Env};
use crate::model::hue::Hue;
use crate::model::nav::Form;

use super::choice::ChoiceOption;
use super::dock::{self, CardsRead, DockAction, Pending};
use super::{Action, Cx, Facts, Host, State, Ui};

pub(super) const TITLE: &str = "ACP permission request";
/// Said under a permission card whose action details were cut short.
pub const DETAILS_INCOMPLETE: &str =
    "Essential action details are incomplete; Allow once is unavailable.";

/// Quote untrusted text in a plain-text widget. Escape control and directional characters
/// without interpreting markup, URLs or multiline input as labels.
pub(super) fn literal(value: &str) -> String {
    format!("{value:?}")
}

pub(super) fn details(card: &SessionCard) -> String {
    let permission = card.permission.as_ref();
    let field = |value: Option<&str>| {
        value
            .filter(|v| !v.trim().is_empty())
            .map_or_else(|| "unknown".into(), literal)
    };
    let paths = permission
        .map(|p| &p.paths)
        .filter(|paths| !paths.is_empty())
        .map_or_else(
            || "unknown".into(),
            |paths| {
                paths
                    .iter()
                    .map(|path| field(Some(path)))
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        );
    format!(
        "Harness: {}\nAction: {}\nCommand: {}\nWorking directory: {}\nAffected paths: {paths}",
        field(permission.map(|p| p.harness.as_str())),
        field(permission.and_then(|p| p.action.as_deref())),
        field(permission.and_then(|p| p.command.as_deref())),
        field(permission.and_then(|p| p.cwd.as_deref())),
    )
}

fn offered(card: &SessionCard, choice: AcpPermissionChoice) -> bool {
    card.permission_choices()
        .is_some_and(|choices| choices.contains(&choice))
}

pub(super) fn unavailable(cx: &Cx<'_>, card: &str) -> Option<String> {
    // Permission and question cards are told apart by kind and id together, never by title: a
    // harness question never takes a permission answer.
    if dock::acp::question_id(card) {
        return Some("This card is a harness question, not a permission request".into());
    }
    if cx.feed.link != Link::Up || cx.host != Host::Running {
        return Some("The live host cannot take an answer".into());
    }
    if !cx.feed.capable(corral_protocol::app::ACP_SETTINGS_V1) {
        return Some("This connection does not support ACP permission answers".into());
    }
    if !cx.live.is_some_and(|live| live.acp_fresh) {
        return Some("Waiting for fresh ACP permission state".into());
    }
    if cx.ui.dock.permission_settled.contains(card)
        || cx.state.is_some_and(|s| {
            s.acp_permission_receipts
                .iter()
                .any(|receipt| receipt.card_id == card)
        })
    {
        return Some("This device cannot answer this request again. Check its receipt.".into());
    }
    let Some(state) = cx.state.filter(|s| {
        s.cards
            .iter()
            .any(|brief| brief.id == card && brief.kind == CardKind::Permission)
    }) else {
        return Some("This permission request no longer waits".into());
    };
    if stale_details(cx).is_some() {
        return Some("Permission details are stale; refresh before answering".into());
    }
    match state.can.iter().find(|entry| entry.id == "cards") {
        Some(entry) => entry.unavailable.as_deref().map(literal),
        None => Some("The host is not accepting permission answers".into()),
    }
}

pub(super) fn stale_details(cx: &Cx<'_>) -> Option<CardsRead> {
    let target = corral_protocol::detail::DetailRef::SessionCards {
        id: cx.id.to_string(),
    };
    let cache = cx.feed.detail(&target)?;
    (cache.stale || cache.error.is_some()).then(|| CardsRead {
        words: if cache.loading {
            "Refreshing permission details…"
        } else {
            "Permission details are stale"
        }
        .into(),
        hue: Hue::Held,
        retry: (!cache.loading && cx.feed.link == Link::Up).then_some(Action::Refresh(target)),
    })
}

pub(super) fn pending(ui: &Ui, card: &str) -> bool {
    ui.dock
        .pending
        .values()
        .any(|p| matches!(p, Pending::Permission { card: id, .. } if id == card))
}

pub(super) fn options(cx: &Cx<'_>, card: &SessionCard, enabled: bool) -> Vec<ChoiceOption> {
    [AcpPermissionChoice::AllowOnce, AcpPermissionChoice::Deny]
        .into_iter()
        .enumerate()
        .map(|(i, choice)| {
            let offered = offered(card, choice);
            ChoiceOption {
                id: format!("opt-{}-{i}", card.id),
                option: choice.id().into(),
                number: i + 1,
                label: choice.label().into(),
                detail: None,
                unavailable: (!offered).then(|| match choice {
                    AcpPermissionChoice::AllowOnce if card.body_more => {
                        "essential action details are incomplete".into()
                    }
                    _ => "the host did not offer this as an exact answer".into(),
                }),
                needs_text: None,
                destructive: false,
                chosen: false,
                action: (enabled && offered).then(|| {
                    Action::Dock(DockAction::ChoosePermission {
                        session: cx.id.clone(),
                        card: card.id.clone(),
                        option: choice.id().into(),
                    })
                }),
            }
        })
        .collect()
}

pub(super) fn choose(
    state: &mut State,
    session: &Id,
    id: &str,
    option: &str,
    feed: &Feed,
) -> Vec<Effect> {
    let ui = state.ui(session.as_str());
    if pending(ui, id) {
        return Vec::new();
    }
    let facts = Facts::of(feed, session);
    let cx = Cx::new(
        feed,
        ui,
        session,
        Env {
            conn: Conn::Healthy,
            form: Form::Desktop,
        },
        &facts,
    );
    let allowed = AcpPermissionChoice::from_id(option).is_some_and(|choice| {
        ui.dock.opened.contains(id)
            && dock::card(feed, session.as_str(), id).is_some_and(|card| offered(card, choice))
    });
    if let Some(why) = unavailable(&cx, id)
        .or_else(|| (!allowed).then(|| "The exact answer is not available for this card".into()))
    {
        state.ui_mut(session).notices.push(
            Hue::Held,
            format!("Permission answer not sent: {why}"),
            feed.now,
        );
        return Vec::new();
    }
    let effects = dock::send(
        state,
        session,
        id,
        vec![CardAnswer {
            options: vec![option.into()],
            text: None,
        }],
        false,
    );
    if let [Effect::SessionCardAnswer { key, .. }] = effects.as_slice() {
        state.ui_mut(session).dock.pending.insert(
            key.clone(),
            Pending::Permission {
                card: id.into(),
                allow: option == "allow_once",
            },
        );
    }
    effects
}

pub(super) fn settled(ui: &mut Ui, card: String, allow: bool, operation: &Operation, now: u64) {
    // Don't retry an answer even if the connection failed before its outcome could be seen.
    // A new request must have a different card ID.
    let settled = &mut ui.dock.permission_settled;
    if settled.len() >= 64
        && let Some(older) = settled.iter().next().cloned()
    {
        settled.remove(&older);
    }
    settled.insert(card);
    let (hue, words) = match dock::refusal(operation) {
        Some(why) => (
            Hue::Held,
            format!("Permission answer not confirmed: {}", literal(&why)),
        ),
        None => match operation
            .decode::<SessionCardAnswered>()
            .as_ref()
            .map(|r| r.status.as_str())
        {
            Some("answered") => (
                Hue::Neutral,
                format!(
                    "Permission answer recorded: {}",
                    if allow { "Allow once" } else { "Deny" }
                ),
            ),
            Some("expired") => (
                Hue::Held,
                "Permission request expired; no answer was taken".into(),
            ),
            Some("missing") => (
                Hue::Held,
                "Permission request no longer waits; no answer was taken".into(),
            ),
            _ => (
                Hue::Held,
                "Permission answer outcome unavailable; do not retry this request".into(),
            ),
        },
    };
    ui.notices.push(hue, words, now);
}

pub(super) fn receipt(receipt: &AcpPermissionReceipt) -> String {
    let decision = match receipt.decision {
        AcpPermissionDecision::AllowOnce => "Allowed once",
        AcpPermissionDecision::Denied => "Denied",
        AcpPermissionDecision::Expired => "Expired",
        AcpPermissionDecision::Other => "Outcome unknown",
    };
    let reason = match receipt.reason {
        AcpPermissionReason::Owner => "owner decision",
        AcpPermissionReason::Unattended => "no attending owner",
        AcpPermissionReason::DetailsUnavailable => "incomplete action details",
        AcpPermissionReason::RequestLimit => "request limit reached",
        AcpPermissionReason::DuplicateRequest => "duplicate request",
        AcpPermissionReason::Timeout => "answer timed out",
        AcpPermissionReason::Cancelled => "turn cancelled",
        AcpPermissionReason::Shutdown => "host stopped",
        AcpPermissionReason::AgentLost => "agent disconnected",
        AcpPermissionReason::TurnEnded => "turn ended",
        AcpPermissionReason::Other => "reason unknown",
    };
    format!(
        "Permission receipt · {decision} ({reason}) · turn {} · {}",
        receipt.turn,
        literal(&receipt.timestamp)
    )
}
