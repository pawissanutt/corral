//! Messages' words and thinking in a watched session's transcript: rendered Markdown at the
//! desktop's measure, and thinking muted under its bold lead, folded to one row; while every
//! thinking block of the session is hidden, one row says so and shows them again.

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::session::transcript::{Prose, Thinking};
use crate::screens::cites::cited;
use crate::screens::markdown::{chat_markdown, chat_markdown_streaming};
use crate::state::AppState;
use crate::ui::tokens::{FONT_TEXT, Token, color};

use super::parts::{disclosure, pressable, small, state};
use super::{PARAGRAPH, Written};

#[cfg(test)]
#[path = "prose_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "prose_table_tests.rs"]
mod table_tests;

/// A reply's reading measure on the desktop: its paragraphs stop here, while a table may take
/// the conversation's room beyond it (`markdown_tables.rs`).
const PROSE_MEASURE: f32 = 700.0;

/// One blink of the streaming caret, as the assistant thread's.
const BLINK_MS: f32 = 1000.0;

/// The streaming caret (`.caret`): a 7 by 14 pt block of ink, blinking; `▌` in a terminal.
pub(super) fn caret(app: AppState) -> AnyElement {
    if app.form == Form::Terminal {
        return text("▌")
            .text_color(color(Token::Ink))
            .accessibility_elements_hidden(true)
            .into_element();
    }
    let blink = motion().entering(
        MotionSpec::new(KeyframeTiming::new(BLINK_MS).infinite())
            .values(MotionChannel::Opacity, [1.0, 0.0, 1.0]),
    );
    view()
        .w(px(7.0))
        .h(px(14.0))
        .bg(color(Token::Ink))
        .accessibility_elements_hidden(true)
        .bind_motion(&blink)
        .into_element()
}

/// Words of a message: rendered Markdown within the desktop's reply measure, then where the
/// rest of a continued item stands. `live` is the words while they are still being
/// written, drawn in a view that stays as they grow.
pub(super) fn prose(app: AppState, words: &Prose, id: &str, live: Option<Written>) -> AnyElement {
    // Paragraphs keep the measure; a table may take the conversation's room beyond it.
    let cap = (app.form == Form::Desktop).then_some(PROSE_MEASURE);
    let body = match live {
        Some(live) => chat_markdown_streaming(app, live.words, live.streaming, cap),
        None => chat_markdown(app, &words.markdown, words.streaming, cap),
    };
    let after = view()
        .min_w(px(0.0))
        .when(cap.is_some(), |block| block.max_w(px(PROSE_MEASURE)));
    view()
        .min_w(px(0.0))
        .when(app.form != Form::Terminal, |block| block.mb(px(6.0)))
        .child(body)
        .child(
            after
                .children(match live {
                    // The words keep their view when the reply ends; what they cite is listed
                    // then, beside them.
                    Some(live) => Some(dynamic(move || {
                        if live.streaming.get() {
                            return None;
                        }
                        let words = live.words.get();
                        untracked(|| cited(app, &words))
                    })),
                    None => (!words.streaming)
                        .then(|| cited(app, &words.markdown))
                        .flatten(),
                })
                .children(state(app, &words.more, id, true)),
        )
        .into_element()
}

/// Thinking: a bold `thinking` lead, then the reasoning muted so it never reads as the answer;
/// folded, one row says what it hides. Pressing the lead folds or shows it; while the session
/// hides all thinking, the row is `thinking hidden · Alt+H shows it` and pressing it shows all.
/// `live` is the reasoning while it is still being written: its words are drawn in a view that
/// stays as they grow, and its lead alone is made again when its number changes, which names
/// the fold control.
pub(super) fn thinking(
    app: AppState,
    thought: &Thinking,
    id: &str,
    live: Option<Written>,
) -> AnyElement {
    let form = app.form;
    let lead = match live {
        Some(live) => {
            let thought = thought.clone();
            dynamic(move || {
                let id = live.number.get().to_string();
                untracked(|| lead(app, &thought, &id).into_element())
            })
        }
        None => lead(app, thought, id).into_element(),
    };
    let reasoning = thought.open.then(|| {
        let words = match live {
            Some(live) => text(move || bare(&live.words.get())),
            None => text(bare(&thought.text)),
        };
        let words = words
            .flex_shrink(1.0)
            .min_w(px(0.0))
            .text_color(color(Token::Ink3));
        let words = if form == Form::Terminal {
            words
        } else {
            words
                .font_family(FONT_TEXT)
                .text_size(px(if form == Form::Phone { 14.0 } else { 12.5 }))
                .line_height(px(if form == Form::Phone { 20.0 } else { 18.0 }))
        };
        view()
            .min_w(px(0.0))
            .when(form == Form::Desktop, |block| block.max_w(px(PARAGRAPH)))
            .child(words)
    });
    let streaming = live.map(|live| live.streaming);
    let active = thought.streaming && thought.open && live.is_none();
    view()
        .min_w(px(0.0))
        .when(form != Form::Terminal, |block| block.mb(px(6.0)))
        .child(
            view()
                .flex_row()
                .items_center()
                .child(view().flex_1().min_w(px(0.0)).child(lead))
                .children(thought.open.then(|| {
                    when(
                        move || streaming.map_or(active, |s| s.get()),
                        move || caret(app),
                    )
                })),
        )
        .children(reasoning)
        .children(state(app, &thought.more, id, true))
        .into_element()
}

/// Reasoning without the blank lines around it: a streamed block often starts or ends with
/// the break before a paragraph still to come, and each blank line held a line's height
/// between the words and the row under them. The first line keeps its indent.
fn bare(words: &str) -> String {
    let start = words.len() - words.trim_start().len();
    let start = words[..start].rfind('\n').map_or(0, |at| at + 1);
    words[start..].trim_end().to_owned()
}

/// The lead of a thinking block, which folds or shows it; `id` names it for tests.
fn lead(app: AppState, thought: &Thinking, id: &str) -> View {
    let form = app.form;
    let bold = if form == Form::Terminal {
        FontWeight::BOLD
    } else {
        FontWeight::SEMIBOLD
    };
    let lead = if thought.hidden_all {
        view()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .when(form != Form::Terminal, |row| {
                row.py(px(2.0)).rounded(px(4.0))
            })
            .child(small(app, thought.hidden.clone(), Token::Ink3))
    } else {
        view()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .when(form != Form::Terminal, |row| {
                row.py(px(2.0)).rounded(px(4.0))
            })
            .child(small(app, "thinking", Token::Ink3).font_weight(bold))
            .child(disclosure(app, thought.open))
            .when(!thought.open, |row| {
                row.child(small(app, thought.hidden.clone(), Token::Ink3))
            })
            .when(thought.streaming && !thought.open, |row| {
                row.child(caret(app))
            })
    };
    pressable(
        app,
        lead,
        Some(&thought.action),
        if thought.hidden_all {
            "Thinking of this session".into()
        } else {
            "Thinking".into()
        },
        thought.open,
        id,
    )
}
