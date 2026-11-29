//! A deliverable's supporting evidence under its preview: its task's routine evidence, folded
//! until pressed; each opens full size, and the way to all of the task's artifacts stays under
//! them. test ids "btn-supporting", "supporting-<reference>", "btn-task-artifacts".

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::artifacts::Action;
use crate::model::artifacts::library::{SUPPORTING_LOADING, SUPPORTING_NONE, Supporting, TASK_ALL};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::rows::list_row;
use crate::ui::kit::text::{dim, plain};
use crate::ui::term;
use crate::ui::tokens::{Token, color};

pub(super) fn fold(app: AppState, supporting: Supporting) -> AnyElement {
    let terminal = app.form == Form::Terminal;
    let open = supporting.open;
    let task = supporting.task.clone();
    let head = button(
        app,
        format!("{} {}", if open { "▾" } else { "▸" }, supporting.head),
        ButtonKind::Quiet,
        "btn-supporting",
        move || app.artifacts_act(Action::Supporting((!open).then(|| task.clone()))),
    );
    let body = open.then(|| {
        let rows: Vec<AnyElement> = match &supporting.items {
            None => vec![dim(app, SUPPORTING_LOADING).into_element()],
            Some(items) if items.is_empty() => vec![dim(app, SUPPORTING_NONE).into_element()],
            Some(items) => items
                .iter()
                .map(|item| {
                    let reference = item.reference.clone();
                    list_row(
                        app,
                        format!("{}, added {}", item.title, item.at),
                        format!("supporting-{}", item.reference),
                        || false,
                        move || app.artifacts_act(Action::OpenSupporting(reference.clone())),
                        vec![
                            plain(app, item.title.clone())
                                .truncate()
                                .flex_1()
                                .min_w(px(0.0))
                                .into_element(),
                            dim(app, item.at.clone()).flex_shrink_0().into_element(),
                        ],
                    )
                })
                .collect(),
        };
        let task = supporting.task.clone();
        view()
            .children(rows)
            .child(button(
                app,
                TASK_ALL,
                ButtonKind::Ghost,
                "btn-task-artifacts",
                move || app.artifacts_act(Action::Find(task.clone())),
            ))
            .into_element()
    });
    view()
        .when(terminal, |part| part.child(term::blank()))
        .when(!terminal, |part| {
            part.mt(px(8.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(color(Token::Rule))
        })
        .gap(px(if terminal { 0.0 } else { 4.0 }))
        .child(view().flex_row().child(head))
        .children(body)
        .into_element()
}
