//! The save bar pinned under every Workspace section (the phone's bar in place of its tabs):
//! what the draft changes ("3 unsaved changes in 2 files", `config-status`), Review
//! (`btn-config-review`, which opens the review sheet and takes the keyboard back when it
//! closes), Discard (`btn-config-discard`), Save (`btn-config-save`; Ctrl+S from any field) and
//! Read again (`btn-config-reload`). Save is off while the live check of the draft as it is now
//! found problems, which the words then say ("Fix 2 problems first"); a check under way or
//! unavailable never holds it. The terminal has no key layer of its own here (its letters
//! are place keys), so the same buttons show, Save with its `^S`.

use nsh_core::prelude::*;

use super::review;
use crate::model::Form;
use crate::model::settings::automation;
use crate::model::settings::form::{self, Live};
use crate::model::settings::live_check;
use crate::model::settings::save_review::{self, Summary};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::page::measured_bar;
use crate::ui::tokens::{MEASURE_FORM, Token, color};

/// The save bar's measure: the section's, with the 24 pt the bar and the body each pad their
/// sides with, so the bar's edge stands under the section's.
const BAR_MEASURE: f32 = MEASURE_FORM + 2.0 * 24.0;

/// What the bar shows, read once per change of the editor or the feed.
#[derive(Clone, PartialEq)]
struct Shown {
    dirty: bool,
    automation_blocked: bool,
    waiting: bool,
    loaded: bool,
    status: String,
    summary: Summary,
    blocking: usize,
}

/// The words beside the buttons.
fn words(app: AppState, shown: &Shown) -> String {
    if shown.automation_blocked {
        return automation::UNAVAILABLE.into();
    }
    if !shown.dirty || shown.waiting {
        return shown.status.clone();
    }
    let changed = if app.form == Form::Terminal {
        shown.summary.short()
    } else {
        shown.summary.line()
    };
    if shown.blocking > 0 {
        format!("{changed} · {}", live_check::fix_first(shown.blocking))
    } else {
        changed
    }
}

/// The bar, and the review sheet it opens.
pub(super) fn bar(app: AppState) -> AnyElement {
    let state = computed(move || {
        app.settings.with(|state| {
            let editor = &state.config;
            let live = Live::of(editor);
            Shown {
                dirty: editor.dirty(),
                automation_blocked: automation::save_blocked(
                    app.automations_available(),
                    editor.saved_view().as_deref(),
                    &editor.view(),
                ),
                waiting: editor.waiting.is_some(),
                loaded: editor.saved.is_some(),
                status: form::status(editor, &live),
                summary: save_review::summary(editor),
                blocking: state.live_blocking(),
            }
        })
    });
    // Review hands the keyboard back here when it closes.
    let opener = element_ref();
    let bar = dynamic(move || {
        let shown = state.get();
        untracked(move || {
            let wide = app.form == Form::Phone;
            let action = |label: &'static str,
                          kind: ButtonKind,
                          id: &'static str,
                          disabled: bool,
                          focus: Option<ElementRef>,
                          run: fn(AppState)| {
                button_with(
                    app,
                    label,
                    kind,
                    ButtonOptions {
                        disabled,
                        wide,
                        focus,
                        // Ctrl+S saves from any field (`state::keys`); the terminal shows it.
                        key_hint: (id == "btn-config-save" && app.form == Form::Terminal)
                            .then_some("^S"),
                        ..ButtonOptions::default()
                    },
                    id,
                    move || run(app),
                )
            };
            let off = !shown.dirty || shown.waiting;
            // The phone's bar has room for three: Review while there is something to review,
            // Read again while there is not.
            let mut actions = Vec::new();
            if !(wide && !shown.dirty) {
                actions.push(action(
                    "Review",
                    ButtonKind::Ghost,
                    "btn-config-review",
                    off,
                    Some(opener),
                    |app| app.open_review(),
                ));
            }
            actions.extend([
                action(
                    "Discard",
                    ButtonKind::Ghost,
                    "btn-config-discard",
                    off,
                    None,
                    |app| app.act(app.settings, |state, _| state.discard_config()),
                ),
                action(
                    "Save",
                    ButtonKind::Primary,
                    "btn-config-save",
                    off || shown.automation_blocked || shown.blocking > 0,
                    None,
                    |app| app.save_config(),
                ),
            ]);
            if !(wide && shown.dirty) {
                actions.push(action(
                    "Read again",
                    ButtonKind::Quiet,
                    "btn-config-reload",
                    shown.dirty || shown.waiting || !shown.loaded,
                    None,
                    |app| app.act(app.settings, |state, _| state.reload_config()),
                ));
            }
            let words = text(words(app, &shown))
                .test_id("config-status")
                .number_of_lines(1u32)
                .text_color(color(if shown.blocking > 0 {
                    Token::Fail
                } else if shown.dirty {
                    Token::Ink
                } else {
                    Token::Ink3
                }));
            measured_bar(app, BAR_MEASURE, actions, Some(words.into_element()))
        })
    });
    view()
        .flex_none()
        .min_w(px(0.0))
        .child(bar)
        .child(review::sheet(app, opener))
        .into_element()
}
