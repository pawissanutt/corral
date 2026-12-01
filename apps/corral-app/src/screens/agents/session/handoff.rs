//! The conversation's own tools over the transcript, and what a lost ACP host leaves
//! (`model::session::handoff`). The tool row: Find (the find bar, `transcript_find.rs`) and
//! Copy handoff…, which opens the handoff's preview: exactly the text Copy puts on the
//! clipboard, read once as it opens, with Copy disabled when it holds no conversation text.
//! Nothing here sends: the owner pastes the handoff where they choose. The recovery panel
//! stands over the retained transcript while an attended ACP Build or Code session's host is
//! stopped or lost: what happened, Copy handoff… and New build… (the existing New build sheet,
//! for a separate worktree). test ids `transcript-tools`, `btn-transcript-find`,
//! `btn-copy-handoff`, `handoff` (`handoff-done`), `handoff-text`, `btn-handoff-copy`,
//! `acp-recovery`, `btn-recovery-handoff`, `btn-recovery-new-build`.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::session::handoff::{Handoff, Recovery, handoff, origin_for, recovery_for};
use crate::model::session::transcript::Shared;
use crate::model::session::{SessionPage, Transcript};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button, button_with};
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::overlay::{self, Modal};
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, Token, color};

use super::cards::{quiet, words};
use super::transcript_find::Finding;

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;

/// The handoff the preview shows, read as it opens; none while it is closed.
pub(super) type Shown = Signal<Option<Handoff>>;

/// Reads the handoff of the transcript `said` of the page's session now and opens its preview.
pub(super) fn opener(
    app: AppState,
    page: Memo<SessionPage>,
    said: Memo<Option<Shared<Transcript>>>,
    shown: Shown,
) -> Rc<dyn Fn()> {
    Rc::new(move || {
        let id = page.with_untracked(|p| p.id.clone());
        let env = app.env();
        let origin = app.feed.with_untracked(|feed| {
            app.session
                .with_untracked(|s| origin_for(feed, s, &id, env))
        });
        let read = said.with_untracked(|t| t.as_ref().map(|t| handoff(t, &origin)));
        shown.set(Some(read.unwrap_or_else(|| Handoff::nothing(false))));
    })
}

/// The row over the transcript: Find and Copy handoff….
pub(super) fn tools(app: AppState, finding: Finding, open: Rc<dyn Fn()>) -> AnyElement {
    let form = app.form;
    let find = button_with(
        app,
        "Find",
        ButtonKind::Quiet,
        ButtonOptions {
            compact: true,
            key_hint: (form != Form::Phone).then_some("Ctrl+F"),
            ..ButtonOptions::default()
        },
        "btn-transcript-find",
        move || finding.open(),
    );
    let copy = button_with(
        app,
        "Copy handoff…",
        ButtonKind::Quiet,
        ButtonOptions {
            compact: true,
            ..ButtonOptions::default()
        },
        "btn-copy-handoff",
        move || open(),
    );
    let row = view()
        .test_id("transcript-tools")
        .flex_row()
        .flex_none()
        .justify_end()
        .items_center()
        .gap(px(if form == Form::Terminal { 16.0 } else { 4.0 }))
        .child(find)
        .child(copy);
    match form {
        Form::Terminal => row.px(term::cells(1.0)).into_element(),
        _ => row.px(px(12.0)).py(px(2.0)).into_element(),
    }
}

/// The handoff's preview, open while `shown` holds one.
pub(super) fn sheet(app: AppState, shown: Shown) -> AnyElement {
    overlay::modal(
        app,
        move || shown.with(Option::is_some),
        move || shown.set(None),
        move || modal(app, shown),
    )
}

fn modal(app: AppState, shown: Shown) -> Modal {
    let form = app.form;
    let handoff = shown
        .get_untracked()
        .unwrap_or_else(|| Handoff::nothing(false));
    let body = match handoff.empty {
        Some(empty) => quiet(form, empty).into_element(),
        None => {
            let shown_text = text(handoff.text.clone())
                .test_id("handoff-text")
                .text_color(color(Token::Ink));
            match form {
                Form::Terminal => shown_text.into_element(),
                _ => shown_text
                    .font_family(FONT_MONO)
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .into_element(),
            }
        }
    };
    let copier = crate::ui::composer::copier(app);
    let text = handoff.text.clone();
    let copy = button_with(
        app,
        "Copy",
        ButtonKind::Primary,
        ButtonOptions {
            disabled: !handoff.copyable,
            ..ButtonOptions::default()
        },
        "btn-handoff-copy",
        move || {
            if !text.is_empty() {
                copier(&text);
                app.toast(Handoff::RECEIPT);
                shown.set(None);
            }
        },
    );
    let sub = if handoff.truncated {
        "Review exactly what Copy copies. It is truncated, and says so in its text. Nothing is sent."
    } else {
        "Review exactly what Copy copies. Nothing is sent."
    };
    Modal {
        test_id: "handoff".into(),
        title: Handoff::TITLE.into(),
        sub: Some(sub.into()),
        body,
        foot: Some(view().flex_row().justify_end().child(copy).into_element()),
        done: Some("Close".into()),
        confirm: None,
    }
}

/// The recovery panel of the page's session while its ACP host is stopped or lost.
pub(super) fn recovery(app: AppState, page: Memo<SessionPage>, open: Rc<dyn Fn()>) -> AnyElement {
    let offered = computed(move || {
        let id = page.with(|p| p.id.clone());
        let env = app.env();
        app.feed
            .with(|feed| app.session.with(|s| recovery_for(feed, s, &id, env)))
    });
    dynamic(move || {
        let offered = offered.get()?;
        let open = open.clone();
        Some(untracked(|| panel(app, offered, open)))
    })
}

fn panel(app: AppState, offered: Recovery, open: Rc<dyn Fn()>) -> AnyElement {
    let form = app.form;
    let new_build = offered.new_build.clone();
    let buttons = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(if form == Form::Terminal { 16.0 } else { 8.0 }))
        .child(button(
            app,
            "Copy handoff…",
            ButtonKind::Ghost,
            "btn-recovery-handoff",
            move || open(),
        ))
        .child(button(
            app,
            "New build…",
            ButtonKind::Ghost,
            "btn-recovery-new-build",
            move || app.run_command(new_build.clone()),
        ));
    let column = view()
        .test_id("acp-recovery")
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(words(form, offered.heading, hue_ink(Hue::Held)).font_weight(FontWeight::BOLD))
        .children(offered.reason.map(|reason| quiet(form, reason)))
        .child(words(form, offered.paragraph, color(Token::Ink2)))
        .child(buttons);
    match form {
        Form::Terminal => view()
            .flex_none()
            .child(column.px(term::cells(1.0)))
            .child(term::hrule())
            .into_element(),
        _ => column
            .flex_none()
            .px(px(if form == Form::Phone { 12.0 } else { 18.0 }))
            .py(px(10.0))
            .border_b(px(1.0))
            .border_color(color(Token::Rule))
            .bg(color(Token::Surface))
            .into_element(),
    }
}
