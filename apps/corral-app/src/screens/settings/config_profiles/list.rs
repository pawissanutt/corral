//! The profile list: New profile and New from preset, the search, then a row per profile the
//! search keeps.

use nsh_core::prelude::*;

use super::super::config_fields::entry;
use super::super::parts::{button_row, cell, mono_cell, space};
use super::{Cx, presets};
use crate::model::Form;
use crate::model::settings::editor::Part;
use crate::model::settings::profiles::{self, Naming};
use crate::state::AppState;
use crate::ui::icons::Icon;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::rows::{list_row, list_row_tall};
use crate::ui::term;
use crate::ui::tokens::Token;

/// New profile and New from preset, the search, then a row per profile the search keeps.
pub(super) fn list(app: AppState, cx: &Cx) -> AnyElement {
    let (naming, typed) = (cx.naming, cx.typed);
    let new = button_with(
        app,
        profiles::NEW,
        ButtonKind::Ghost,
        ButtonOptions {
            icon: Some(Icon::Plus),
            ..ButtonOptions::default()
        },
        "btn-config-new-profiles",
        move || {
            typed.set(String::new());
            naming.set(Some(Naming::New));
        },
    );
    let preset = presets::menu_button(app);
    // A terminal's list column is too narrow for both on one row.
    let mut parts = if app.form == Form::Terminal {
        vec![button_row(app, vec![new]), button_row(app, vec![preset])]
    } else {
        vec![button_row(app, vec![new, preset])]
    };
    parts.push(space(app, 8.0));
    if cx.names.is_empty() {
        parts.push(cell(app, profiles::EMPTY, Token::Ink3, false).into_element());
        return view().min_w(px(0.0)).children(parts).into_element();
    }
    parts.push(entry(
        app,
        "field-config-profiles-search".into(),
        profiles::SEARCH,
        move || {
            app.settings
                .with(|state| state.config.profile_query.clone())
        },
        move |text| {
            app.act(app.settings, move |state, _| {
                state.config.profile_query = text;
                Vec::new()
            });
        },
    ));
    parts.push(space(app, 6.0));
    let names = cx.names.clone();
    let live = cx.live;
    let kept = computed(move || {
        let query = app
            .settings
            .with(|state| state.config.profile_query.clone());
        let kept = live.with(|live| profiles::filtered(&names, &live.draft, &query));
        (kept, query)
    });
    let cx = cx.clone();
    parts.push(
        dynamic(move || {
            let (kept, query) = kept.get();
            let cx = cx.clone();
            untracked(move || {
                if kept.is_empty() {
                    return cell(app, profiles::no_match(&query), Token::Ink3, false)
                        .into_element();
                }
                view()
                    .min_w(px(0.0))
                    .role(AccessibilityRole::Group)
                    .label("Profiles")
                    .children(kept.into_iter().map(|name| {
                        let selected = cx.chosen.as_deref() == Some(name.as_str());
                        profile_row(app, &cx, name, selected)
                    }))
                    .into_element()
            })
        })
        .into_element(),
    );
    view().min_w(px(0.0)).children(parts).into_element()
}

/// A profile's row: its name and whether the workspace defaults to it, by the draft or else
/// corral, its model in full, its harness and effort; one line in a terminal.
fn profile_row(app: AppState, cx: &Cx, name: String, selected: bool) -> AnyElement {
    let (form, live, taken, kinds) = (app.form, cx.live, cx.taken, cx.kinds);
    let read = name.clone();
    let summary = computed(move || {
        let default = taken.with(|taken| taken.default.clone());
        let kind = kinds.with(|kinds| kinds.profile(&read));
        let summary = live.with(|live| profiles::summary(&live.draft, &read, default.as_deref()));
        profiles::Summary { kind, ..summary }
    });
    let shown = name.clone();
    let content = dynamic(move || {
        let summary = summary.get();
        let name = shown.clone();
        untracked(move || {
            let default = summary.default.then(|| {
                cell(app, profiles::DEFAULT_MARK, Token::Ink3, false)
                    .flex_shrink_0()
                    .into_element()
            });
            // A terminal's row is one line: the name, then the model cut to the room left.
            let line = form == Form::Terminal;
            let model = mono_cell(app, summary.model_words(), Token::Ink2).when(line, |model| {
                model.number_of_lines(1u32).truncate().flex_1()
            });
            view()
                .flex_1()
                .min_w(px(0.0))
                .when(line, |row| row.flex_row().gap(term::cells(1.0)))
                .when(!line, |row| row.gap(px(2.0)))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(cell(app, name, Token::Ink, true))
                        .children(default),
                )
                .child(model)
                .when(!line, |row| {
                    row.child(cell(app, summary.runs_words(), Token::Ink3, false))
                })
                .into_element()
        })
    })
    .into_element();
    let label = name.clone();
    let id = format!("seg-config-profiles-{name}");
    let press = move || {
        let name = name.clone();
        app.act(app.settings, move |state, _| {
            state.choose_entry(Part::Profiles, name)
        });
    };
    if form == Form::Terminal {
        list_row(app, label, id, move || selected, press, vec![content])
    } else {
        list_row_tall(app, label, id, move || selected, press, vec![content])
    }
}
