//! The selected Inbox item: its kind and title, facts, summary, artifacts (each opens the
//! finder at it), its task, its outcome with the owner's note; then what can be done. A
//! handoff in To review is acknowledged; a question in To review shows its task's decision
//! band, the same Reply, Retry and other steps the Tasks inspector offers, and the task page,
//! never an acknowledge; a document placement shows its proposal and is accepted, redirected
//! or dismissed (`placement.rs`); History is read-only.

use nsh_core::prelude::*;

use crate::model::inbox::{self, Answer, Inspector};
use crate::model::session::Asked;
use crate::model::work::Press;
use crate::model::{Effect, Form, Id, Live};
use crate::screens::task::{decision, keeper};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::text::{h3, label_value, plain};
use crate::ui::tokens::{FONT_TEXT, Token, color};

use super::quiet;

fn title(app: AppState, shown: &Inspector) -> AnyElement {
    let form = app.form;
    let kind = text(shown.kind)
        .flex_shrink_0()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hue_ink(shown.hue));
    let unread = shown.unread.then(|| {
        if form == Form::Terminal {
            text(format!("● {}", inbox::UNREAD))
                .flex_shrink_0()
                .text_color(hue_ink(crate::model::Hue::You))
                .into_element()
        } else {
            chip(app, inbox::UNREAD, crate::model::Hue::You)
        }
    });
    let line = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(kind)
        .child(quiet(app, shown.id.clone()))
        .children(unread);
    let words = text(shown.title.clone())
        .test_id("inspector-title")
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink))
        .when(form != Form::Terminal, |t| {
            t.font_family(FONT_TEXT).text_size(px(15.0))
        });
    view()
        .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(line)
        .child(words)
        .into_element()
}

/// The item's artifacts: a task artifact as a citation row, kept resolved while it shows, so a
/// press opens it (a bare `open_cite` against an unread citation only says "looking up") and the
/// row names its title and kind, telling a report from its logs; a project library's reference,
/// which is no citation, as a button that opens it in the finder as named.
fn artifacts(app: AppState, refs: &[String]) -> Vec<AnyElement> {
    if refs.is_empty() {
        return Vec::new();
    }
    let (cites, direct) = inbox::artifact_links(refs);
    let mut parts = vec![h3(app, inbox::ARTIFACTS, None)];
    if !cites.is_empty() {
        parts.push(untracked(|| crate::screens::cites::rows(app, cites)));
    }
    let buttons: Vec<AnyElement> = direct
        .into_iter()
        .map(|reference| {
            let open = reference.clone();
            button(
                app,
                reference.clone(),
                ButtonKind::Ghost,
                format!("inbox-artifact-{reference}"),
                move || {
                    app.run(vec![Effect::OpenArtifact {
                        reference: open.clone(),
                        section: None,
                    }])
                },
            )
        })
        .collect();
    if !buttons.is_empty() {
        parts.push(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .children(buttons)
                .into_element(),
        );
    }
    parts
}

/// What the item offers: acknowledge, the task's answer path, Mark unread, or nothing.
fn actions(app: AppState, shown: &Inspector, history: bool) -> Vec<AnyElement> {
    let mut row: Vec<AnyElement> = Vec::new();
    let mut below: Vec<AnyElement> = Vec::new();
    match &shown.answer {
        Answer::Acknowledge => {
            let id = shown.id.clone();
            row.push(button(
                app,
                inbox::ACKNOWLEDGE,
                ButtonKind::Primary,
                "btn-inbox-ack",
                move || app.inbox_acknowledge(&id),
            ));
        }
        Answer::ThroughTask(task) => {
            let live = Live::Task(Id::from(task.as_str()));
            row.push(button(
                app,
                inbox::ANSWER,
                ButtonKind::Primary,
                "btn-inbox-answer",
                move || app.open_live(live.clone()),
            ));
            below.push(quiet(app, inbox::QUESTION_NOTE).into_element());
            below.push(keeper(app, Id::from(task.as_str())));
            below.push(decision(app, Id::from(task.as_str()), true));
        }
        Answer::OnCard { session, card } => {
            let press = Press::Question {
                session: Id::from(session.as_str()),
                asked: Asked::Card(card.clone()),
            };
            row.push(button(
                app,
                inbox::ANSWER_CARD,
                ButtonKind::Primary,
                "btn-inbox-answer",
                move || app.press_work(press.clone()),
            ));
            below.push(quiet(app, inbox::CARD_NOTE).into_element());
        }
        Answer::Placement => {
            let (buttons, under) =
                super::placement::actions(app, &shown.id, shown.placement.as_ref());
            row.extend(buttons);
            below.extend(under);
        }
        Answer::None => {}
    }
    if history {
        below.push(quiet(app, inbox::HISTORY_NOTE).into_element());
    } else if !shown.unread {
        let id = shown.id.clone();
        row.push(button(
            app,
            inbox::MARK_UNREAD,
            ButtonKind::Ghost,
            "btn-inbox-unread",
            move || app.inbox_unread(&id),
        ));
    }
    if let Some(task) = shown.task.clone() {
        let live = Live::Task(Id::from(task.as_str()));
        row.push(button(
            app,
            format!("{} {task}", inbox::OPEN_TASK),
            ButtonKind::Ghost,
            "btn-inbox-task",
            move || app.open_live(live.clone()),
        ));
    }
    let mut out = vec![
        view()
            .flex_row()
            .flex_wrap()
            .gap(px(8.0))
            .children(row)
            .into_element(),
    ];
    out.extend(below);
    out
}

pub(super) fn inspected(app: AppState, shown: Inspector, history: bool) -> AnyElement {
    let form = app.form;
    let mut parts = vec![title(app, &shown)];
    parts.extend(actions(app, &shown, history));
    parts.extend(
        shown.facts.iter().map(|(label, value)| {
            label_value(app, *label, plain(app, value.clone()).into_element())
        }),
    );
    if let Some(summary) = shown.summary.clone() {
        parts.push(h3(app, inbox::SUMMARY, None));
        parts.push(plain(app, summary).into_element());
    }
    match &shown.placement {
        Some(proposal) => parts.extend(super::placement::proposal(app, proposal)),
        None => parts.extend(artifacts(app, &shown.artifacts)),
    }
    if let Some(outcome) = shown.outcome.clone() {
        parts.push(h3(app, inbox::OUTCOME, None));
        parts.push(plain(app, outcome).into_element());
        parts.extend(
            shown
                .note
                .clone()
                .map(|note| quiet(app, format!("“{note}”")).into_element()),
        );
    }
    let body = view()
        .test_id("inspector-body")
        .gap(px(if form == Form::Terminal { 0.0 } else { 8.0 }))
        .children(parts);
    match form {
        Form::Terminal => body.into_element(),
        Form::Desktop | Form::Phone => view().px(px(16.0)).py(px(14.0)).child(body).into_element(),
    }
}
