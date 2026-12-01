//! The same opt-in controls in desktop, web, phone, and terminal Settings.

use corral_protocol::acp::{AcpProbeFailure, AcpProbeOutcome, AcpSessionSettings};
use nsh_core::prelude::*;

use super::super::{
    config_fields,
    parts::{button_row, cell, mono_cell, space},
};
use super::harnesses::panel;
use crate::model::settings::{
    acp::{self, Observation, Preset},
    acp_choices::{self, Catalog, Item, Pick, Setting},
    document::{self, Path},
    editor::Edit,
    form::{Field, Live, acp_argv_field},
};
use crate::model::{DataState, Form};
use crate::state::AppState;
use crate::ui::kit::{
    button::{ButtonKind, ButtonOptions, button, button_with, menu_trigger},
    overlay::counted,
    text::h3_flush,
};
use crate::ui::term;
use crate::ui::tokens::{Token, color};
use nsh_base::{menu, menu_item};

/// Width at which three tiles share a row; narrower, they stack.
const TILES_BESIDE: f32 = 540.0;

pub(super) fn presets(app: AppState) -> AnyElement {
    let width = signal(None::<f32>);
    let beside = computed(move || match (app.form, width.get()) {
        (Form::Phone | Form::Terminal, _) => false,
        (Form::Desktop, width) => width.is_none_or(|width| width >= TILES_BESIDE),
    });
    let tiles = dynamic(move || {
        let row = beside.get();
        untracked(move || {
            view()
                .min_w(px(0.0))
                .when(row, |tiles| tiles.flex_row())
                .gap(if app.form == Form::Terminal {
                    term::cells(1.0)
                } else {
                    px(10.0)
                })
                .children(Preset::ALL.map(|preset| tile(app, preset, row)))
                .into_element()
        })
    });
    view()
        .min_w(px(0.0))
        .test_id("config-acp-presets")
        .on_layout(move |frame: &Bounds<Points>| {
            let measured = Some(frame.size.width.0);
            if width.get_untracked() != measured {
                width.set(measured);
            }
        })
        .child(panel(
            app,
            vec![
                h3_flush(app, acp::PRESETS_HEADING, Some(acp::PRESETS_TAG.into())),
                cell(app, acp::PRESETS_INTRO, Token::Ink3, false).into_element(),
                tiles.into_element(),
            ],
        ))
        .child(space(app, 10.0))
        .into_element()
}

/// One preset: its name and notes, and Add at the tile's foot. A terminal lists them as
/// rows, with Add after the words.
fn tile(app: AppState, preset: Preset, row: bool) -> AnyElement {
    let add = button(
        app,
        acp::PRESET_ADD,
        ButtonKind::Ghost,
        format!("btn-config-preset-{}", preset.profile()),
        move || app.add_acp_preset(preset),
    );
    let words = view()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(cell(app, preset.name(), Token::Ink, true))
        .child(cell(app, preset.note(), Token::Ink3, false))
        .children(
            preset
                .caution()
                .map(|caution| cell(app, caution, Token::Held, false)),
        );
    let tile = view()
        .min_w(px(0.0))
        .role(AccessibilityRole::Group)
        .label(preset.label());
    if app.form == Form::Terminal {
        return tile
            .flex_row()
            .gap(term::cells(1.0))
            .child(view().flex_1().min_w(px(0.0)).child(words))
            .child(add)
            .into_element();
    }
    tile.gap(px(8.0))
        .p(px(10.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(color(Token::Rule))
        .when(row, |tile| tile.flex_1())
        .child(
            view()
                .min_w(px(0.0))
                .when(row, |words| words.flex_1())
                .child(words),
        )
        .child(view().flex_row().child(add))
        .into_element()
}

/// An ACP profile's mode, model or effort: the last matching probe's values in a press-opened
/// menu, else the free-text field with how to get the list. The menu's "Type an ID…" shows the
/// free-text field under it, for an ID the probe did not report.
pub(in crate::screens::settings) fn option(
    app: AppState,
    field: &Field,
    setting: Setting,
    profile: &str,
    live: Memo<Live>,
) -> AnyElement {
    let profile = profile.to_owned();
    let catalog = computed(move || {
        app.settings.with(|state| {
            app.feed
                .with(|feed| state.acp_catalog(feed, &profile, setting))
        })
    });
    let typing = signal(false);
    // A refusal's jump to this key shows the free-text field, which then takes the focus.
    let jump = field.path.clone();
    effect(move || {
        if app
            .settings
            .with(|state| state.config.focus_path.as_ref() == Some(&jump))
        {
            typing.set(true);
        }
    });
    let field = field.clone();
    dynamic(move || {
        let catalog = catalog.get();
        let field = field.clone();
        untracked(move || match catalog {
            Some(catalog) => choices(app, field, catalog, typing, live),
            None => view()
                .min_w(px(0.0))
                .child(config_fields::text_field(app, &field, live))
                .child(cell(
                    app,
                    acp_choices::text_note(field.note),
                    Token::Ink3,
                    false,
                ))
                .into_element(),
        })
    })
    .into_element()
}

fn choices(
    app: AppState,
    field: Field,
    catalog: Catalog,
    typing: Signal<bool>,
    live: Memo<Live>,
) -> AnyElement {
    let read = field.path.clone();
    let shown = computed(move || live.with(|live| catalog.menu(&live.draft.text(&read))));
    let (label, path) = (field.label, field.path.clone());
    let picker = dynamic(move || {
        let shown = shown.get();
        let path = path.clone();
        untracked(move || {
            let mut picker = menu()
                .popup_style(|s| {
                    s.bg(color(Token::Surface))
                        .border_1()
                        .border_color(color(Token::Rule2))
                })
                .on_open_change(counted(app))
                .trigger(menu_trigger(
                    app,
                    shown.current.clone(),
                    shown.spoken(label),
                    &format!("btn-config-{path}-choose"),
                ));
            for item in shown.items {
                picker = picker.child(choice(app, item, &path, typing));
            }
            picker.into_element()
        })
    });
    let note = dynamic(move || {
        let note = shown.with(|shown| shown.note.clone());
        cell(app, note, Token::Ink3, false).into_element()
    });
    let typed = dynamic(move || {
        typing.get().then(|| {
            untracked(|| {
                view()
                    .min_w(px(0.0))
                    .child(config_fields::text_field(app, &field, live))
                    .children(field.note.map(|note| cell(app, note, Token::Ink3, false)))
                    .into_element()
            })
        })
    });
    view()
        .min_w(px(0.0))
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(picker)
        .child(note)
        .child(typed)
        .into_element()
}

/// One item: an ID, the unset item or "Type an ID…", the chosen one checked (a terminal draws
/// its own check at the row's end; elsewhere it leads the row).
fn choice(app: AppState, item: Item, path: &Path, typing: Signal<bool>) -> AnyElement {
    let checkable = item.pick != Pick::Type;
    let mark = (app.form != Form::Terminal).then(|| {
        text(if item.selected { "✓" } else { "" })
            .w(px(16.0))
            .text_color(color(Token::Ink2))
    });
    let (pick, write) = (item.pick, path.clone());
    menu_item()
        .checked(checkable.then_some(item.selected))
        .accessibility_label(item.label.clone())
        .on_select(move || match &pick {
            Pick::Unset => config_fields::edit(app, Edit::Text(write.clone(), String::new())),
            Pick::Id(id) => config_fields::edit(app, Edit::Text(write.clone(), id.clone())),
            Pick::Type => typing.set(true),
        })
        .cursor_pointer()
        .hover(|s| s.bg(color(Token::Hover)))
        .focus(|s| s.bg(color(Token::Hover)))
        .child(
            view()
                .test_id(&format!("seg-config-{path}-{}", item.key))
                .flex_row()
                .items_center()
                .children(mark)
                .child(cell(app, item.label, Token::Ink, false)),
        )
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
            .child(cell(
                app,
                field.note.unwrap_or_default(),
                Token::Held,
                false,
            ))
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
                let doc = document::parse(&state.config.view()).ok()?;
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
