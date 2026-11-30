//! ACP settings come from the watched host, never from the Pi picker or from inferred IDs.

use corral_protocol::acp::{AcpConfigOption, AcpSessionSettings, SessionAcpOption};
use corral_protocol::app::ACP_SETTINGS_V1;

use crate::model::Id;
use crate::model::daemon::{Feed, Link, Operation};
use crate::model::effect::{Conn, Effect, Env};
use crate::model::hue::Hue;
use crate::model::nav::Form;

use super::acp_permission::literal;
use super::dock::{Pending, refusal};
use super::{Action, Cx, Facts, Host, State, Ui};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpOptions {
    pub summary: String,
    pub mode: String,
    pub status: String,
    /// True when options are currently locked (turn running, stale, or unsupported).
    pub locked: bool,
    pub requested: Vec<String>,
    pub receipts: Vec<String>,
    pub options: Vec<AcpOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpOption {
    pub label: String,
    pub raw_id: String,
    pub current: String,
    pub current_id: String,
    /// Shown when the session's startup override for this category differs from the active value.
    pub startup_diff: Option<String>,
    pub values: Vec<AcpValue>,
    /// Why no value can be chosen, when none can.
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpValue {
    pub label: String,
    pub raw_id: String,
    /// The agent's current value for this option.
    pub current: bool,
    pub description: Option<String>,
    pub unavailable: Option<String>,
    pub action: Option<Action>,
}

fn catalog<'a>(cx: &Cx<'a>) -> Option<&'a AcpSessionSettings> {
    cx.state.and_then(|s| s.acp.as_ref())
}

fn unique<'a, T>(items: impl Iterator<Item = &'a T>) -> Option<&'a T> {
    let mut items = items;
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

fn config<'a>(settings: &'a AcpSessionSettings, id: &str) -> Option<&'a AcpConfigOption> {
    unique(settings.options.iter().filter(|option| option.id == id))
}

/// Sanitize untrusted ACP option text for plain display without Rust `Debug` quotes: replace
/// control and directional override characters and trim surrounding whitespace.
fn clean_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
            {
                '\u{FFFD}'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn display_name(name: &str, id: &str) -> String {
    let shown = clean_text(name);
    if shown.is_empty() {
        clean_text(id)
    } else {
        shown
    }
}

fn value_name(option: &AcpConfigOption, id: &str) -> String {
    unique(option.values.iter().filter(|value| value.id == id))
        .map_or_else(|| clean_text(id), |value| display_name(&value.name, id))
}

fn label(name: &str, id: &str) -> String {
    if name == id || name.trim().is_empty() {
        literal(id)
    } else {
        format!("{} ({})", literal(name), literal(id))
    }
}

fn value_label(option: &AcpConfigOption, id: &str) -> String {
    unique(option.values.iter().filter(|value| value.id == id)).map_or_else(
        || format!("{} (not uniquely advertised)", literal(id)),
        |value| label(&value.name, id),
    )
}

pub(super) fn mode(cx: &Cx<'_>) -> Option<String> {
    let Some(settings) = catalog(cx) else {
        return crate::model::agents::is_acp(cx.feed, cx.id.as_str())
            .then(|| "ACP mode: chosen and effective values not reported".into());
    };
    let mode = unique(
        settings
            .options
            .iter()
            .filter(|option| option.category.as_deref() == Some("mode")),
    );
    let chosen = match (&settings.requested.mode, mode) {
        (None, _) => "agent default (no startup override)".into(),
        (Some(id), Some(option)) => value_label(option, id),
        (Some(id), None) => format!(
            "{} (mode setting not advertised unambiguously)",
            literal(id)
        ),
    };
    let effective = mode.map_or_else(
        || "not reported (no unique mode setting)".into(),
        |option| value_label(option, &option.current_value),
    );
    let effective_label = if fresh(cx) {
        "effective"
    } else {
        "last reported effective"
    };
    Some(format!(
        "ACP mode · chosen: {chosen} · {effective_label}: {effective}"
    ))
}

/// The host is reachable and its option state is current.
fn fresh(cx: &Cx<'_>) -> bool {
    cx.feed.link == Link::Up
        && cx.host == Host::Running
        && cx.live.is_some_and(|live| live.acp_fresh)
}

/// A name or ID as one short plain line: control characters replaced, trimmed, cut to 48
/// characters, the ID standing in for a blank name. No quotes.
fn plain(name: &str, id: &str) -> String {
    fn clean(text: &str) -> String {
        let text: String = text
            .chars()
            .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
            .collect();
        let text = text.trim();
        let mut shown: String = text.chars().take(48).collect();
        if text.chars().nth(48).is_some() {
            shown.push('…');
        }
        shown
    }
    let shown = clean(name);
    if shown.is_empty() { clean(id) } else { shown }
}

/// One short line of the current mode, model and effort, and where a startup choice differs.
pub(super) fn summary(cx: &Cx<'_>) -> Option<String> {
    if !crate::model::agents::is_acp(cx.feed, cx.id.as_str()) {
        return None;
    }
    let Some(settings) = catalog(cx) else {
        return Some("ACP settings not reported".into());
    };
    let parts = [
        ("Mode", "mode", &settings.requested.mode),
        ("Model", "model", &settings.requested.model),
        ("Effort", "thought_level", &settings.requested.effort),
    ]
    .into_iter()
    .filter_map(|(label, category, requested)| {
        let option = unique(
            settings
                .options
                .iter()
                .filter(|option| option.category.as_deref() == Some(category)),
        )?;
        let name = unique(
            option
                .values
                .iter()
                .filter(|value| value.id == option.current_value),
        )
        .map_or("", |value| value.name.as_str());
        let mut part = format!("{label} {}", plain(name, &option.current_value));
        if let Some(id) = requested
            .as_deref()
            .filter(|id| *id != option.current_value)
        {
            part.push_str(&format!(" (requested {})", plain(id, id)));
        }
        Some(part)
    })
    .collect::<Vec<_>>()
    .join(" · ");
    Some(if fresh(cx) {
        parts
    } else {
        format!("Last reported · {parts}")
    })
}

fn unavailable(cx: &Cx<'_>) -> Option<String> {
    if cx.feed.link != Link::Up || cx.host != Host::Running {
        return Some("the ACP host is not reachable".into());
    }
    if !cx.feed.capable(ACP_SETTINGS_V1) {
        return Some("this connection does not support changing ACP options".into());
    }
    if !cx.live.is_some_and(|live| live.acp_fresh) {
        return Some("waiting for fresh ACP setting state".into());
    }
    if cx
        .ui
        .dock
        .pending
        .values()
        .any(|pending| matches!(pending, Pending::AcpOption { .. }))
    {
        return Some("a setting change is awaiting its reply".into());
    }
    if cx
        .ui
        .dock
        .acp_option_wait
        .as_ref()
        .is_some_and(|(id, old, generation)| {
            cx.live.and_then(|live| live.generation) == *generation
                && catalog(cx)
                    .and_then(|settings| config(settings, id))
                    .is_some_and(|opt| opt.current_value == *old)
        })
    {
        return Some("waiting for the live option catalog to catch up".into());
    }
    let Some(state) = cx.state else {
        return Some("live ACP settings not reported".into());
    };
    if state.open || state.paused || state.queue_total > 0 || !state.cards.is_empty() {
        return Some("the ACP session must be idle with no pending work".into());
    }
    match state.can.iter().find(|cap| cap.id == "acp_option") {
        Some(capability) => capability.unavailable.as_deref().map(literal),
        None => Some("the host has not reported an idle ACP option setter".into()),
    }
}

/// The most model values the selector lists; a longer catalog is not cut short silently.
const MODEL_VALUES_MAX: usize = 128;

/// Why `/model` on the ACP session `cx` reads has no model setting to open: none reported, none
/// or several with the model category, no values, more than the selector lists, or a connection
/// that cannot change options. A model is never guessed from an ID.
pub(super) fn model_unavailable(cx: &Cx<'_>) -> Option<String> {
    if !cx.feed.capable(ACP_SETTINGS_V1) {
        return Some("this connection does not support changing ACP options".into());
    }
    let Some(settings) = catalog(cx) else {
        return Some("the ACP host has not reported this agent's settings".into());
    };
    let mut models = settings
        .options
        .iter()
        .filter(|option| option.category.as_deref() == Some("model"));
    let Some(model) = models.next() else {
        return Some("this agent does not advertise a model setting".into());
    };
    if models.next().is_some() {
        return Some("this agent advertises more than one model setting".into());
    }
    if model.values.is_empty() {
        return Some("this agent's model setting offers no values".into());
    }
    (model.values.len() > MODEL_VALUES_MAX).then(|| {
        format!(
            "this agent offers {} models, more than Corral lists ({MODEL_VALUES_MAX})",
            model.values.len()
        )
    })
}

/// Opens the ACP settings in Details, where the model setting lists its values, or says why
/// there is none to choose from.
pub(super) fn open_model(state: &mut State, session: &Id, feed: &Feed) -> Vec<Effect> {
    let facts = Facts::of(feed, session);
    let cx = Cx::new(
        feed,
        state.ui(session),
        session,
        Env {
            conn: Conn::Healthy,
            form: Form::Desktop,
        },
        &facts,
    );
    let (hue, note) = match model_unavailable(&cx) {
        Some(why) => (Hue::Held, format!("No ACP model to choose: {why}")),
        None => {
            state.panel.open = Some(true);
            (
                Hue::Neutral,
                "Choose the model under ACP settings in Details".to_owned(),
            )
        }
    };
    state.ui_mut(session).notices.push(hue, note, feed.now);
    Vec::new()
}

pub(super) fn options(cx: &Cx<'_>) -> Option<AcpOptions> {
    let mode = mode(cx)?;
    let why = unavailable(cx);
    let locked = why.is_some();
    let options = catalog(cx).map_or_else(Vec::new, |settings| {
        settings
            .options
            .iter()
            .map(|option| {
                let values = option
                    .values
                    .iter()
                    .map(|value| {
                        let current = value.id == option.current_value;
                        let unavailable = if config(settings, &option.id).is_none()
                            || unique(option.values.iter().filter(|other| other.id == value.id))
                                .is_none()
                        {
                            Some("ambiguous agent option or value ID".into())
                        } else if current {
                            None
                        } else {
                            why.clone()
                        };
                        let action =
                            (unavailable.is_none() && !current).then(|| Action::AcpOption {
                                request: SessionAcpOption {
                                    id: cx.id.to_string(),
                                    config_id: option.id.clone(),
                                    value: value.id.clone(),
                                    expected_value: option.current_value.clone(),
                                },
                                generation: cx.live.and_then(|live| live.generation),
                                seen_seq: cx.live.and_then(|live| live.last_seq),
                            });
                        AcpValue {
                            label: display_name(&value.name, &value.id),
                            raw_id: clean_text(&value.id),
                            current,
                            description: value
                                .description
                                .as_deref()
                                .map(clean_text)
                                .filter(|desc| !desc.is_empty()),
                            unavailable,
                            action,
                        }
                    })
                    .collect::<Vec<AcpValue>>();
                let unavailable = if values.iter().any(|value| value.action.is_some()) {
                    None
                } else {
                    why.clone()
                };
                let startup = match option.category.as_deref() {
                    Some("mode") => settings.requested.mode.as_deref(),
                    Some("model") => settings.requested.model.as_deref(),
                    Some("thought_level") => settings.requested.effort.as_deref(),
                    _ => None,
                };
                let startup_diff = startup
                    .filter(|requested| *requested != option.current_value)
                    .map(|requested| format!("startup: {}", clean_text(requested)));
                AcpOption {
                    label: display_name(&option.name, &option.id),
                    raw_id: clean_text(&option.id),
                    current: value_name(option, &option.current_value),
                    current_id: clean_text(&option.current_value),
                    startup_diff,
                    values,
                    unavailable,
                }
            })
            .collect::<Vec<_>>()
    });
    let status = if options.is_empty() {
        "No supported ACP options reported".into()
    } else {
        why.map_or_else(
            || "Idle · ACP options can be changed".into(),
            |reason| format!("ACP options unavailable: {reason}"),
        )
    };
    let requested = catalog(cx).map_or_else(Vec::new, |settings| {
        [
            ("mode", "mode", &settings.requested.mode),
            ("model", "model", &settings.requested.model),
            ("effort", "thought_level", &settings.requested.effort),
        ]
        .into_iter()
        .filter_map(|(label, category, choice)| {
            let choice = choice.as_deref()?;
            let option = unique(
                settings
                    .options
                    .iter()
                    .filter(|option| option.category.as_deref() == Some(category)),
            );
            // Already surfaced inline on the matching option row when it differs.
            if option.is_some() {
                return None;
            }
            Some(format!(
                "Startup {label}: {} (not advertised)",
                clean_text(choice)
            ))
        })
        .collect()
    });
    let receipts = cx
        .state
        .into_iter()
        .flat_map(|state| state.acp_permission_receipts.iter().rev())
        .map(|receipt| {
            format!(
                "{} · request {}",
                super::acp_permission::receipt(receipt),
                clean_text(&receipt.card_id)
            )
        })
        .collect();
    let summary = summary(cx).unwrap_or_else(|| "ACP settings not reported".into());
    Some(AcpOptions {
        summary,
        mode,
        status,
        locked,
        requested,
        receipts,
        options,
    })
}

pub(super) fn set(
    state: &mut State,
    request: SessionAcpOption,
    generation: Option<u32>,
    seen_seq: Option<u64>,
    feed: &Feed,
) -> Vec<Effect> {
    let session = Id::from(request.id.as_str());
    let facts = Facts::of(feed, &session);
    let cx = Cx::new(
        feed,
        state.ui(&session),
        &session,
        Env {
            conn: Conn::Healthy,
            form: Form::Desktop,
        },
        &facts,
    );
    let why = unavailable(&cx).or_else(|| {
        if cx.live.and_then(|live| live.generation) != generation
            || cx.live.and_then(|live| live.last_seq) != seen_seq
        {
            return Some("the live session changed; choose again from the current catalog".into());
        }
        let option = catalog(&cx).and_then(|settings| config(settings, &request.config_id));
        match option {
            None => Some("the setting is no longer uniquely advertised".into()),
            Some(option) if option.current_value != request.expected_value => {
                Some("the current value changed; choose again from the live catalog".into())
            }
            Some(option) if option.current_value == request.value => {
                Some("this is already the current value".into())
            }
            Some(option)
                if unique(
                    option
                        .values
                        .iter()
                        .filter(|value| value.id == request.value),
                )
                .is_none() =>
            {
                Some("the value is not uniquely advertised".into())
            }
            _ => None,
        }
    });
    if let Some(why) = why {
        state.ui_mut(&session).notices.push(
            Hue::Held,
            format!("ACP setting not changed: {why}"),
            feed.now,
        );
        return Vec::new();
    }
    let key = state.ids.next_id();
    state.ui_mut(&session).dock.pending.insert(
        key.clone(),
        Pending::AcpOption {
            request: request.clone(),
            generation,
        },
    );
    vec![Effect::SessionAcpOption { key, request }]
}

pub(super) fn settled(
    ui: &mut Ui,
    request: SessionAcpOption,
    generation: Option<u32>,
    operation: &Operation,
    now: u64,
) {
    if let Some(why) = refusal(operation) {
        ui.notices.push(
            Hue::Held,
            format!("ACP option change not confirmed: {}", literal(&why)),
            now,
        );
        return;
    }
    if operation
        .decode::<AcpSessionSettings>()
        .is_some_and(|settings| {
            config(&settings, &request.config_id)
                .is_some_and(|option| option.current_value == request.value)
        })
    {
        ui.dock.acp_option_wait = Some((request.config_id, request.expected_value, generation));
        ui.notices.push(
            Hue::Neutral,
            format!("ACP setting acknowledged: {}", literal(&request.value)),
            now,
        );
    } else {
        ui.notices.push(
            Hue::Held,
            "The host did not confirm this ACP option change",
            now,
        );
    }
}

pub(super) fn observe(ui: &mut Ui, scope: &str, feed: &Feed) {
    if ui
        .dock
        .acp_option_wait
        .as_ref()
        .is_some_and(|(id, old, generation)| {
            feed.live.get(scope).is_some_and(|live| {
                live.generation != *generation
                    || live
                        .state
                        .as_ref()
                        .and_then(|s| s.acp.as_ref())
                        .and_then(|settings| config(settings, id))
                        .is_some_and(|option| option.current_value != *old)
            })
        })
    {
        ui.dock.acp_option_wait = None;
    }
}
