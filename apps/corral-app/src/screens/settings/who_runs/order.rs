//! The order task workers' profile resolves in (dispatch choice, task, first matching rule,
//! project, workspace default), folded under the table, with a way to Task routing.

use nsh_core::prelude::*;

use super::super::parts::{cell, space};
use crate::model::Form;
use crate::model::settings::editor::Part;
use crate::model::settings::routing::{Step, WORKER_ONLY};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::term;
use crate::ui::tokens::Token;

/// `btn-who-order` folds or unfolds the steps (`who-order`); `btn-who-routing` opens Task
/// routing.
pub(super) fn order(app: AppState, steps: Memo<Vec<Step>>, open: Signal<bool>) -> AnyElement {
    let toggle = dynamic(move || {
        let shown = open.get();
        untracked(move || {
            // The words say whether pressing shows or hides, as a screen reader reads them.
            let label = if shown {
                "▾ Hide how task workers get a profile"
            } else {
                "▸ Show how task workers get a profile"
            };
            view()
                .flex_row()
                .child(button(
                    app,
                    label,
                    ButtonKind::Quiet,
                    "btn-who-order",
                    move || {
                        open.update(|open| *open = !*open);
                    },
                ))
                .into_element()
        })
    });
    let body = dynamic(move || {
        if !open.get() {
            return None;
        }
        let steps = steps.get();
        Some(untracked(move || {
            let gap = if app.form == Form::Terminal {
                term::rows(0.0)
            } else {
                px(6.0)
            };
            let lines = steps.into_iter().enumerate().map(|(at, step)| {
                let ink = if step.unreached {
                    Token::Ink3
                } else {
                    Token::Ink
                };
                view()
                    .min_w(px(0.0))
                    .flex_row()
                    .gap(if app.form == Form::Terminal {
                        term::cells(1.0)
                    } else {
                        px(8.0)
                    })
                    .child(cell(app, format!("{}.", at + 1), Token::Ink3, false))
                    .child(cell(
                        app,
                        format!("{} — {}", step.title, step.detail),
                        ink,
                        false,
                    ))
                    .into_element()
            });
            view()
                .test_id("who-order")
                .min_w(px(0.0))
                .gap(gap)
                .children(lines)
                .child(space(app, 4.0))
                .child(cell(app, WORKER_ONLY, Token::Ink3, false))
                .child(view().flex_row().child(button(
                    app,
                    "Task routing and its tester",
                    ButtonKind::Ghost,
                    "btn-who-routing",
                    move || app.show_part(Part::Routing),
                )))
                .into_element()
        }))
    });
    view()
        .min_w(px(0.0))
        .child(toggle)
        .child(body)
        .into_element()
}
