//! The model a new Ask thread starts on, chosen before its first message. `quick` with no current
//! chat has no host, so no host catalog: its model list is the chat profiles corrald starts a
//! thread on (`assistant::models`, the Ask/Chat startup default first marked `default`). A choice
//! stays on this device with the draft (`PickerUi.start`) and starts nothing; the first
//! `session.send` names it (`SessionSend.profile`, `assistant.start_profile.v1`) and corrald
//! starts the thread on it or refuses the send, so a choice is never dropped for the default.
//! Without a choice the send names none and corrald's default applies. The workspace default and
//! other sessions are untouched; once the thread exists its own host picker takes over.

use corral_protocol::assistant::ASSISTANT_START_PROFILE_V1;

use super::picker::{Choice, PickRow, Picker, PickerAction, PickerKind, PickerUi};
use crate::model::Id;
use crate::model::assistant::{self, ModelChoice, QUICK};
use crate::model::daemon::Feed;
use crate::model::effect::Effect;
use crate::model::hue::Hue;
use crate::model::session::{Action, Cx, ReadState, State};

/// Whether `session` is a new quick thread whose daemon takes a start profile: none yet, or one
/// whose first launch failed (`AssistantRow.fresh`), so the restored draft can go out on a
/// revised choice.
pub fn offered(feed: &Feed, session: &str) -> bool {
    session == QUICK
        && assistant::row(feed, QUICK).is_none_or(|row| row.fresh)
        && feed.capable(ASSISTANT_START_PROFILE_V1)
}

/// The profile corrald holds for a quick thread whose launch failed.
fn failed_profile(feed: &Feed) -> Option<String> {
    assistant::row(feed, QUICK)
        .filter(|row| row.fresh)
        .and_then(|row| row.profile.clone())
}

/// The profile a new thread's composer shows: the choice, else the one a failed launch holds.
pub(crate) fn starts_on(feed: &Feed, ui: &PickerUi) -> Option<ModelChoice> {
    let name = chosen(feed, ui)
        .map(|model| model.name)
        .or_else(|| failed_profile(feed))?;
    assistant::models(feed)
        .into_iter()
        .find(|model| model.name == name)
}

/// The profile chosen here, while the configuration still lists it.
pub(crate) fn chosen(feed: &Feed, ui: &PickerUi) -> Option<ModelChoice> {
    let name = ui.start.as_deref()?;
    assistant::models(feed)
        .into_iter()
        .find(|model| model.name == name)
}

/// The profile a send to `quick` names: the owner's choice until Ask is keyed to the thread it
/// started, kept even when the configuration no longer lists it or a thread appeared meanwhile,
/// so corrald applies it or refuses the send rather than answering on another profile.
pub(crate) fn for_send(session: &str, ui: &PickerUi) -> Option<String> {
    (session == QUICK).then(|| ui.start.clone()).flatten()
}

/// Why a send naming a choice cannot go out: the daemon would ignore it.
pub(crate) fn send_blocked(feed: &Feed, profile: Option<&str>) -> Option<&'static str> {
    (profile.is_some() && !feed.capable(ASSISTANT_START_PROFILE_V1)).then_some(
        "This corrald cannot start a new thread on a chosen model; the choice is cleared, send again for the default",
    )
}

/// After a refused send to `quick` while corrald serves a thread there, or with a choice the
/// configuration no longer lists, the choice no longer applies: the composer shows what the next
/// send starts on (that thread's model, or the default).
pub(crate) fn settle_refused(feed: &Feed, session: &str, ui: &mut PickerUi) {
    let started = assistant::row(feed, QUICK).is_some_and(|row| !row.fresh);
    if session == QUICK && (started || chosen(feed, ui).is_none()) {
        ui.start = None;
    }
}

/// The profile the new thread starts on: the choice, else a failed launch's, else the default.
fn effective(feed: &Feed, ui: &PickerUi) -> Option<String> {
    chosen(feed, ui)
        .map(|model| model.name)
        .or_else(|| failed_profile(feed))
        .or_else(|| assistant::configured_profile(feed))
}

fn matches(model: &ModelChoice, filter: &str) -> bool {
    let haystack = format!("{} {}", model.name, model.model).to_lowercase();
    filter
        .to_lowercase()
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

/// The chat profiles, filtered, in `corral.toml`'s order.
pub(crate) fn choices(feed: &Feed, ui: &PickerUi, kind: PickerKind) -> Vec<Choice> {
    match kind {
        PickerKind::Model => assistant::models(feed)
            .into_iter()
            .filter(|model| matches(model, &ui.filter))
            .map(Choice::Profile)
            .collect(),
        PickerKind::Effort => Vec::new(),
    }
}

pub(crate) fn row(
    at: usize,
    model: &ModelChoice,
    session: &Id,
    current: bool,
    default: bool,
) -> PickRow {
    let mut marks = Vec::new();
    if current {
        marks.push("current");
    }
    if default {
        marks.push("default");
    }
    let effort = model.effort.as_deref().map_or_else(
        || "harness effort".to_owned(),
        |level| format!("effort {level}"),
    );
    PickRow {
        id: format!("pick-{at}"),
        label: model.name.clone(),
        model: model.model.clone(),
        provider: None,
        meta: format!("profile · {effort}"),
        marks,
        current,
        // Choosing the current row also replaces a choice the configuration no longer lists.
        action: Some(Action::Picker(PickerAction::Pick {
            session: session.clone(),
            model: model.name.clone(),
        })),
        favorite: None,
        star: None,
    }
}

/// The open list of a new thread.
pub(crate) fn picker(cx: &Cx<'_>, kind: PickerKind) -> Picker {
    let ui = &cx.ui.picker;
    let session = cx.id.clone();
    let current = effective(cx.feed, ui);
    let default = assistant::configured_profile(cx.feed);
    let all = choices(
        cx.feed,
        &PickerUi {
            filter: String::new(),
            ..ui.clone()
        },
        kind,
    );
    let shown = choices(cx.feed, ui, kind);
    let rows: Vec<PickRow> = shown
        .iter()
        .enumerate()
        .filter_map(|(at, choice)| match choice {
            Choice::Profile(model) => Some(row(
                at,
                model,
                &session,
                current.as_deref() == Some(model.name.as_str()),
                default.as_deref() == Some(model.name.as_str()),
            )),
            _ => None,
        })
        .collect();
    let at = (!rows.is_empty()).then(|| ui.at.min(rows.len() - 1));
    let filtering = !ui.filter.trim().is_empty();
    let note = match kind {
        PickerKind::Effort => Some("A new thread takes the effort of its profile.".to_owned()),
        PickerKind::Model if all.is_empty() => {
            Some("corral.toml lists no Pi profile to start a thread on.".to_owned())
        }
        PickerKind::Model if filtering && rows.is_empty() => {
            Some(format!("Nothing matches “{}”.", ui.filter.trim()))
        }
        PickerKind::Model => Some(
            "The first message starts the thread on this profile; the workspace default is unchanged."
                .to_owned(),
        ),
    };
    Picker {
        kind,
        title: "Model for the new thread".to_owned(),
        filter: ui.filter.clone(),
        count: filtering.then(|| format!("{} / {}", rows.len(), all.len())),
        scope: None,
        catalog: None,
        read: ReadState::NotRead,
        detail: at
            .and_then(|at| rows.get(at))
            .map(|row| format!("{} · {}", row.label, row.model)),
        rows,
        at,
        note,
        unavailable: None,
        favorites: None,
        close: Action::Picker(PickerAction::Close(session.clone())),
        session,
    }
}

fn choose(state: &mut State, session: &Id, profile: String) -> Vec<Effect> {
    let picker = &mut state.ui_mut(session).picker;
    picker.open = None;
    picker.start = Some(profile);
    Vec::new()
}

/// A new thread's picker action, or none for one the shared reducer runs (close, filter, step).
pub(crate) fn act(state: &mut State, action: &PickerAction, feed: &Feed) -> Option<Vec<Effect>> {
    let session = match action {
        PickerAction::Open { session, .. }
        | PickerAction::Choose(session)
        | PickerAction::Pick { session, .. }
        | PickerAction::Effort { session, .. }
        | PickerAction::CycleEffort(session)
        | PickerAction::NextModel { session, .. }
        | PickerAction::Favorite { session, .. } => session.clone(),
        _ => return None,
    };
    if !offered(feed, session.as_str()) {
        return None;
    }
    Some(match action {
        PickerAction::Open { kind, .. } => {
            let picker = &mut state.ui_mut(&session).picker;
            picker.open = Some(*kind);
            picker.filter.clear();
            picker.at = 0;
            picker.follow = None;
            Vec::new()
        }
        PickerAction::Choose(_) => {
            let ui = state.ui(session.as_str()).picker.clone();
            let Some(kind) = ui.open else {
                return Some(Vec::new());
            };
            let shown = choices(feed, &ui, kind);
            match shown.get(ui.at.min(shown.len().saturating_sub(1))) {
                Some(Choice::Profile(model)) => choose(state, &session, model.name.clone()),
                _ => Vec::new(),
            }
        }
        PickerAction::Pick { model, .. } => choose(state, &session, model.clone()),
        PickerAction::NextModel { delta, .. } => {
            let models = assistant::models(feed);
            if models.is_empty() {
                return Some(Vec::new());
            }
            let ui = state.ui(session.as_str()).picker.clone();
            let len = models.len();
            let at = effective(feed, &ui)
                .and_then(|name| models.iter().position(|model| model.name == name))
                .map_or(0, |at| {
                    (at + len).saturating_add_signed(isize::from(*delta)) % len
                });
            match models.get(at) {
                Some(model) => choose(state, &session, model.name.clone()),
                None => Vec::new(),
            }
        }
        PickerAction::Effort { .. } | PickerAction::CycleEffort(_) => {
            state.ui_mut(&session).notices.push(
                Hue::Neutral,
                "A new thread takes the effort of its profile",
                feed.now,
            );
            Vec::new()
        }
        _ => Vec::new(),
    })
}
