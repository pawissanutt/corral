//! An owner question's answer card, in the composer's place (`dock.answer`): the card's title
//! with Close, its context, one tab per question and Review (`✓` answered, `○` open), the shown
//! question bold with `· choose any` for a multi-choice one, its numbered options with `●`/`○`,
//! the owner's own words where it takes them, and Send answers, which goes to the first
//! unanswered question until every one has an answer. Review lists each answer or `○
//! unanswered`. Until the card's body is read it is the title and where the read stands, with
//! Retry after a failure. The keys: 1–9 choose, the arrows walk the options, ← → the tabs.
//!
//! A question can be paragraphs long, and corral-pi titles an `ask_user` card with its first
//! question cut to 160 bytes. The card keeps what answers it in view however short its window:
//! its head (the title, cut to two lines, one in a terminal), the tabs (one row, scrolling
//! sideways), the phone's answer fields (else the field of a words-only question), where it
//! stands and Send stay put, and the context, full question, options and remaining fields, or
//! Review, scroll between them (`answer-body`). The body
//! takes what the window leaves of the page's head, the rest of the card and, while there is
//! room, some of the conversation: half the window at most, less a phone's keyboard. If the
//! controls leave too little room for a line of text, the whole card scrolls instead. Each
//! question and Review opens at the body's top. A question that takes only words gives its
//! field the keys, as it is outside the body; otherwise the body has them (PgDn / PgUp, Tab
//! in), and the first Down reaches option 1. No option takes the focus as it is drawn: a
//! terminal scrolls to what takes the focus, past a long question's opening.
//! test ids `answer-body`, `seg-answer-<n>`, `seg-answer-review`, `opt-<card>-<n>`,
//! `field-answer-<card>-<n>`, `field-answer-<card>-<n>-note`, `review-<n>`, `btn-send-answers`,
//! `btn-answer-close`, `card-read`, `btn-cards-retry`, and a harness question's
//! `btn-answer-decline` beside Send.

use std::cell::Cell;
use std::rc::Rc;

use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::session::{Action, AnswerCard, AnswerTab, SessionPage, TextRow};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::marks::hue_ink;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color};

use super::super::run;
use super::cards::{foot_row, frame_with, options_list, quiet, sized, slot, standing, words};
use super::decision::text_row;

/// What the window keeps besides the card, and the least of the question the body shows while
/// it fits, in points (a terminal's in rows).
#[derive(Debug, Clone, Copy)]
struct Room {
    /// What the page keeps besides the card and its conversation: its head (a desktop page's
    /// head and tabs, a phone's title bar, a terminal's head), the dock's line, the status row.
    head: f32,
    /// The conversation left in view while the window has room for it.
    keep: f32,
    /// Three lines of the question.
    least: f32,
}

const fn room(form: Form) -> Room {
    match form {
        Form::Desktop => Room {
            head: 120.0,
            keep: 120.0,
            least: 54.0,
        },
        Form::Phone => Room {
            head: 104.0,
            keep: 96.0,
            least: 60.0,
        },
        Form::Terminal => Room {
            head: 4.0,
            keep: 6.0,
            least: 3.0,
        },
    }
}

/// The longest a tab is before its header is cut, in points (a terminal's in columns).
const TAB_MOST: f32 = 180.0;
const TERM_TAB_MOST: f32 = 24.0;

/// The answer card in the composer's place, built once per card.
pub(super) fn answer(app: AppState, page: Memo<SessionPage>) -> AnyElement {
    let card = computed(move || page.with(|p| p.dock.answer.clone()));
    let id = computed(move || card.with(|c| c.as_ref().map(|c| c.card.clone())));
    dynamic(move || id.get().map(|_| untracked(|| answer_card(app, card))))
}

fn answer_card(app: AppState, card: Memo<Option<AnswerCard>>) -> AnyElement {
    let form = app.form;
    let test_id = untracked(|| card.with(|c| c.as_ref().map(|c| c.id.clone()).unwrap_or_default()));
    let close = untracked(|| card.with(|c| c.as_ref().map(|c| c.close.clone())));
    let close = close.map(|action| {
        button_with(
            app,
            "Close",
            ButtonKind::Quiet,
            ButtonOptions {
                key_hint: Some("Esc"),
                ..ButtonOptions::default()
            },
            "btn-answer-close",
            move || run(app, action.clone()),
        )
    });
    let context = computed(move || {
        card.with(|c| c.as_ref().map(|c| (c.meta.clone(), c.body.clone(), c.more)))
    });
    let context = dynamic(move || {
        let (meta, body, more) = context.get()?;
        untracked(|| {
            let rows: Vec<AnyElement> = [
                meta.map(|meta| quiet(form, meta).into_element()),
                body.map(|body| words(form, body, color(Token::Ink2)).into_element()),
                more.then(|| quiet(form, "… more in the transcript").into_element()),
            ]
            .into_iter()
            .flatten()
            .collect();
            (!rows.is_empty()).then(|| view().gap(px(4.0)).children(rows).into_element())
        })
    });
    let tabs =
        computed(move || card.with(|c| c.as_ref().map(|c| c.tabs.clone()).unwrap_or_default()));
    tab_keys(app, tabs);
    let revealed = Rc::new(Cell::new(None::<usize>));
    let tabs = dynamic(move || {
        let tabs = tabs.get();
        let revealed = revealed.clone();
        (!tabs.is_empty()).then(|| untracked(|| tab_row(app, &tabs, &revealed)))
    });
    let shown = computed(move || {
        card.with(|c| {
            c.as_ref()
                .and_then(|c| c.question.as_ref().map(|q| q.index))
        })
    });
    let question = dynamic(move || {
        shown
            .get()
            .map(|index| untracked(|| question(app, card, index)))
    });
    let fields = dynamic(move || {
        shown
            .get()
            .and_then(|index| untracked(|| pinned_words(app, card, index)))
    });
    let review = computed(move || card.with(|c| c.as_ref().and_then(|c| c.review.clone())));
    let review = dynamic(move || {
        review.get().map(|review| {
            untracked(|| {
                let rows: Vec<AnyElement> = review
                    .rows
                    .into_iter()
                    .enumerate()
                    .map(|(n, row)| {
                        let (said, ink) = match row.answer {
                            Some(answer) => (answer, color(Token::Ink)),
                            None => ("○ unanswered".to_owned(), hue_ink(Hue::Held)),
                        };
                        let action = row.action;
                        let line = view()
                            .test_id(&format!("review-{n}"))
                            .role(AccessibilityRole::Button)
                            .label(format!("{}: {said}", row.question))
                            .cursor_pointer()
                            .on_press(move || run(app, action.clone()))
                            .gap(px(2.0))
                            .child(quiet(form, row.question))
                            .child(words(form, said, ink).font_weight(FontWeight::SEMIBOLD));
                        match form {
                            Form::Terminal => line.into_element(),
                            _ => line
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(color(Token::Hover)))
                                .into_element(),
                        }
                    })
                    .collect();
                view()
                    .role(AccessibilityRole::List)
                    .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
                    .children(rows)
                    .into_element()
            })
        })
    });
    let state = computed(move || {
        card.with(|c| {
            c.as_ref()
                .map(|c| (c.read.clone(), c.sending, c.inert.clone()))
        })
    });
    let state = dynamic(move || {
        let (read, sending, inert) = state.get()?;
        untracked(|| standing(app, read, sending, inert.as_deref()))
    });
    let foot = computed(move || {
        card.with(|c| {
            c.as_ref().and_then(|c| {
                Some((
                    c.send.clone()?,
                    c.sending || c.inert.is_some(),
                    c.decline.clone(),
                ))
            })
        })
    });
    let foot = dynamic(move || {
        let (send, held, decline) = foot.get()?;
        Some(untracked(|| {
            let note = send
                .note
                .map(|note| words(form, note, hue_ink(Hue::Held)).into_element());
            let action = send.action;
            let pressed = button_with(
                app,
                send.label,
                if send.ready {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                },
                ButtonOptions {
                    disabled: held,
                    wide: form == Form::Phone,
                    ..ButtonOptions::default()
                },
                send.id,
                move || run(app, action.clone()),
            );
            // A harness question's Decline tells the harness no answer is coming.
            let declined = decline.map(|action| {
                button_with(
                    app,
                    "Decline",
                    ButtonKind::Quiet,
                    ButtonOptions {
                        disabled: held,
                        wide: form == Form::Phone,
                        ..ButtonOptions::default()
                    },
                    "btn-answer-decline",
                    move || run(app, action.clone()),
                )
            });
            foot_row(app, note, declined.into_iter().chain([pressed]).collect())
        }))
    });
    let filled = computed(move || {
        card.with(|c| {
            c.as_ref().is_some_and(|c| {
                c.meta.is_some()
                    || c.body.is_some()
                    || c.more
                    || c.question.is_some()
                    || c.review.is_some()
            })
        })
    });
    // What the card takes besides its body, as last laid out: the body takes what the window
    // leaves of it.
    let (whole, shown_body) = (signal(0.0f32), signal(0.0f32));
    let space = computed(move || answer_space(form, (whole.get() - shown_body.get()).max(0.0)));
    let compact = computed(move || space.get().1);
    let surface = element_ref();
    let scroller = element_ref();
    opening(card, scroller, surface, compact);
    let surface_offset = Rc::new(Cell::new(px(0.0)));
    if form == Form::Terminal {
        compact_page_keys(
            app,
            surface,
            compact,
            computed(move || space.get().2),
            surface_offset.clone(),
        );
    }
    // Keep both containers mounted through a resize so an editing field keeps its identity.
    // Only one container scrolls vertically at a time.
    let body = scroll()
        .test_id("answer-body")
        .element_ref(&scroller)
        .focusable(move || !compact.get())
        .scrollable(move || !compact.get())
        .keyboard_taps(KeyboardTaps::Handled)
        .min_w(px(0.0))
        .max_h(move || {
            let (body, compact, _) = space.get();
            if compact {
                nsh_core::geometry::auto()
            } else {
                body.into()
            }
        })
        .style_when(move || !filled.get(), |s| s.hidden())
        .on_layout(move |frame: &Bounds<Points>| settle(shown_body, frame.size.height.0))
        .child(
            view()
                .min_w(px(0.0))
                .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
                .children(vec![context, question, review]),
        )
        .into_element();
    // The title is cut: corral-pi's is the first question, drawn whole in the body.
    let framed = slot(
        app,
        frame_with(
            app,
            &test_id,
            move || card.with(|c| c.as_ref().map(|c| c.title.clone()).unwrap_or_default()),
            Some(if form == Form::Terminal { 1 } else { 2 }),
            close,
            vec![tabs, body, fields, state, foot],
            true,
        ),
    );
    scroll()
        .test_id("answer-surface")
        .element_ref(&surface)
        .focusable(move || compact.get())
        .scrollable(move || compact.get())
        .keyboard_taps(KeyboardTaps::Handled)
        .on_scroll(move |event: &ScrollEvent| surface_offset.set(event.offset.y))
        .min_w(px(0.0))
        .flex_none()
        .max_h(move || {
            let (_, compact, available) = space.get();
            if compact {
                available.into()
            } else {
                nsh_core::geometry::auto()
            }
        })
        .child(
            view()
                .on_layout(move |frame: &Bounds<Points>| settle(whole, frame.size.height.0))
                .child(framed),
        )
        .into_element()
}

/// In compact mode the terminal's default Page keys target the closest scroll view, even
/// when it is disabled. Route them to the outer viewport while an option has focus too.
fn compact_page_keys(
    app: AppState,
    surface: ElementRef,
    compact: Memo<bool>,
    viewport: Memo<Points>,
    offset: Rc<Cell<Points>>,
) {
    effect(move || {
        if !compact.get() {
            return;
        }
        let offset = offset.clone();
        app.bind_while_shown(move || {
            for (key, step) in [("pageup", -1.0), ("pagedown", 1.0)] {
                let offset = offset.clone();
                on_key_with(
                    key,
                    KeyOptions {
                        when: When::NotEditing,
                        ..KeyOptions::default()
                    },
                    move |_| {
                        let top = offset.get().0;
                        let size = viewport.get_untracked().0;
                        surface.scroll_to(point(px(0.0), px((top + step * size).max(0.0))), false);
                    },
                );
            }
        });
    });
}

/// Keeps `height` in `at` once it moves by half a point or more, so a layout that only repeats
/// itself sets nothing.
fn settle(at: Signal<f32>, height: f32) {
    if (at.get_untracked() - height).abs() >= 0.5 {
        at.set(height);
    }
}

/// Each question and Review opens at the body's top, the body holding the keys unless the
/// question takes only words, whose field takes them itself. A change within what is shown (a
/// pick, a word typed, the answer sending) keeps the scroll and the focus.
fn opening(
    card: Memo<Option<AnswerCard>>,
    scroller: ElementRef,
    surface: ElementRef,
    compact: Memo<bool>,
) {
    let place = computed(move || {
        card.with(|c| {
            let c = c.as_ref()?;
            let words_only = c
                .question
                .as_ref()
                .is_some_and(|q| q.options.is_empty() && q.words.is_some());
            (c.question.is_some() || c.review.is_some()).then(|| {
                (
                    c.question.as_ref().map(|q| q.index),
                    c.review.is_some(),
                    words_only,
                )
            })
        })
    });
    effect(move || {
        if let Some((_, _, words_only)) = place.get() {
            after_answer(move || {
                scroller.scroll_to(point(px(0.0), px(0.0)), false);
                surface.scroll_to(point(px(0.0), px(0.0)), false);
                if !words_only {
                    if compact.get_untracked() {
                        surface.focus()
                    } else {
                        scroller.focus()
                    }
                }
            });
        }
    });
}

/// The most the card's body takes before it scrolls, given the `chrome` the rest of the card
/// takes: half the window, less where the window is short, keeping the page's head, the rest of
/// the card and some of the conversation in view; once the window has no room for that
/// conversation, three lines of the question; once it has no room for those, what is left, so
/// Send stays on screen. On a phone the window is what the software keyboard, or else the home
/// indicator, and the notch leave of it: the page lifts its foot over the keyboard. A
/// terminal's in whole rows.
fn answer_space(form: Form, chrome: f32) -> (Points, bool, Points) {
    let unit = if form == Form::Terminal {
        term::rows(1.0).0
    } else {
        1.0
    };
    let Room { head, keep, least } = room(form);
    let height = if form == Form::Phone {
        let inset = safe_area();
        window().height.0 - keyboard_height().0.max(inset.bottom.0) - inset.top.0
    } else {
        window().height.0
    };
    // With the keyboard up the answer controls already leave little space. Do not
    // reserve the full page-header allowance on top of the inset.
    let head = if form == Form::Phone && keyboard_height() > px(0.0) {
        88.0
    } else {
        head
    };
    let left = height - head * unit - chrome;
    let most = (height * 0.5)
        .min(left - keep * unit)
        .max((least * unit).min(left))
        .max(0.0);
    let whole_rows = |height: f32| {
        if form == Form::Terminal {
            (height / unit).floor() * unit
        } else {
            height
        }
    };
    let line = least * unit / 3.0;
    let available = whole_rows((height - head * unit).max(line).min(height.max(0.0)));
    (px(whole_rows(most)), most < line, px(available))
}

/// ← and → show the tab before and after the shown one while no field has the keys.
fn tab_keys(app: AppState, tabs: Memo<Vec<AnswerTab>>) {
    let options = KeyOptions {
        when: When::NotEditing,
        ..KeyOptions::default()
    };
    // Not while a side pane it is drawn in is set aside, hidden over the page.
    app.bind_while_shown(move || {
        for (key, step) in [("left", -1isize), ("right", 1isize)] {
            on_key_with(key, options, move |_| {
                let action = tabs.with_untracked(|tabs| {
                    let at = tabs.iter().position(|tab| tab.selected)?;
                    let next = at.checked_add_signed(step)?;
                    tabs.get(next).map(|tab| tab.action.clone())
                });
                if let Some(action) = action {
                    run(app, action);
                }
            });
        }
    });
}

/// The question tabs: each its label with `✓` or `○`, the shown one marked. One row, which
/// scrolls sideways to the shown tab when the tabs are wider than the card, as the shown tab
/// changes (`revealed` is the one last scrolled to); a long header is cut.
fn tab_row(app: AppState, tabs: &[AnswerTab], revealed: &Rc<Cell<Option<usize>>>) -> AnyElement {
    let form = app.form;
    let selected = element_ref();
    let items: Vec<AnyElement> = tabs
        .iter()
        .map(|tab| {
            let glyph = if tab.answered { "✓" } else { "○" };
            let ink = if tab.answered {
                hue_ink(Hue::Ok)
            } else {
                color(Token::Ink3)
            };
            let label = text(tab.label.clone())
                .truncate()
                .min_w(px(0.0))
                .text_color(color(if tab.selected {
                    Token::Ink
                } else {
                    Token::Ink2
                }))
                .font_weight(if tab.selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                });
            let label = match form {
                Form::Terminal => label,
                _ => label.font_family(FONT_TEXT).text_size(px(12.5)),
            };
            let action = tab.action.clone();
            let item = view()
                .test_id(&tab.id)
                .role(AccessibilityRole::Button)
                .label(format!("{} {glyph}", tab.label))
                .accessibility_state(AccessibilityState {
                    selected: tab.selected,
                    ..AccessibilityState::default()
                })
                .when(tab.selected, |item| item.element_ref(&selected))
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .cursor_pointer()
                .on_press(move || run(app, action.clone()))
                .child(text(glyph).text_color(ink).flex_shrink_0())
                .child(label);
            match form {
                Form::Terminal => item
                    .when(tab.selected, |item| item.bg(color(Token::Sel)))
                    .max_w(term::cells(TERM_TAB_MOST))
                    .px(term::cells(1.0))
                    .into_element(),
                Form::Desktop | Form::Phone => item
                    .max_w(px(TAB_MOST))
                    .px(px(8.0))
                    .h(px(if form == Form::Phone { 36.0 } else { 26.0 }))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(color(if tab.selected {
                        Token::Ink
                    } else {
                        Token::Rule2
                    }))
                    .hover(|s| s.bg(color(Token::Hover)))
                    .into_element(),
            }
        })
        .collect();
    let at = tabs.iter().position(|tab| tab.selected);
    if at.is_some() && revealed.replace(at) != at {
        after_answer(move || {
            selected.reveal(
                RevealOptions::default()
                    .vertical(ScrollAlignment::Nearest)
                    .horizontal(ScrollAlignment::Nearest)
                    .animated(false),
            );
        });
    }
    scroll()
        .horizontal()
        .test_id("answer-tabs")
        .keyboard_taps(KeyboardTaps::Handled)
        .min_w(px(0.0))
        .child(
            view()
                .role(AccessibilityRole::Toolbar)
                .flex_row()
                .items_center()
                .gap(px(if form == Form::Terminal { 8.0 } else { 6.0 }))
                .children(items),
        )
        .into_element()
}

/// The question shown at `index`, in the card's body: its header, the question bold (`·
/// choose any`) and whole, its options, none of which takes the focus as it is drawn, and,
/// outside a phone, the owner's own words under the options.
fn question(app: AppState, card: Memo<Option<AnswerCard>>, index: usize) -> AnyElement {
    let form = app.form;
    let view_of = move || {
        card.with(|c| {
            c.as_ref()
                .and_then(|c| c.question.clone())
                .filter(|q| q.index == index)
        })
    };
    let words_only = untracked(|| view_of().is_some_and(|q| q.options.is_empty()));
    // The header and the question follow the card as it is read again, the question drawn
    // being the one the host now asks.
    let header = computed(move || view_of().and_then(|q| q.header).map(|h| h.to_uppercase()));
    let header = dynamic(move || {
        header.with(Option::is_some).then(|| {
            untracked(|| {
                sized(form, text(move || header.get().unwrap_or_default()))
                    .text_color(color(Token::Ink3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_element()
            })
        })
    });
    let asked_text = computed(move || {
        view_of().map_or_else(String::new, |q| {
            if q.multi {
                format!("{} · choose any", q.text)
            } else {
                q.text
            }
        })
    });
    let options = computed(move || view_of().map(|q| q.options).unwrap_or_default());
    let rows = options_list(app, options, Rc::new(Cell::new(true)), None, true, None);
    let fields = (!words_only && form != Form::Phone).then(|| own_words(app, card, index, false));
    view()
        .min_w(px(0.0))
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(header)
        .child(
            sized(form, text(move || asked_text.get()))
                .text_color(color(Token::Ink))
                .min_w(px(0.0))
                .font_weight(FontWeight::BOLD)
                .test_id(&format!("question-{index}")),
        )
        .child(rows)
        .children(fields)
        .into_element()
}

/// Pin words-only fields so autofocus doesn't skip the prompt. Pin option notes and words on
/// phones too: native keyboard avoidance can scroll the nearest inner scroll view even when
/// disabled, leaving part of the compact card stuck out of reach.
fn pinned_words(app: AppState, card: Memo<Option<AnswerCard>>, index: usize) -> Option<AnyElement> {
    let words_only = untracked(|| {
        card.with(|c| {
            c.as_ref()
                .and_then(|c| c.question.as_ref())
                .is_some_and(|q| q.index == index && q.options.is_empty())
        })
    });
    (words_only || app.form == Form::Phone).then(|| own_words(app, card, index, words_only))
}

/// The owner's own words for the question shown at `index`: the note on the picks and the
/// words in their place, whose Enter sends the card; `focus` gives the words the keys.
fn own_words(
    app: AppState,
    card: Memo<Option<AnswerCard>>,
    index: usize,
    focus: bool,
) -> AnyElement {
    let view_of = move || {
        card.with(|c| {
            c.as_ref()
                .and_then(|c| c.question.clone())
                .filter(|q| q.index == index)
        })
    };
    let row = computed(move || view_of().and_then(|q| q.words));
    let note_row = computed(move || view_of().and_then(|q| q.note));
    let submit = computed(move || {
        card.with(|c| {
            c.as_ref()
                .and_then(|c| c.send.as_ref().map(|send| send.action.clone()))
        })
    });
    view()
        .min_w(px(0.0))
        .style_when(
            move || row.with(Option::is_none) && note_row.with(Option::is_none),
            |s| s.hidden(),
        )
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(question_field(app, note_row, submit, false))
        .child(question_field(app, row, submit, focus))
        .into_element()
}

fn question_field(
    app: AppState,
    row: Memo<Option<TextRow>>,
    submit: Memo<Option<Action>>,
    focus: bool,
) -> AnyElement {
    let present = computed(move || row.with(Option::is_some));
    dynamic(move || {
        present.get().then(|| {
            untracked(|| {
                row.get()
                    .map(|first| text_row(app, first, row, Rc::new(Cell::new(true)), submit, focus))
            })
        })?
    })
    .into_element()
}

#[cfg(test)]
#[path = "questions_tests.rs"]
mod tests;
