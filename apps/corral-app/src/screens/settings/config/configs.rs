//! Settings › Configuration › Configs: every `[configs.<name>]` with the profiles that use it,
//! what it extends, its MCP servers, children and routes (`config-summary-<name>`); the chosen
//! config's keys through the document form, a route removed with `btn-config-route-remove-<n>`
//! and added with `btn-config-route-add`; then, once corrald has the config saved, its skills
//! and hosted tools (`config-panels`), each request naming it.

use nsh_core::prelude::*;

use super::super::config_fields::edit;
use super::super::parts::{button_row, cell, space};
use super::harnesses::pi_hosted_tools;
use super::{entries, group, skills};
use crate::model::settings::configs::{self, RouteEdit};
use crate::model::settings::document;
use crate::model::settings::editor::Edit;
use crate::model::settings::form::{Entries, Group, Live};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::text::h3_flush;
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
        parts.push(group(app, shape, live));
        if let (Some(index), Some(name)) = (route, chosen.clone()) {
            parts.push(route_button(
                app,
                format!("Remove route {}", index + 1),
                format!("btn-config-route-remove-{index}"),
                true,
                Edit::Route(name, RouteEdit::Remove(index)),
            ));
        }
    }
    if let Some(name) = chosen {
        parts.push(route_button(
            app,
            "Add route".into(),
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
                        .child(cell(app, row.line(), Token::Ink3, false))
                        .into_element()
                }))
                .into_element()
        })
    })
    .into_element()
}

/// The chosen config's skills and hosted tools, mounted again for another config; a config
/// corrald has not saved, or a daemon without per-config settings, says why instead.
pub(super) fn panels(app: AppState) -> AnyElement {
    let chosen = computed(move || {
        app.settings.with(|state| {
            (
                configs::chosen(&state.config),
                configs::saved_choice(&state.config),
            )
        })
    });
    let too_old = computed(move || app.feed.with(configs::too_old));
    dynamic(move || {
        let (chosen, saved) = chosen.get();
        let too_old = too_old.get();
        untracked(move || {
            let mut parts = Vec::new();
            if chosen.is_some() {
                parts.push(space(app, 16.0));
                match (too_old, saved) {
                    (Some(reason), _) => {
                        parts.push(cell(app, reason, Token::Ink3, false).into_element());
                    }
                    (None, None) => {
                        parts.push(cell(app, configs::UNSAVED, Token::Ink3, false).into_element());
                    }
                    (None, Some(name)) => {
                        parts.push(h3_flush(
                            app,
                            "Skills",
                            Some(format!("configs.{name}.skills").into()),
                        ));
                        parts.push(skills::panel(app));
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
