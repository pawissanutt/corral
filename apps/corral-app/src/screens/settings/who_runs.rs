//! Settings › Agents › Who runs what: one row per job (Ask and Chat, Build (app), terminal
//! sessions, task workers, Build review) with the profile it resolves to, that profile's runtime,
//! model and effort, where the choice comes from, and a picker that edits the row's key in the
//! Workspace draft (Save sends it with every other edit). Under the table, the order task
//! workers resolve in, folded, with a way to Task routing. Desktop: a table; terminal: one line
//! per job; phone: a card per job. Overview shows the same rows read-only ([`summary`]).
//! IDs: `who-<job>` per row, `btn-who-<job>` its picker, `seg-who-<job>-<profile|default|none>`
//! its entries, `btn-who-order`, `who-order`, `btn-who-routing`, `btn-who-edit` (Overview's
//! Edit in Agents); `<job>` is `ask`, `build`, `terminal`, `workers` or `review`.

use nsh_core::prelude::*;

use super::parts::{cell, frame, mono_cell, space};
use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::settings::document;
use crate::model::settings::editor::Part;
use crate::model::settings::who_runs::{self, Offer, Row};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::page::Width;
use crate::ui::kit::table::utable;
use crate::ui::term;
use crate::ui::tokens::{Token, color};

mod order;
mod picker;

/// What the page says under its title.
const NOTE: &str = "Which profile each job starts with, in the order corrald resolves it. A choice here edits the draft; Save applies it.";
/// Said while corral.toml is being read.
const READING: &str = "Reading corral.toml…";

/// The rows in job order, the same five every time.
const JOBS: usize = 5;

/// One job's row as drawn: its facts, its picker's entries, and what a refused save said
/// about its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Line {
    pub row: Row,
    pub offers: Vec<Offer>,
    pub reasons: Vec<String>,
}

/// The rows, from the draft over corrald's facts: none until corral.toml is read, the parse
/// error while the draft is not TOML.
type Shown = Option<Result<Vec<Line>, String>>;

fn shown(app: AppState) -> Memo<Shown> {
    computed(move || {
        app.settings.with(|state| {
            let editor = &state.config;
            editor.saved.as_ref()?;
            let doc = match document::parse(&editor.view()) {
                Ok(doc) => doc,
                Err(error) => return Some(Err(error)),
            };
            Some(Ok(app.feed.with(|feed| {
                who_runs::table(&doc, feed)
                    .into_iter()
                    .map(|row| Line {
                        offers: who_runs::offers(&doc, feed, &row),
                        reasons: row.key.as_ref().map_or_else(Vec::new, |key| {
                            editor.reasons_at(key).map(str::to_owned).collect()
                        }),
                        row,
                    })
                    .collect()
            })))
        })
    })
}

/// The part's page, under Agents' sub-tabs and over the Workspace sections' save bar.
pub fn page(app: AppState) -> AnyElement {
    let shown = shown(app);
    let open = signal(app.form == Form::Phone);
    let body = rows(app, shown, true);
    let steps = computed(move || {
        shown.with(|shown| {
            shown
                .as_ref()
                .and_then(|lines| lines.as_ref().ok())
                .and_then(|lines| {
                    lines
                        .iter()
                        .find(|line| line.row.job == who_runs::Job::TaskWorkers)
                })
                .map(|line| line.row.order.clone())
                .unwrap_or_default()
        })
    });
    frame(
        app,
        "Who runs what",
        12.0,
        vec![
            cell(app, NOTE, Token::Ink3, false).into_element(),
            space(app, 10.0),
            // The save bar under the page saves the whole draft: why it was refused, what the
            // live check found, and an edit made elsewhere show here too.
            super::config::notices::notices(app),
            body,
            space(app, 10.0),
            order::order(app, steps, open),
        ],
    )
}

/// Overview's read-only copy of the rows, with Edit in Agents.
pub fn summary(app: AppState) -> AnyElement {
    let shown = shown(app);
    view()
        .min_w(px(0.0))
        .child(rows(app, shown, false))
        .child(space(app, 8.0))
        .child(view().flex_row().child(button(
            app,
            "Edit in Agents",
            ButtonKind::Quiet,
            "btn-who-edit",
            move || app.show_part(Part::Who),
        )))
        .into_element()
}

/// The five rows: a table on desktop and in a terminal, cards on the phone. Each row is drawn
/// again only when its own facts change, so a pick leaves the others' pickers alone.
fn rows(app: AppState, shown: Memo<Shown>, editable: bool) -> AnyElement {
    let state = computed(move || {
        shown.with(|shown| match shown {
            None => Some(Ok(())),
            Some(Err(error)) => Some(Err(error.clone())),
            Some(Ok(_)) => None,
        })
    });
    dynamic(move || {
        let state = state.get();
        untracked(move || match state {
            Some(Ok(())) => cell(app, READING, Token::Ink3, false).into_element(),
            Some(Err(error)) => view()
                .min_w(px(0.0))
                .gap(px(6.0))
                .child(cell(
                    app,
                    format!(
                        "The draft is not valid TOML, so who runs what cannot be read: {error}"
                    ),
                    Token::Fail,
                    false,
                ))
                .child(view().flex_row().child(button(
                    app,
                    "Open File",
                    ButtonKind::Ghost,
                    "btn-who-file",
                    move || app.show_part(Part::File),
                )))
                .into_element(),
            None => {
                let lines: Vec<Memo<Option<Line>>> = (0..JOBS)
                    .map(|at| {
                        computed(move || {
                            shown.with(|shown| {
                                shown
                                    .as_ref()
                                    .and_then(|lines| lines.as_ref().ok())
                                    .and_then(|lines| lines.get(at).cloned())
                            })
                        })
                    })
                    .collect();
                if app.form == Form::Phone {
                    cards(app, lines, editable)
                } else {
                    table(app, lines, editable)
                }
            }
        })
    })
    .into_element()
}

fn table(app: AppState, lines: Vec<Memo<Option<Line>>>, editable: bool) -> AnyElement {
    let terminal = app.form == Form::Terminal;
    let widths = if terminal {
        // 17, 16 and 8 Cells: an 80-column terminal keeps about 14 for the runtime.
        [
            Width::Fixed(136.0),
            Width::Fixed(128.0),
            Width::Fill,
            Width::Fixed(64.0),
        ]
    } else {
        [
            Width::Fixed(220.0),
            Width::Fixed(200.0),
            Width::Fill,
            Width::Fixed(200.0),
        ]
    };
    let runtime = if terminal {
        "Runtime/model"
    } else {
        "Runtime · model · effort"
    };
    let rows = lines
        .into_iter()
        .map(|line| {
            let job = each(line, move |line| job_cell(app, line, editable));
            let profile = each(line, move |line| profile_cell(app, line, editable));
            let model = each(line, move |line| {
                let words = line.row.runtime().unwrap_or_else(|| "—".into());
                mono_cell(app, words, Token::Ink2)
                    .when(terminal, |words| words.number_of_lines(1u32))
                    .into_element()
            });
            let from = each(line, move |line| from_chip(app, &line.row));
            vec![job, profile, model, from]
        })
        .collect();
    utable(
        app,
        &widths,
        &["Job", "Profile", runtime, "From"],
        &[false; 4],
        rows,
    )
}

fn cards(app: AppState, lines: Vec<Memo<Option<Line>>>, editable: bool) -> AnyElement {
    view()
        .min_w(px(0.0))
        .border_t_1()
        .border_t_color(color(Token::Rule))
        .children(lines.into_iter().map(|line| {
            each(line, move |line| {
                let head = view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(view().flex_1().min_w(px(0.0)).child(cell(
                        app,
                        line.row.job.label(),
                        Token::Ink,
                        true,
                    )))
                    .child(from_chip(app, &line.row));
                let mut parts = vec![
                    head.into_element(),
                    profile_cell(app, line.clone(), editable),
                ];
                if let Some(runtime) = line.row.runtime() {
                    parts.push(mono_cell(app, runtime, Token::Ink2).into_element());
                }
                if editable && let Some(key) = &line.row.key {
                    parts.push(mono_cell(app, key.to_string(), Token::Ink3).into_element());
                }
                view()
                    .test_id(&format!("who-{}", line.row.job.slug()))
                    .min_w(px(0.0))
                    .gap(px(6.0))
                    .py(px(12.0))
                    .border_b_1()
                    .border_b_color(color(Token::Rule))
                    .children(parts)
                    .into_element()
            })
        }))
        .into_element()
}

/// A part of one row, drawn again when the row changes.
fn each(
    line: Memo<Option<Line>>,
    draw: impl Fn(Line) -> AnyElement + Copy + 'static,
) -> AnyElement {
    dynamic(move || {
        let line = line.get()?;
        Some(untracked(move || draw(line)))
    })
    .into_element()
}

/// The job's name; under it, on desktop, the key its picker edits.
fn job_cell(app: AppState, line: Line, editable: bool) -> AnyElement {
    let job = line.row.job;
    if app.form == Form::Terminal {
        return view()
            .test_id(&format!("who-{}", job.slug()))
            .child(cell(app, job.short(), Token::Ink, false).number_of_lines(1u32))
            .into_element();
    }
    let mut parts = vec![cell(app, job.label(), Token::Ink, true).into_element()];
    if editable {
        let key = line.row.key.as_ref().map_or_else(
            || "review_child of the Build profile's set".to_owned(),
            ToString::to_string,
        );
        parts.push(mono_cell(app, key, Token::Ink3).into_element());
    }
    view()
        .test_id(&format!("who-{}", job.slug()))
        .min_w(px(0.0))
        .gap(px(2.0))
        .children(parts)
        .into_element()
}

/// The picker (or, read-only, the profile's name), and what a refused save said about the key.
fn profile_cell(app: AppState, line: Line, editable: bool) -> AnyElement {
    let shown = if editable {
        picker::picker(app, &line)
    } else {
        match &line.row.profile {
            Some(name) => mono_cell(app, name.clone(), Token::Ink).number_of_lines(1u32),
            None => cell(app, line.row.empty_label(), Token::Ink3, false),
        }
        .into_element()
    };
    if line.reasons.is_empty() {
        return shown;
    }
    view()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(shown)
        .children(
            line.reasons
                .into_iter()
                .map(|reason| cell(app, reason, Token::Fail, false).into_element()),
        )
        .into_element()
}

/// Where the row's choice comes from: the short word in a terminal, the chip elsewhere.
fn from_chip(app: AppState, row: &Row) -> AnyElement {
    if app.form == Form::Terminal {
        return term::quiet(row.source.short()).into_element();
    }
    let hue = match row.source {
        who_runs::Source::Set(_) => Hue::Corral,
        _ => Hue::Neutral,
    };
    chip(app, row.source.label(), hue)
}
