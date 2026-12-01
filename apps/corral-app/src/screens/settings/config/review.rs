//! Review: the draft's changes per file of the set before Save. Desktop and web show it as a
//! modal sheet over the section, a terminal as the content pane's full view (both trap the
//! keyboard; Escape, the scrim and Close close it and the keyboard returns to Review); the
//! phone shows it as the section's whole page, Back to editing above it. A tab per changed
//! file (`config-review-file-<n>`), then the file's hunks (`config-review-hunk-<n>`), each with
//! the key it changes and Open field (`btn-config-review-open-<n>`: the field, or the file as
//! text when the form has no field for it), as a unified line diff. Discard and Save
//! (`btn-config-review-discard`, `btn-config-review-save`) act as the save bar's do; Save is off
//! while the live check of the draft found problems, which are then listed over the tabs
//! (`config-review-problems`, each placed one's `btn-config-review-problem-<n>` closing Review
//! and opening its field). A refused or failed save closes Review, so the reasons over the page
//! (`config/notices.rs`) show with their ways to the fields. IDs: `config-review` (the sheet or
//! page), `config-review-done` (Close), `btn-config-review-close` (the phone's Back to editing).

use nsh_core::prelude::*;

use super::super::parts::{button_row, cell, mono_cell};
use crate::model::Form;
use crate::model::settings::form;
use crate::model::settings::live_check;
use crate::model::settings::save_review::{self, FileReview, Hunk, Mark, plural};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button, button_with};
use crate::ui::kit::overlay::{self, Modal};
use crate::ui::kit::text::mono;
use crate::ui::term;
use crate::ui::tokens::{Token, color};

/// The desktop dialog's width: room for a TOML line beside two line numbers.
const WIDTH: f32 = 760.0;

/// What Review shows: the file chosen, the changed files, the summary, and Save's state.
#[derive(Clone, PartialEq)]
struct Shown {
    file: String,
    files: Vec<FileReview>,
    summary: save_review::Summary,
    blocking: usize,
    /// The live check's problems, listed above the tabs while they hold Save.
    live: Vec<crate::model::settings::editor::Reason>,
    waiting: bool,
}

fn read(app: AppState) -> Option<Shown> {
    app.settings.with(|state| {
        let editor = &state.config;
        if !editor.reviewing() {
            return None;
        }
        Some(Shown {
            file: editor.review.clone().unwrap_or_default(),
            files: save_review::review(editor),
            summary: save_review::summary(editor),
            blocking: state.live_blocking(),
            live: editor.live_reasons().cloned().collect(),
            waiting: editor.waiting.is_some(),
        })
    })
}

/// Review closes on its own once the draft has nothing left to review (saved, discarded).
fn close_when_clean(app: AppState) {
    let stale = computed(move || {
        app.settings
            .with(|state| state.config.review.is_some() && !state.config.dirty())
    });
    effect(move || {
        if stale.get() {
            untracked(|| app.close_review());
        }
    });
}

/// Review closes when a save is refused or fails (a refusal's reasons or a problem newly said,
/// the request settled), so the notices over the page show why, each with its way to the field.
/// The live check's marks never close it: they are not a save's answer.
fn close_when_refused(app: AppState) {
    let answer = computed(move || {
        app.settings.with(|state| {
            let editor = &state.config;
            let refused: Vec<String> = editor
                .reasons
                .iter()
                .filter(|reason| !reason.live)
                .map(|reason| reason.line.clone())
                .collect();
            (editor.waiting.is_some(), refused, editor.problem.clone())
        })
    });
    let seen = stored(None::<(bool, Vec<String>, Option<String>)>);
    effect(move || {
        let now = answer.get();
        let before = seen.replace(Some(now.clone()));
        let (waiting, refused, problem) = now;
        let said = !refused.is_empty() || problem.is_some();
        if before.is_some()
            && !waiting
            && said
            && untracked(|| app.settings.with(|state| state.config.reviewing()))
        {
            untracked(|| app.close_review());
        }
    });
}

/// The modal sheet, mounted under the save bar; nothing on the phone, whose page shows Review
/// in its place (`page`). Closing hands the keyboard back to `opener`.
pub(super) fn sheet(app: AppState, opener: ElementRef) -> AnyElement {
    close_when_clean(app);
    close_when_refused(app);
    if app.form == Form::Phone {
        return view().into_element();
    }
    overlay::modal_wide(
        app,
        WIDTH,
        move || app.settings.with(|state| state.config.reviewing()),
        move || {
            app.close_review();
            after_answer(move || opener.focus());
        },
        move || Modal {
            test_id: "config-review".into(),
            title: "Review unsaved changes".into(),
            sub: Some(
                "Sent once on Save; comments and tables the form does not show are kept.".into(),
            ),
            body: body(app),
            foot: Some(actions(app)),
            done: Some("Close".into()),
            confirm: None,
        },
    )
}

/// The phone's Review: the section's page while it is open, Back to editing above it.
pub(in crate::screens::settings) fn page(app: AppState) -> AnyElement {
    let back = button(
        app,
        "Back to editing",
        ButtonKind::Ghost,
        "btn-config-review-close",
        move || app.close_review(),
    );
    view()
        .test_id("config-review")
        .min_w(px(0.0))
        .gap(px(10.0))
        .px(px(16.0))
        .pt(px(8.0))
        .child(view().flex_row().child(back))
        .child(body(app))
        .child(actions(app))
        .into_element()
}

/// Whether Review shows on the phone, in the section's page.
pub(in crate::screens::settings) fn open(app: AppState) -> Memo<bool> {
    computed(move || app.settings.with(|state| state.config.reviewing()))
}

/// The summary, the files' tabs and the chosen file's hunks, following the draft.
fn body(app: AppState) -> AnyElement {
    let shown = computed(move || read(app));
    dynamic(move || {
        let shown = shown.get()?;
        Some(untracked(move || {
            let summary = format!(
                "{} · {}",
                shown.summary.line(),
                if shown.blocking > 0 {
                    live_check::fix_first(shown.blocking)
                } else {
                    "Each hunk opens its field.".into()
                }
            );
            let chosen = shown
                .files
                .iter()
                .position(|file| file.name == shown.file)
                .unwrap_or(0);
            let mut parts = vec![
                cell(
                    app,
                    summary,
                    if shown.blocking > 0 {
                        Token::Fail
                    } else {
                        Token::Ink3
                    },
                    false,
                )
                .into_element(),
            ];
            if shown.blocking > 0 && !shown.live.is_empty() {
                parts.push(super::notices::checked(app, shown.live.clone(), true));
            }
            parts.push(tabs(app, &shown.files, chosen));
            if let Some(file) = shown.files.get(chosen) {
                if file.hunks.is_empty() {
                    parts.push(
                        cell(app, "No line changes in this file.", Token::Ink3, false)
                            .into_element(),
                    );
                }
                for (at, hunk) in file.hunks.iter().enumerate() {
                    parts.push(hunk_view(app, &file.name, at, hunk));
                }
            }
            view()
                .min_w(px(0.0))
                .gap(px(if app.form == Form::Terminal {
                    0.0
                } else {
                    10.0
                }))
                .children(parts)
                .into_element()
        }))
    })
    .into_element()
}

/// One press per changed file, with the lines it adds and removes.
fn tabs(app: AppState, files: &[FileReview], chosen: usize) -> AnyElement {
    let buttons = files
        .iter()
        .enumerate()
        .map(|(at, file)| {
            let (added, removed) = file.counts();
            let changes = file
                .changes
                .map_or_else(|| "edited".to_owned(), |n| plural(n, "change"));
            let name = file.name.clone();
            button(
                app,
                format!("{} · {changes} · +{added} −{removed}", file.name),
                if at == chosen {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                },
                format!("config-review-file-{at}"),
                move || {
                    let name = name.clone();
                    app.act(app.settings, move |state, _| state.review_file(name));
                },
            )
        })
        .collect();
    view()
        .min_w(px(0.0))
        .child(button_row(app, buttons))
        .into_element()
}

/// A hunk: its head with the key it changes and Open field, then its lines.
fn hunk_view(app: AppState, file: &str, at: usize, hunk: &Hunk) -> AnyElement {
    let key_words = hunk.key.as_ref().map_or_else(
        || "no key".to_owned(),
        |key| match form::locate(key) {
            Some(_) => format!("{key} · {}", form::place(key)),
            None => key.to_string(),
        },
    );
    let file = file.to_owned();
    let key = hunk.key.clone();
    let open = button(
        app,
        "Open field",
        ButtonKind::Quiet,
        format!("btn-config-review-open-{at}"),
        move || {
            let (file, key) = (file.clone(), key.clone());
            app.act(app.settings, move |state, _| state.open_hunk(file, key));
        },
    );
    let head = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .child(mono_cell(app, hunk.head(), Token::Ink3))
        .child(mono_cell(app, key_words, Token::Ink))
        .child(open);
    let phone = app.form == Form::Phone;
    let lines = hunk.lines.iter().map(|line| {
        let number = |n: Option<usize>| n.map_or_else(String::new, |n| n.to_string());
        let numbers = if phone {
            format!("{:>4}", number(line.new))
        } else {
            format!("{:>4} {:>4}", number(line.old), number(line.new))
        };
        let (fill, ink) = match line.mark {
            Mark::Added => (Some(Token::DiffAdd), Token::DiffAddText),
            Mark::Removed => (Some(Token::DiffDel), Token::DiffDelText),
            Mark::Same => (None, Token::Ink2),
        };
        let row = view()
            .flex_row()
            .min_w(px(0.0))
            .child(
                mono(app, format!("{numbers} {} ", line.mark.sign()))
                    .text_color(color(Token::Ink4)),
            )
            .child(
                mono(app, line.text.clone())
                    .flex_1()
                    .min_w(px(0.0))
                    .text_color(color(ink)),
            );
        match fill {
            Some(fill) => row.bg(color(fill)).into_element(),
            None => row.into_element(),
        }
    });
    let lines = view().min_w(px(0.0)).children(lines.collect::<Vec<_>>());
    let framed = view()
        .test_id(&format!("config-review-hunk-{at}"))
        .min_w(px(0.0))
        .child(head)
        .child(lines);
    if app.form == Form::Terminal {
        framed.child(term::blank()).into_element()
    } else {
        framed
            .gap(px(4.0))
            .p(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(color(Token::Rule))
            .into_element()
    }
}

/// Discard and Save, as the save bar's; Save off while it would be refused or is under way.
fn actions(app: AppState) -> AnyElement {
    let state = computed(move || {
        app.settings.with(|state| {
            (
                state.live_blocking(),
                state.config.waiting.is_some(),
                state.config.dirty(),
            )
        })
    });
    dynamic(move || {
        let (blocking, waiting, dirty) = state.get();
        untracked(move || {
            let wide = app.form == Form::Phone;
            button_row(
                app,
                vec![
                    button_with(
                        app,
                        "Discard all",
                        ButtonKind::Ghost,
                        ButtonOptions {
                            disabled: waiting || !dirty,
                            wide,
                            danger: true,
                            ..ButtonOptions::default()
                        },
                        "btn-config-review-discard",
                        move || app.act(app.settings, |state, _| state.discard_config()),
                    ),
                    button_with(
                        app,
                        "Save",
                        ButtonKind::Primary,
                        ButtonOptions {
                            disabled: waiting || !dirty || blocking > 0,
                            wide,
                            ..ButtonOptions::default()
                        },
                        "btn-config-review-save",
                        move || app.save_config(),
                    ),
                ],
            )
        })
    })
    .into_element()
}
