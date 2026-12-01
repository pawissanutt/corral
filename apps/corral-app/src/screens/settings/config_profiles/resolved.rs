//! Resolved: every field of the profile with its effective value and where it comes from (its
//! own value and the file of the set holding it, the profile it extends, corral's built-in, or
//! unset), as `corral-next profiles resolve` prints it, computed from the draft. A row per
//! field on desktop and in a terminal (field, value, source), the three stacked on the phone.

use nsh_core::prelude::*;

use super::super::parts::{cell, mono_cell, space};
use crate::model::Form;
use crate::model::settings::document::Seg;
use crate::model::settings::labels;
use crate::model::settings::profiles;
use crate::model::settings::resolved::{Resolved, Source, resolve};
use crate::state::AppState;
use crate::ui::term;
use crate::ui::tokens::{Token, color};

/// The label column's width: points, and Cells in a terminal.
const LABEL: f32 = 130.0;
const LABEL_CELLS: f32 = 14.0;
/// The source column's width.
const SOURCE: f32 = 170.0;
const SOURCE_CELLS: f32 = 20.0;

pub(super) fn table(app: AppState, name: &str) -> AnyElement {
    let form = app.form;
    let read = name.to_owned();
    let rows = computed(move || {
        app.settings
            .with(|state| app.feed.with(|feed| resolve(&state.config, feed, &read)))
    });
    let body = dynamic(move || {
        let rows = rows.get();
        untracked(move || {
            view()
                .min_w(px(0.0))
                .gap(px(match form {
                    Form::Terminal => 0.0,
                    Form::Desktop => 6.0,
                    Form::Phone => 12.0,
                }))
                .children(
                    rows.into_iter()
                        .map(|row| line(app, row))
                        .collect::<Vec<_>>(),
                )
                .into_element()
        })
    })
    .into_element();
    let table = view()
        .test_id("config-profile-resolved")
        .role(AccessibilityRole::Group)
        .label(profiles::RESOLVED)
        .min_w(px(0.0))
        .child(body);
    let table = match form {
        Form::Terminal => table,
        _ => table
            .p(px(12.0))
            .border_1()
            .border_color(color(Token::Rule2))
            .rounded(px(8.0)),
    };
    view()
        .min_w(px(0.0))
        .child(table)
        .child(space(app, 6.0))
        .child(cell(app, profiles::resolved_note(name), Token::Ink3, false))
        .into_element()
}

/// One field: its label, the value (faint when nothing sets it), and its source.
fn line(app: AppState, row: Resolved) -> AnyElement {
    let form = app.form;
    let key = match row.key.0.last() {
        Some(Seg::Key(key)) => key.clone(),
        _ => row.key.to_string(),
    };
    let title = labels::label(&row.key).map_or(key.clone(), |label| label.title.to_owned());
    let unset = matches!(row.source, Source::Unset);
    let value = mono_cell(
        app,
        profiles::resolved_value(row.value.as_ref()),
        if unset { Token::Ink3 } else { Token::Ink },
    );
    let source = cell(
        app,
        profiles::resolved_source(&row.source),
        if matches!(row.source, Source::Own { .. }) {
            Token::Ink2
        } else {
            Token::Ink3
        },
        false,
    );
    let id = format!("config-profile-resolved-{key}");
    if form == Form::Phone {
        return view()
            .test_id(&id)
            .min_w(px(0.0))
            .gap(px(2.0))
            .child(cell(app, title, Token::Ink2, true))
            .child(value)
            .child(source)
            .into_element();
    }
    let (label_w, source_w, gap) = match form {
        Form::Terminal => (
            term::cells(LABEL_CELLS),
            term::cells(SOURCE_CELLS),
            term::cells(1.0),
        ),
        _ => (px(LABEL), px(SOURCE), px(12.0)),
    };
    view()
        .test_id(&id)
        .flex_row()
        .items_start()
        .min_w(px(0.0))
        .gap(gap)
        .child(
            view()
                .w(label_w)
                .flex_shrink_0()
                .child(cell(app, title, Token::Ink2, false)),
        )
        .child(view().flex_1().min_w(px(0.0)).child(value))
        .child(view().w(source_w).flex_shrink_0().child(source))
        .into_element()
}
