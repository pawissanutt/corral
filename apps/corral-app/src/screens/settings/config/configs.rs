//! Settings › Agents › Capability sets: every `[configs.<name>]` (its name, the TOML table in
//! mono beneath) with the profiles that use it, what it extends, its MCP servers, children and
//! delegation hints (`config-summary-<name>`); the chosen set's keys through the document
//! form, then its Delegation hints (`config-hints-note`; a set without a `delegation` table
//! says it gets no `task` tool, `config-no-delegation`), a hint removed with
//! `btn-config-route-remove-<n>` and added with `btn-config-route-add`; a set without
//! delegation gets an empty table with `btn-config-add-delegation`; then its skills and hosted
//! tools (`config-panels`), edits of the draft like the rest, saved or not.

use nsh_core::prelude::*;

use super::super::config_fields::edit;
use super::super::parts::{button_row, cell, mono_cell, space};
use super::harnesses::pi_hosted_tools;
use super::{entries, group, skills};
use crate::model::settings::configs::{self, RouteEdit};
use crate::model::settings::document;
use crate::model::settings::editor::Edit;
use crate::model::settings::form::{Entries, Group, Live};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::text::{h3, h3_flush};
use crate::ui::tokens::Token;

/// The listing, the chosen config's fields and its route controls.
pub(super) fn part(
    app: AppState,
    listed: &Entries,
    groups: Vec<Group>,
    live: Memo<Live>,
) -> AnyElement {
    let mut parts = vec![
        cell(app, configs::NOTE, Token::Ink3, false).into_element(),
        space(app, 10.0),
        summaries(app),
        space(app, 10.0),
        entries(app, listed),
        space(app, 12.0),
    ];
    if listed.names.is_empty() {
        parts.push(cell(app, configs::EMPTY, Token::Ink3, false).into_element());
    }
    let chosen = listed.chosen.clone();
    for shape in groups {
        let route = shape.rule;
        let delegation = shape.title.as_deref() == Some("Delegation");
        parts.push(group(app, shape, live));
        if delegation && let Some(name) = chosen.clone() {
            parts.push(no_delegation(app, name.clone()));
            parts.push(h3(
                app,
                configs::HINTS,
                Some(format!("configs.{name}.delegation.routes")),
            ));
            parts.push(
                cell(app, configs::HINTS_NOTE, Token::Ink3, false)
                    .test_id("config-hints-note")
                    .into_element(),
            );
        }
        if let (Some(index), Some(name)) = (route, chosen.clone()) {
            parts.push(route_button(
                app,
                format!("Remove hint {}", index + 1),
                format!("btn-config-route-remove-{index}"),
                true,
                Edit::Route(name, RouteEdit::Remove(index)),
            ));
        }
    }
    if let Some(name) = chosen {
        parts.push(route_button(
            app,
            "Add hint".into(),
            "btn-config-route-add".into(),
            false,
            Edit::Route(name, RouteEdit::Add),
        ));
    }
    view()
        .min_w(px(0.0))
        .gap(px(8.0))
        .children(parts)
        .into_element()
}

fn route_button(
    app: AppState,
    label: String,
    id: String,
    danger: bool,
    change: Edit,
) -> AnyElement {
    button_row(
        app,
        vec![button_with(
            app,
            label,
            ButtonKind::Ghost,
            ButtonOptions {
                danger,
                ..ButtonOptions::default()
            },
            id,
            move || edit(app, change.clone()),
        )],
    )
}

/// One line per config, read from the draft as it is typed.
fn summaries(app: AppState) -> AnyElement {
    let rows = computed(move || {
        app.settings.with(|state| {
            document::parse(&state.config.view())
                .map(|doc| configs::summaries(&doc))
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        let rows = rows.get();
        untracked(move || {
            view()
                .min_w(px(0.0))
                .gap(px(4.0))
                .children(rows.into_iter().map(|row| {
                    view()
                        .test_id(&format!("config-summary-{}", row.name))
                        .min_w(px(0.0))
                        .child(cell(app, row.name.clone(), Token::Ink, true))
                        .child(mono_cell(
                            app,
                            format!("[configs.{}]", row.name),
                            Token::Ink3,
                        ))
                        .child(cell(app, row.line(), Token::Ink3, false))
                        .into_element()
                }))
                .into_element()
        })
    })
    .into_element()
}

/// The sentence for a set with no `delegation` table (its sessions get no `task` tool) with
/// Add delegation beside it, read from the draft as it is typed; nothing once the table exists.
fn no_delegation(app: AppState, name: String) -> AnyElement {
    let read = name.clone();
    let missing = computed(move || {
        app.settings.with(|state| {
            document::parse(&state.config.view())
                .is_ok_and(|doc| !configs::has_delegation(&doc, &read))
        })
    });
    dynamic(move || {
        let missing = missing.get();
        let name = name.clone();
        untracked(move || {
            let mut parts = Vec::new();
            if missing {
                parts.push(
                    cell(app, configs::NO_DELEGATION, Token::Ink3, false)
                        .test_id("config-no-delegation")
                        .into_element(),
                );
                parts.push(route_button(
                    app,
                    configs::ADD_DELEGATION.into(),
                    "btn-config-add-delegation".into(),
                    false,
                    Edit::Route(name, RouteEdit::AddDelegation),
                ));
            }
            view()
                .min_w(px(0.0))
                .gap(px(4.0))
                .children(parts)
                .into_element()
        })
    })
    .into_element()
}

/// The chosen set's skills and hosted tools, saved or not, mounted again for another set; a
/// daemon without per-config settings says why instead.
pub(super) fn panels(app: AppState) -> AnyElement {
    let chosen = computed(move || app.settings.with(|state| configs::chosen(&state.config)));
    let too_old = computed(move || app.feed.with(configs::too_old));
    dynamic(move || {
        let chosen = chosen.get();
        let too_old = too_old.get();
        untracked(move || {
            let mut parts = Vec::new();
            if let Some(name) = chosen {
                parts.push(space(app, 16.0));
                match too_old {
                    Some(reason) => {
                        parts.push(cell(app, reason, Token::Ink3, false).into_element());
                    }
                    None => {
                        parts.push(h3_flush(
                            app,
                            "Skills",
                            Some(format!("configs.{name}.skills")),
                        ));
                        parts.push(skills::panel(app, name.clone()));
                        parts.push(space(app, 16.0));
                        parts.push(pi_hosted_tools::panel(app, name));
                    }
                }
            }
            view()
                .test_id("config-panels")
                .min_w(px(0.0))
                .children(parts)
                .into_element()
        })
    })
    .into_element()
}
