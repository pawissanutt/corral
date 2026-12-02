//! The grouped table: each profile, model, task or day with the runs it covers beside the
//! tokens and cost reported for it, the period's total under them. Figures sit at the trailing
//! edge in tabular mono;
//! a figure corral does not hold is the model's quiet dash. A group whose figures are partial
//! holds its coverage in the held tone and marks it ◐, its reasons in the hint (and behind
//! the page's Details, where the phone, which has no hint, reads them). Where the width has no room
//! for its columns the groups are records instead; the phone's table sets each row as a record
//! on its own. test_id "usage-groups".

use nsh_core::prelude::*;

use crate::model::usage::{GroupRow, Page, UNKNOWN};
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::kit::hint::hinted;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::page::Width;
use crate::ui::kit::table::utable;
use crate::ui::kit::text::{dim, mono, plain};
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, RADIUS_XS, TYPE_MICRO, Token, color};

/// Desktop figure columns: room for "12 of 14", "1.2M", "$1,061", "Est. cost" and "Reported".
const DESKTOP: [Width; 6] = [
    Width::Fill,
    Width::Fixed(96.0),
    Width::Fixed(76.0),
    Width::Fixed(80.0),
    Width::Fixed(84.0),
    Width::Fixed(84.0),
];
/// Terminal figure columns at 8 points a Cell: 12, 9, 10, 9 and 10 Cells.
const TERMINAL: [Width; 6] = [
    Width::Fill,
    Width::Fixed(96.0),
    Width::Fixed(72.0),
    Width::Fixed(80.0),
    Width::Fixed(72.0),
    Width::Fixed(80.0),
];
const ALIGN_END: [bool; 6] = [false, true, true, true, true, true];

/// A figure (`td.n`): mono, tabular, in `ink`; [`UNKNOWN`] in the quiet ink.
fn figure(form: Form, content: &str, ink: AdaptiveColor) -> AnyElement {
    let ink = if content == UNKNOWN {
        color(Token::Ink3)
    } else {
        ink
    };
    let words = text(content.to_owned())
        .number_of_lines(1u32)
        .text_color(ink);
    if form == Form::Terminal {
        words.into_element()
    } else {
        words
            .font_family(FONT_MONO)
            .text_size(px(12.0))
            .tabular_nums()
            .into_element()
    }
}

/// A group's key in mono, quiet when the group has none, then a task's title in ink-2, cut to
/// its room; a partial group's held ◐ after them, its reasons in the hint.
fn key(app: AppState, row: &GroupRow) -> AnyElement {
    let name = mono(app, row.key.clone())
        .number_of_lines(1u32)
        .flex_shrink_0();
    let name = if row.named {
        name
    } else {
        name.text_color(color(Token::Ink3))
    };
    let line = view()
        .flex_row()
        .items_baseline()
        .gap(px(8.0))
        .min_w(px(0.0))
        .child(name)
        .children(row.detail.clone().map(|title| {
            plain(app, title)
                .number_of_lines(1u32)
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .text_color(color(Token::Ink2))
        }))
        .children(row.reasons.clone().map(|why| {
            let marker = text("◐").flex_shrink_0().text_color(hue_ink(Hue::Held));
            hinted(app, marker, why)
        }));
    let share_bar = (app.form == Form::Desktop && row.share > 0.005).then(|| {
        view()
            .relative()
            .w_full()
            .max_w(px(160.0))
            .h(px(3.0))
            .mt(px(3.0))
            .rounded(px(2.0))
            .bg(color(Token::Rule))
            .accessibility_elements_hidden(true)
            .child(
                view()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .w(relative(row.share.clamp(0.02, 1.0)))
                    .rounded(px(2.0))
                    .bg(color(Token::Worker).opacity(0.65)),
            )
            .into_element()
    });
    view()
        .test_id(&row.id)
        .flex_1()
        .min_w(px(0.0))
        .child(line)
        .children(share_bar)
        .into_element()
}

/// One group as a record: its key, then its figures in one quiet line.
fn record(app: AppState, row: &GroupRow) -> AnyElement {
    view()
        .gap(px(2.0))
        .child(key(app, row))
        .child(dim(app, row.summary()).tabular_nums())
        .into_element()
}

/// Top multi-segment stacked bar showing concentration across top groups on Desktop.
fn distribution(rows: &[GroupRow]) -> Option<AnyElement> {
    let active: Vec<&GroupRow> = rows.iter().filter(|r| r.share > 0.005).collect();
    if active.len() < 2 {
        return None;
    }
    const SWATCHES: [Token; 4] = [Token::Worker, Token::Corral, Token::Ok, Token::Held];
    let top: Vec<(&GroupRow, Token)> = active
        .iter()
        .take(4)
        .enumerate()
        .map(|(idx, row)| (*row, SWATCHES[idx]))
        .collect();
    let rest_share: f32 = active.iter().skip(4).map(|r| r.share).sum();
    let bar = view()
        .flex_row()
        .w_full()
        .h(px(8.0))
        .gap(px(2.0))
        .rounded(px(RADIUS_XS))
        .overflow_hidden()
        .accessibility_elements_hidden(true)
        .children(top.iter().map(|(row, token)| {
            view()
                .h_full()
                .flex_grow(row.share.max(0.01))
                .rounded(px(2.0))
                .bg(color(*token))
                .into_element()
        }))
        .when(rest_share > 0.005, |b| {
            b.child(
                view()
                    .h_full()
                    .flex_grow(rest_share)
                    .rounded(px(2.0))
                    .bg(color(Token::Rule2)),
            )
        });
    let legend = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(12.0))
        .children(top.iter().map(|(row, token)| {
            let pct = (row.share * 100.0).round() as u32;
            view()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(view().size(px(7.0)).rounded_full().bg(color(*token)))
                .child(
                    text(format!("{} {pct}%", row.key))
                        .font_family(FONT_TEXT)
                        .text_size(px(TYPE_MICRO))
                        .tabular_nums()
                        .text_color(color(Token::Ink2)),
                )
                .into_element()
        }))
        .when(rest_share > 0.005, |l| {
            let pct = (rest_share * 100.0).round() as u32;
            l.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .child(view().size(px(7.0)).rounded_full().bg(color(Token::Rule2)))
                    .child(
                        text(format!("Other {pct}%"))
                            .font_family(FONT_TEXT)
                            .text_size(px(TYPE_MICRO))
                            .tabular_nums()
                            .text_color(color(Token::Ink3)),
                    ),
            )
        });
    Some(
        view()
            .px(px(12.0))
            .py(px(10.0))
            .gap(px(7.0))
            .bg(color(Token::BgSunk))
            .border_b_1()
            .border_color(color(Token::Rule))
            .child(bar)
            .child(legend)
            .into_element(),
    )
}

/// The table, or `records` where the width has no room for its columns.
pub fn table(app: AppState, page: &Page, records: bool) -> AnyElement {
    let form = app.form;
    let body = if records {
        view()
            .gap(px(if form == Form::Terminal { 0.0 } else { 12.0 }))
            .children(
                page.rows
                    .iter()
                    .chain(&page.total)
                    .map(|row| record(app, row))
                    .collect::<Vec<_>>(),
            )
            .into_element()
    } else {
        let ink = color(Token::Ink);
        let summary_bar = (form == Form::Desktop)
            .then(|| distribution(&page.rows))
            .flatten();
        let grid = utable(
            app,
            if form == Form::Terminal {
                &TERMINAL
            } else {
                &DESKTOP
            },
            &page.headers,
            &ALIGN_END,
            page.rows
                .iter()
                .chain(&page.total)
                .map(|row| {
                    let covered = if row.runs_missing {
                        hue_ink(Hue::Held)
                    } else {
                        ink
                    };
                    vec![
                        key(app, row),
                        figure(form, &row.covered, covered),
                        figure(form, &row.input, ink),
                        figure(form, &row.output, ink),
                        figure(form, &row.estimate, ink),
                        figure(form, &row.cost, ink),
                    ]
                })
                .collect(),
        );
        if let Some(summary_bar) = summary_bar {
            view().child(summary_bar).child(grid).into_element()
        } else {
            grid
        }
    };
    view()
        .test_id("usage-groups")
        .gap(px(8.0))
        .children(page.rows_empty.map(|words| dim(app, words).into_element()))
        .when(!page.rows.is_empty(), |table| table.child(body))
        .into_element()
}
