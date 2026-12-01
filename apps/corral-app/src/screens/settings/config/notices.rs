//! The Workspace draft's notices, over every surface that shows the save bar (each form part,
//! Who runs what, Overview and the phone's list of a section's parts): the file on disk not
//! parsing, an edit made elsewhere since the file was read (with Read again), why the file is
//! not read or the last save failed, the live check's problems with the draft as it is now
//! (`config-check`) and a refused save's reasons (`config-refused`), each naming a field a
//! button to it. IDs: `config-problem`, `btn-config-reread`, `btn-config-read`,
//! `btn-config-check-<n>`, `btn-config-reason-<n>`.

use nsh_core::prelude::*;

use super::super::parts::{cell, space};
use crate::model::settings::document::Path;
use crate::model::settings::editor::{self, Part};
use crate::model::settings::form;
use crate::model::text::span;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::notice::error;
use crate::ui::tokens::Token;

/// The file on disk not parsing, an edit made elsewhere, why the file is not read or the last
/// save failed, the live check's problems and a refusal's reasons.
pub(in crate::screens::settings) fn notices(app: AppState) -> AnyElement {
    let shown = computed(move || {
        app.settings.with(|state| {
            app.feed.with(|feed| {
                (
                    feed.settings
                        .as_ref()
                        .and_then(|s| s.problem.as_ref())
                        .map(editor::on_disk),
                    state
                        .config
                        .changed_elsewhere(feed)
                        .then(|| editor::changed_elsewhere_notice(state.config.dirty())),
                    state.config.problem.clone(),
                    state.config.reasons.clone(),
                    state.config.saved.is_some(),
                )
            })
        })
    });
    dynamic(move || {
        let (disk, elsewhere, problem, reasons, loaded) = shown.get();
        untracked(move || {
            let mut parts = Vec::new();
            if let Some(disk) = disk {
                parts.push(error(app, &vec![span(disk)], None));
                parts.push(space(app, 10.0));
            }
            if let Some(notice) = elsewhere {
                let again = button(
                    app,
                    "Read again",
                    ButtonKind::Ghost,
                    "btn-config-reread",
                    move || {
                        app.act(app.settings, |state, _| state.reread_config());
                    },
                );
                parts.push(error(app, &vec![span(notice)], Some(again)));
                parts.push(space(app, 10.0));
            }
            if let Some(problem) = problem {
                let again = (!loaded).then(|| {
                    button(
                        app,
                        "Read again",
                        ButtonKind::Ghost,
                        "btn-config-read",
                        move || {
                            app.act(app.settings, |state, _| state.reload_config());
                        },
                    )
                });
                parts.push(
                    view()
                        .test_id("config-problem")
                        .min_w(px(0.0))
                        .child(error(app, &vec![span(problem)], again))
                        .into_element(),
                );
                parts.push(space(app, 10.0));
            }
            let (live, reasons): (Vec<_>, Vec<_>) =
                reasons.into_iter().partition(|reason| reason.live);
            if !live.is_empty() {
                parts.push(checked(app, live, false));
                parts.push(space(app, 10.0));
            }
            if !reasons.is_empty() {
                parts.push(refused(app, reasons));
                parts.push(space(app, 10.0));
            }
            view().min_w(px(0.0)).children(parts).into_element()
        })
    })
    .into_element()
}

/// A refused save's reasons (`config-refused`): those with a place a press to it.
fn refused(app: AppState, reasons: Vec<editor::Reason>) -> AnyElement {
    let mut lines: Vec<AnyElement> =
        vec![cell(app, form::REFUSED, Token::Ink, true).into_element()];
    for (at, reason) in reasons.into_iter().enumerate() {
        lines.push(match (reason.at, reason.position) {
            (Some(path), _) => reason_button(app, at, Some(path), reason.line),
            (None, Some(_)) => reason_button(app, at, None, reason.line),
            (None, None) => cell(app, reason.line, Token::Fail, false).into_element(),
        });
    }
    view()
        .test_id("config-refused")
        .min_w(px(0.0))
        .gap(px(4.0))
        .children(lines)
        .into_element()
}

/// The live check's problems with the draft as it is now (`config-check`): those on a field a
/// press to it (`btn-config-check-<n>`), the rest in words. In Review (`in_review`) the list is
/// `config-review-problems` and a press (`btn-config-review-problem-<n>`) closes Review first.
pub(super) fn checked(app: AppState, live: Vec<editor::Reason>, in_review: bool) -> AnyElement {
    let count = live.len();
    let mut lines: Vec<AnyElement> = vec![
        cell(
            app,
            format!(
                "The live check found {} in the draft. Save is off until they are fixed.",
                crate::model::settings::save_review::plural(count, "problem")
            ),
            Token::Ink,
            true,
        )
        .into_element(),
    ];
    for (at, reason) in live.into_iter().enumerate() {
        let line = reason
            .line
            .strip_prefix(editor::LIVE)
            .unwrap_or(&reason.line)
            .to_owned();
        lines.push(match reason.at {
            Some(path) => {
                let id = if in_review {
                    format!("btn-config-review-problem-{at}")
                } else {
                    format!("btn-config-check-{at}")
                };
                reason_press(app, id, Some(path), line, in_review)
            }
            None => cell(app, line, Token::Fail, false).into_element(),
        });
    }
    view()
        .test_id(if in_review {
            "config-review-problems"
        } else {
            "config-check"
        })
        .min_w(px(0.0))
        .gap(px(4.0))
        .children(lines)
        .into_element()
}

/// A reason with a place: on a key, where it is and what is wrong, pressing it shows that
/// field; at a line and column, pressing it shows the File.
fn reason_button(app: AppState, at: usize, path: Option<Path>, line: String) -> AnyElement {
    reason_press(app, format!("btn-config-reason-{at}"), path, line, false)
}

/// A press to the reason's field; `closing_review` closes Review first.
fn reason_press(
    app: AppState,
    id: String,
    path: Option<Path>,
    line: String,
    closing_review: bool,
) -> AnyElement {
    let label = match &path {
        Some(path) => format!("{}: {line}", form::place(path)),
        None => line,
    };
    view()
        .flex_row()
        .child(button(
            app,
            label,
            ButtonKind::Quiet,
            id,
            move || match path.clone() {
                Some(path) => app.act(app.settings, move |state, _| {
                    if closing_review {
                        state.close_review();
                    }
                    state.show_config(&path)
                }),
                None => app.show_part(Part::File),
            },
        ))
        .into_element()
}
