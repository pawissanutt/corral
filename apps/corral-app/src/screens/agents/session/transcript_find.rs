//! Find in the loaded conversation (`model::session::find`): the find bar over the transcript
//! with the field, how many matches and which one stands, the walk between them (each brought
//! into view in the transcript), the current match's words, and what was not searched because
//! it is not loaded. Nothing is read to search: older pages stay the reader's to load. Keys as
//! the job output's find: Ctrl+F opens it (from the composer too), Enter and Shift+Enter walk,
//! Escape leaves. test ids `transcript-find`, `field-transcript-find`, `btn-find-next`,
//! `btn-find-previous`, `btn-find-close`, `transcript-find-note`.

use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::session::Transcript;
use crate::model::session::find::{TranscriptFind, step};
use crate::model::session::transcript::Shared;
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color};

use super::super::transcript::{Reader, line};
use super::agents_tab::cell;
use super::cards::quiet;

/// A search with no walk yet stands on the newest match.
const NEWEST: usize = usize::MAX;

/// What the find bar keeps while the conversation shows.
#[derive(Clone, Copy)]
pub(super) struct Finding {
    pub(super) open: Signal<bool>,
    query: Signal<String>,
    at: Signal<usize>,
    field: ElementRef,
}

impl Finding {
    pub(super) fn new() -> Self {
        Self {
            open: signal(false),
            query: signal(String::new()),
            at: signal(NEWEST),
            field: element_ref(),
        }
    }

    pub(super) fn open(self) {
        self.open.set(true);
        after_answer(move || self.field.focus());
    }

    fn leave(self) {
        self.open.set(false);
        self.query.set(String::new());
        self.at.set(NEWEST);
    }
}

/// Whether nothing (a sheet, a menu, an overlay) stands over the page.
fn page_has_keys(app: AppState) -> bool {
    app.overlay_over_page().is_none()
}

/// Ctrl+F opens the find bar on desktop and in a terminal, from a field too; while it is open
/// Shift+Enter walks back and Escape leaves.
fn keys(app: AppState, finding: Finding, walk: impl Fn(isize) + Clone + 'static) {
    if app.form == Form::Phone {
        return;
    }
    let always = KeyOptions {
        when: When::Always,
        ..KeyOptions::default()
    };
    app.bind_while_shown(move || {
        on_key_with("ctrl+f", always, move |_| {
            if page_has_keys(app) {
                finding.open();
            }
        });
    });
    effect(move || {
        if !finding.open.get() || !app.binds_keys() {
            return;
        }
        let back = walk.clone();
        on_key_with("shift+enter", always, move |_| {
            if page_has_keys(app) {
                back(-1);
            }
        });
        on_key_with("escape", always, move |_| {
            if page_has_keys(app) {
                finding.leave();
            }
        });
    });
}

/// The find bar over the transcript `said`, shown while `finding` is open; each walk brings
/// the current match into `reader`'s view.
pub(super) fn bar(
    app: AppState,
    reader: Reader,
    said: Memo<Option<Shared<Transcript>>>,
    finding: Finding,
) -> AnyElement {
    let found = computed(move || {
        let query = finding.query.get();
        let at = finding.at.get();
        said.with(|t| t.as_ref().and_then(|t| t.find(&query, at)))
    });
    let reveal = move || {
        let target = found.with_untracked(|f| {
            f.as_ref()
                .and_then(|f| f.found.as_ref())
                .map(|f| (f.anchor.clone(), f.key.clone()))
        });
        let scope = said.with_untracked(|t| t.as_ref().map(|t| t.scope.to_string()));
        if let (Some((anchor, key)), Some(scope)) = (target, scope) {
            let reader = reader.clone();
            after_answer(move || {
                reader.reveal(&scope, &anchor, key.as_deref());
            });
        }
    };
    let shown = reveal.clone();
    let walk = move |delta: isize| {
        let total = found.with_untracked(|f| f.as_ref().map_or(0, |f| f.total));
        if let Some(next) = step(finding.at.get_untracked(), total, delta) {
            finding.at.set(next);
            shown();
        }
    };
    keys(app, finding, walk.clone());
    dynamic(move || {
        finding
            .open
            .get()
            .then(|| untracked(|| face(app, finding, found, walk.clone(), reveal.clone())))
    })
}

fn face(
    app: AppState,
    finding: Finding,
    found: Memo<Option<TranscriptFind>>,
    walk: impl Fn(isize) + Clone + 'static,
    reveal: impl Fn() + Clone + 'static,
) -> AnyElement {
    let form = app.form;
    after_answer(move || finding.field.focus());
    let typed_reveal = reveal.clone();
    let submit = walk.clone();
    let field = copyable_input(app, Some(finding.field), move || finding.query.get())
        .test_id("field-transcript-find")
        .label("Find in the loaded conversation")
        .placeholder("Find in the loaded conversation")
        .on_change(move |typed: &str| {
            finding.query.set(typed.to_owned());
            finding.at.set(NEWEST);
            if !typed.trim().is_empty() {
                typed_reveal();
            }
        })
        .on_submit(move |_: &str| submit(1))
        .flex_1()
        .min_w(px(0.0))
        .text_color(color(Token::Ink));
    let field = match form {
        Form::Terminal => field.bg(AdaptiveColor::TRANSPARENT).into_element(),
        Form::Desktop | Form::Phone => field
            .font_family(FONT_TEXT)
            .text_size(px(if form == Form::Phone { 16.0 } else { 13.0 }))
            .min_h(px(if form == Form::Phone { 44.0 } else { 30.0 }))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(color(Token::Bg))
            .border_1()
            .border_color(color(Token::Rule2))
            .focus(|s| s.border_color(color(Token::Focus)))
            .into_element(),
    };
    let count = cell(
        form,
        move || found.with(|f| f.as_ref().map(|f| f.count.clone()).unwrap_or_default()),
        Token::Ink2,
        true,
    )
    .flex_shrink_0();
    let back = walk.clone();
    let previous = button_with(
        app,
        "Previous",
        ButtonKind::Quiet,
        ButtonOptions {
            key_hint: Some("Shift+⏎"),
            ..ButtonOptions::default()
        },
        "btn-find-previous",
        move || back(-1),
    );
    let next = button_with(
        app,
        "Next",
        ButtonKind::Quiet,
        ButtonOptions {
            key_hint: Some("⏎"),
            ..ButtonOptions::default()
        },
        "btn-find-next",
        move || walk(1),
    );
    let close = button_with(
        app,
        "Done",
        ButtonKind::Quiet,
        ButtonOptions {
            key_hint: Some("esc"),
            ..ButtonOptions::default()
        },
        "btn-find-close",
        move || finding.leave(),
    );
    let gap = px(if form == Form::Terminal { 16.0 } else { 8.0 });
    let row = view()
        .flex_row()
        .items_center()
        .gap(gap)
        .child(field)
        .child(count)
        .child(previous)
        .child(next)
        .child(close);
    // The current match's words and who wrote them, built again only when they change.
    let current = computed(move || {
        found.with(|f| {
            f.as_ref()
                .and_then(|f| f.found.as_ref())
                .map(|f| (f.author.clone(), f.excerpt.clone()))
        })
    });
    let excerpt = dynamic(move || {
        let (author, excerpt) = current.get()?;
        Some(untracked(|| {
            view()
                .flex_row()
                .items_center()
                .gap(gap)
                .child(cell(form, author, Token::Ink3, false).flex_shrink_0())
                .child(line(app, &excerpt, 12.5, Token::Ink2))
                .into_element()
        }))
    });
    let note = computed(move || found.with(|f| f.as_ref().and_then(|f| f.note.clone())));
    let unsearched = dynamic(move || {
        let note = note.get()?;
        Some(untracked(|| {
            quiet(form, note)
                .test_id("transcript-find-note")
                .into_element()
        }))
    });
    let column = view()
        .test_id("transcript-find")
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(row)
        .child(excerpt)
        .child(unsearched);
    match form {
        Form::Terminal => view()
            .flex_none()
            .child(column.px(term::cells(1.0)))
            .child(term::hrule())
            .into_element(),
        _ => column
            .flex_none()
            .px(px(if form == Form::Phone { 12.0 } else { 18.0 }))
            .py(px(8.0))
            .border_b(px(1.0))
            .border_color(color(Token::Rule))
            .into_element(),
    }
}
