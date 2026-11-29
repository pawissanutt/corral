//! The same opt-in controls in desktop, web, phone, and terminal Settings.

use corral_protocol::acp::{AcpProbeFailure, AcpProbeOutcome, AcpSessionSettings};
use nsh_core::prelude::*;

use super::super::{
    config_fields,
    parts::{button_row, cell, mono_cell, space},
};
use crate::model::DataState;
use crate::model::settings::{
    acp::{self, Observation, Preset},
    document::{self, Path},
    editor::Edit,
    form::{Field, Live, acp_argv_field},
};
use crate::state::AppState;
use crate::ui::kit::{
    button::{ButtonKind, ButtonOptions, button, button_with},
    text::h3_flush,
};
use crate::ui::tokens::Token;

pub(super) fn presets(app: AppState) -> AnyElement {
    view()
        .min_w(px(0.0))
        .test_id("config-acp-presets")
        .child(h3_flush(app, "ACP presets", Some("Opt-in".into())))
        .child(cell(app, "These add to the draft only. Save, then open the profile under Profiles to probe it. No default, installation, or login is changed.", Token::Ink2, false))
        .child(cell(app, "agy-auto requests the agent’s Auto policy. It may change what the agent asks you to approve; it is not a Corral permission bypass.", Token::Ink3, false))
        .children(Preset::ALL.map(|preset| button_row(app, vec![button(
            app,
            preset.label(),
            ButtonKind::Ghost,
            format!("btn-config-preset-{}", preset.profile()),
            move || app.add_acp_preset(preset),
        )])))
        .child(space(app, 12.0))
        .into_element()
}

pub(super) fn argv(app: AppState, name: &str, live: Memo<Live>) -> AnyElement {
    let path = Path::entry("harnesses", name, "acp_argv");
    let name = name.to_owned();
    let shape = computed({
        let path = path.clone();
        move || {
            live.with(|live| {
                (
                    live.draft.get(&path).is_some(),
                    live.draft.lines(&path).len(),
                )
            })
        }
    });
    dynamic(move || {
        let (present, count) = shape.get();
        untracked(|| {
            let mut body = view().min_w(px(0.0)).child(config_fields::field(
                app,
                &acp_argv_field(&name, count),
                live,
            ));
            if present {
                let path = path.clone();
                body = body.child(button_row(
                    app,
                    vec![button(
                        app,
                        "Remove ACP argv",
                        ButtonKind::Quiet,
                        "btn-config-acp-argv-unset",
                        move || {
                            config_fields::edit(app, Edit::Text(path.clone(), String::new()));
                        },
                    )],
                ));
            }
            body.into_element()
        })
    })
    .into_element()
}

pub(in crate::screens::settings) fn clear_fallback(
    app: AppState,
    field: &Field,
    live: Memo<Live>,
) -> AnyElement {
    let path = field.path.clone();
    let stored = computed({
        let path = path.clone();
        move || live.with(|live| format!("{:?}", live.draft.lines(&path)))
    });
    config_fields::row(
        app,
        field.label,
        view()
            .min_w(px(0.0))
            .child(dynamic(move || mono_cell(app, stored.get(), Token::Ink2)))
            .child(cell(app, "Unsupported by ACP.", Token::Held, false))
            .child(button_row(
                app,
                vec![button(
                    app,
                    "Remove Pi fallback",
                    ButtonKind::Quiet,
                    "btn-config-acp-fallback-unset",
                    move || {
                        config_fields::edit(app, Edit::Text(path.clone(), String::new()));
                    },
                )],
            ))
            .into_element(),
    )
}

pub(in crate::screens::settings) fn probe(app: AppState, profile: &str) -> AnyElement {
    let profile = profile.to_owned();
    let status = computed({
        let profile = profile.clone();
        move || {
            app.settings.with(|state| {
                let doc = document::parse(&state.config.draft).ok()?;
                acp::is_acp(&doc, &profile).then(|| {
                    app.feed.with(|feed| {
                        state.acp_probe.observe(
                            &state.config,
                            feed,
                            &profile,
                            app.data.get() == DataState::Fixture,
                        )
                    })
                })
            })
        }
    });
    dynamic(move || {
        let status = status.get()?;
        let profile = profile.clone();
        Some(untracked(move || probe_result(app, profile, status)))
    })
    .into_element()
}

fn probe_result(app: AppState, profile: String, status: Observation) -> AnyElement {
    let mut body = view()
        .min_w(px(0.0))
        .test_id("config-acp-probe")
        .child(h3_flush(app, "ACP probe", None))
        .child(cell(app, "Starts a temporary session on the daemon host without a prompt. It never signs in or installs anything. Authentication and successful turns remain unverified.", Token::Ink2, false))
        .child(button_row(app, vec![button_with(
            app,
            if status.running { "Probing…" } else { "Probe saved profile" },
            ButtonKind::Ghost,
            ButtonOptions { disabled: status.blocked.is_some(), ..ButtonOptions::default() },
            "btn-config-acp-probe",
            move || app.probe_acp(&profile),
        )]));
    if let Some(blocked) = status.blocked
        && !status.running
    {
        body = body.child(cell(app, blocked, Token::Ink3, false));
    }
    if let Some(error) = status.error {
        body = body.child(cell(app, error, Token::Fail, false));
    }
    let Some(probe) = status.last else {
        return body
            .child(cell(
                app,
                "Not probed for these settings since the daemon started.",
                Token::Ink3,
                false,
            ))
            .into_element();
    };
    body = body.child(mono_cell(
        app,
        format!("Last probe · {}", probe.probed_at),
        Token::Ink2,
    ));
    match probe.outcome {
        AcpProbeOutcome::Ok { settings } => body
            .child(cell(
                app,
                "Scratch session negotiated; no turn was sent.",
                Token::Ink,
                true,
            ))
            .child(catalog(app, settings)),
        AcpProbeOutcome::Error { reason: AcpProbeFailure::OptionNotAdvertised } => body.child(cell(
            app,
            "Unsupported request: the agent did not advertise one of the profile’s option IDs. The profile still contains the requested values.",
            Token::Fail,
            false,
        )),
        AcpProbeOutcome::Error { reason } => {
            body.child(cell(app, reason.description(), Token::Fail, false))
        }
        AcpProbeOutcome::Other => {
            body.child(cell(app, "Unknown probe outcome.", Token::Held, false))
        }
    }
    .into_element()
}

fn catalog(app: AppState, settings: AcpSessionSettings) -> AnyElement {
    let mut rows = view().min_w(px(0.0));
    if settings.options.is_empty() {
        rows = rows.child(cell(
            app,
            "The agent did not report any selectable settings.",
            Token::Ink3,
            false,
        ));
    }
    for option in settings.options {
        let current = option
            .values
            .iter()
            .find(|value| value.id == option.current_value);
        let effective = match current {
            Some(value) => format!("Reported: {} · {:?}", value.name, value.id),
            None => format!(
                "Reported: {:?} · Unsupported (not advertised)",
                option.current_value
            ),
        };
        rows = rows
            .child(space(app, 6.0))
            .child(cell(
                app,
                format!("{} · {:?}", option.name, option.id),
                Token::Ink,
                true,
            ))
            .child(cell(
                app,
                effective,
                if current.is_some() {
                    Token::Ink2
                } else {
                    Token::Held
                },
                false,
            ))
            .children(option.values.into_iter().map(|value| {
                cell(
                    app,
                    format!("{} · {:?}", value.name, value.id),
                    Token::Ink3,
                    false,
                )
            }));
    }
    rows.into_element()
}
