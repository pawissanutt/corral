//! One event row in Activity › Feed across Desktop, Phone, and Terminal.
//!
//! Desktop renders a connected vertical timeline node (tinted semantic circle with icon), a soft
//! action pill, monospace task id badge, task title, optional detail/comment excerpt, actor pill,
//! tabular timestamp, unseen indicator, and trailing chevron. Phone renders a touch-friendly card
//! row. Terminal keeps aligned fixed Cell columns with zero images or SVGs.

use corral_types::EventKind;
use nsh_core::prelude::*;

use crate::model::work::{Alert, FeedEvent, Who};
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::chip::chip;
use crate::ui::kit::marks::{hue_fill, hue_ink};
use crate::ui::term::cells;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, RADIUS_SM, RADIUS_XS, Token, color};

const RING: f32 = 2.0;

/// Semantic hue and icon for an event row.
fn style(event: &FeedEvent) -> (Hue, Icon) {
    if let Some(alert) = event.alert {
        return match alert {
            Alert::Failed => (Hue::Fail, Icon::Failed),
            Alert::Blocked => (Hue::Held, Icon::Held),
            Alert::Forced => (Hue::Fail, Icon::NeedsYou),
        };
    }
    match event.kind {
        EventKind::Gate | EventKind::Landed => (Hue::Ok, Icon::Landed),
        EventKind::Verdict => {
            if event.label.eq_ignore_ascii_case("changes requested") {
                (Hue::Held, Icon::Review)
            } else {
                (Hue::Ok, Icon::Landed)
            }
        }
        EventKind::Done => (Hue::Worker, Icon::Landed),
        EventKind::Dispatched | EventKind::Resumed | EventKind::Replied => {
            (Hue::Worker, Icon::Moving)
        }
        EventKind::Stopped => (Hue::Neutral, Icon::Parked),
        EventKind::ReviewStarted | EventKind::SentBack | EventKind::Ready | EventKind::Landing => {
            (Hue::Corral, Icon::Review)
        }
        EventKind::Commented => (Hue::Neutral, Icon::Ask),
        EventKind::Artifact => (Hue::Neutral, Icon::Documents),
        EventKind::Created
        | EventKind::Edited
        | EventKind::Moved
        | EventKind::Dropped
        | EventKind::Reopened => (Hue::Neutral, Icon::Plans),
        EventKind::Blocked => (Hue::Held, Icon::Held),
        EventKind::Error => (Hue::Fail, Icon::Failed),
        EventKind::Forced => (Hue::Fail, Icon::NeedsYou),
    }
}

/// The Cell mark a terminal row leads with: `!` for alerts/problems, else a category glyph.
fn cell_glyph(event: &FeedEvent) -> &'static str {
    if event.alert.is_some() {
        return "!";
    }
    match event.kind {
        EventKind::Created
        | EventKind::Edited
        | EventKind::Moved
        | EventKind::Dropped
        | EventKind::Reopened => "○",
        EventKind::Dispatched
        | EventKind::Resumed
        | EventKind::Replied
        | EventKind::Done
        | EventKind::Stopped => "▸",
        EventKind::Gate
        | EventKind::ReviewStarted
        | EventKind::Verdict
        | EventKind::SentBack
        | EventKind::Ready
        | EventKind::Landing
        | EventKind::Landed => "◇",
        EventKind::Commented | EventKind::Artifact => "≡",
        EventKind::Blocked | EventKind::Error | EventKind::Forced => "!",
    }
}

fn node_colors(hue: Hue) -> (AdaptiveColor, AdaptiveColor, AdaptiveColor) {
    if hue == Hue::Neutral {
        (color(Token::BgSunk), color(Token::Rule), color(Token::Ink3))
    } else {
        (hue_fill(hue), hue_ink(hue).opacity(0.28), hue_ink(hue))
    }
}

fn timeline_rail(event: &FeedEvent, hue: Hue, is_first: bool, is_last: bool) -> AnyElement {
    let (_, kind_icon) = style(event);
    let (fill, border, ink) = node_colors(hue);
    let top_rule = if is_first {
        AdaptiveColor::TRANSPARENT
    } else {
        color(Token::Rule)
    };
    let bottom_rule = if is_last {
        AdaptiveColor::TRANSPARENT
    } else {
        color(Token::Rule)
    };
    view()
        .w(px(28.0))
        .flex_shrink_0()
        .self_stretch()
        .items_center()
        .child(view().w(px(1.0)).h(px(12.0)).bg(top_rule))
        .child(
            view()
                .size(px(24.0))
                .flex_shrink_0()
                .rounded_full()
                .items_center()
                .justify_center()
                .bg(fill)
                .border_1()
                .border_color(border)
                .child(icon(kind_icon, 12.5, ink)),
        )
        .child(view().w(px(1.0)).flex_1().min_h(px(10.0)).bg(bottom_rule))
        .into_element()
}

fn phone_mark(event: &FeedEvent, hue: Hue) -> AnyElement {
    let (_, kind_icon) = style(event);
    let (fill, border, ink) = node_colors(hue);
    view()
        .size(px(28.0))
        .flex_shrink_0()
        .rounded_full()
        .items_center()
        .justify_center()
        .bg(fill)
        .border_1()
        .border_color(border)
        .child(icon(kind_icon, 14.0, ink))
        .into_element()
}

fn action_pill(event: &FeedEvent, hue: Hue, size: f32) -> AnyElement {
    let (fill, border, ink) = if hue == Hue::Neutral {
        (color(Token::BgSunk), color(Token::Rule), color(Token::Ink))
    } else {
        (hue_fill(hue), hue_ink(hue).opacity(0.28), hue_ink(hue))
    };
    view()
        .flex_shrink_0()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(RADIUS_XS))
        .bg(fill)
        .border_1()
        .border_color(border)
        .child(
            text(event.label.clone())
                .number_of_lines(1u32)
                .font_family(FONT_TEXT)
                .text_size(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink),
        )
        .into_element()
}

fn alert_badge(app: AppState, event: &FeedEvent) -> Option<AnyElement> {
    event
        .alert
        .filter(|alert| {
            !event
                .label
                .to_lowercase()
                .contains(&alert.label().to_lowercase())
        })
        .map(|alert| chip(app, alert.label(), Hue::Fail))
}

fn task_tag(id: &str, size: f32) -> Option<AnyElement> {
    (!id.is_empty()).then(|| {
        view()
            .flex_shrink_0()
            .px(px(5.0))
            .py(px(1.5))
            .rounded(px(RADIUS_XS))
            .bg(color(Token::BgSunk))
            .border_1()
            .border_color(color(Token::Rule))
            .child(
                text(id.to_owned())
                    .number_of_lines(1u32)
                    .font_family(FONT_MONO)
                    .tabular_nums()
                    .text_size(px(size))
                    .text_color(color(Token::Ink2)),
            )
            .into_element()
    })
}

fn actor_pill(event: &FeedEvent) -> AnyElement {
    let dot_ink = match event.actor {
        Who::Owner => color(Token::You),
        Who::Agent => color(Token::Worker),
        Who::Automation => color(Token::Corral),
    };
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(2.0))
        .rounded_full()
        .bg(color(Token::BgSunk))
        .border_1()
        .border_color(color(Token::Rule))
        .child(
            view()
                .size(px(5.5))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_ink),
        )
        .child(
            text(event.who)
                .number_of_lines(1u32)
                .font_family(FONT_TEXT)
                .text_size(px(11.0))
                .text_color(color(Token::Ink3)),
        )
        .into_element()
}

fn detail_block(form: Form, event: &FeedEvent, hue: Hue) -> Option<AnyElement> {
    if event.text.is_empty() {
        return None;
    }
    if event.kind == EventKind::Commented {
        return Some(
            view()
                .mt(px(2.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_SM))
                .bg(color(Token::BgSunk))
                .border_1()
                .border_color(color(Token::Rule))
                .child(
                    text(event.text.clone())
                        .number_of_lines(2u32)
                        .font_family(FONT_TEXT)
                        .text_size(px(if form == Form::Phone { 12.5 } else { 12.0 }))
                        .line_height(px(17.0))
                        .text_color(color(Token::Ink2)),
                )
                .into_element(),
        );
    }
    if event.alert.is_some() {
        return Some(
            text(event.text.clone())
                .number_of_lines(2u32)
                .font_family(FONT_TEXT)
                .text_size(px(if form == Form::Phone { 12.5 } else { 12.0 }))
                .line_height(px(17.0))
                .text_color(hue_ink(hue))
                .into_element(),
        );
    }
    let body = text(event.text.clone())
        .font_family(FONT_TEXT)
        .text_size(px(if form == Form::Phone { 12.5 } else { 12.0 }))
        .text_color(color(Token::Ink3));
    Some(if form == Form::Desktop {
        body.number_of_lines(1u32).truncate().into_element()
    } else {
        body.line_height(px(17.0)).into_element()
    })
}

fn quiet(form: Form, words: impl Into<SharedString>) -> Text {
    let words = text(words.into())
        .number_of_lines(1u32)
        .truncate()
        .text_color(color(if form == Form::Terminal {
            Token::Ink3
        } else {
            Token::Ink4
        }));
    if form == Form::Terminal {
        words
    } else {
        words
            .font_family(FONT_MONO)
            .tabular_nums()
            .text_size(px(if form == Form::Phone { 12.0 } else { 11.5 }))
    }
}

fn cell_column(width: f32, child: impl IntoElement) -> AnyElement {
    view()
        .w(cells(width))
        .flex_shrink_0()
        .flex_row()
        .min_w(px(0.0))
        .child(child)
        .into_element()
}

/// One event row, styled appropriately for Desktop, Phone, or Terminal.
pub(super) fn row(app: AppState, event: &FeedEvent, is_first: bool, is_last: bool) -> AnyElement {
    let form = app.form;
    let (row_hue, _) = style(event);
    let base = view()
        .flex_row()
        .flex_shrink_0()
        .test_id(&event.test_id)
        .label(event.spoken());
    let base = match event.open.clone() {
        Some(live) => base
            .cursor_pointer()
            .role(AccessibilityRole::Button)
            .on_press(move || app.open_live(live.clone()))
            .focus_visible(|s| {
                s.outline(px(RING))
                    .outline_color(color(Token::Focus))
                    .outline_offset(px(-RING))
            }),
        None => base,
    };

    match form {
        Form::Desktop => {
            let title = event.title.clone().map(|title| {
                text(title)
                    .flex_1()
                    .min_w(px(0.0))
                    .number_of_lines(1u32)
                    .truncate()
                    .font_family(FONT_TEXT)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color(Token::Ink))
            });
            let unseen_dot =
                view()
                    .size(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if event.unseen {
                        color(Token::Corral)
                    } else {
                        AdaptiveColor::TRANSPARENT
                    });
            let chevron = if event.open.is_some() {
                icon(Icon::Chevron, 12.0, color(Token::Ink4))
            } else {
                view().w(px(12.0)).flex_shrink_0().into_element()
            };
            let base = base
                .items_stretch()
                .min_h(px(46.0))
                .px(px(14.0))
                .gap(px(12.0))
                .when(!is_first, |row| {
                    row.border_t_1().border_color(color(Token::Rule))
                });
            let base = if event.alert.is_some() {
                base.bg(hue_fill(row_hue).opacity(0.26))
                    .hover(|s| s.bg(hue_fill(row_hue).opacity(0.42)))
            } else {
                base.hover(|s| s.bg(color(Token::Hover)))
            };
            base.child(timeline_rail(event, row_hue, is_first, is_last))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .py(px(11.0))
                        .gap(px(5.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .min_w(px(0.0))
                                .child(action_pill(event, row_hue, 11.5))
                                .children(alert_badge(app, event))
                                .children(task_tag(&event.id, 11.0))
                                .children(title),
                        )
                        .children(detail_block(form, event, row_hue)),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_shrink_0()
                        .self_start()
                        .items_center()
                        .pt(px(12.0))
                        .gap(px(10.0))
                        .child(actor_pill(event))
                        .child(
                            view()
                                .min_w(px(38.0))
                                .items_end()
                                .child(quiet(form, event.at.clone())),
                        )
                        .child(unseen_dot)
                        .child(chevron),
                )
                .into_element()
        }
        Form::Phone => {
            let title = event.title.clone().map(|title| {
                text(title)
                    .font_family(FONT_TEXT)
                    .text_size(px(14.0))
                    .line_height(px(19.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color(Token::Ink))
            });
            let meta = if event.id.is_empty() {
                format!("{} · {}", event.at, event.who)
            } else {
                format!("{} · {} · {}", event.at, event.id, event.who)
            };
            let base = base
                .items_start()
                .min_h(px(44.0))
                .px(px(12.0))
                .py(px(10.0))
                .gap(px(10.0))
                .when(!is_first, |row| {
                    row.border_t_1().border_color(color(Token::Rule))
                })
                .active(|s| s.bg(color(Token::Hover)));
            let base = if event.alert.is_some() {
                base.bg(hue_fill(row_hue).opacity(0.24))
            } else {
                base
            };
            base.child(phone_mark(event, row_hue))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(4.0))
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.0))
                                .child(action_pill(event, row_hue, 12.0))
                                .children(alert_badge(app, event))
                                .children(task_tag(&event.id, 11.5)),
                        )
                        .children(title)
                        .children(detail_block(form, event, row_hue))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(quiet(form, meta))
                                .when(event.unseen, |row| {
                                    row.child(
                                        view()
                                            .size(px(6.0))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(color(Token::Corral)),
                                    )
                                }),
                        ),
                )
                .into_element()
        }
        Form::Terminal => {
            let alert = event.alert.is_some();
            let label = if alert {
                event.label.to_uppercase()
            } else {
                event.label.clone()
            };
            let ink = if alert {
                hue_ink(Hue::Fail)
            } else {
                color(Token::Ink)
            };
            let title = event.title.as_deref().unwrap_or_default();
            // An alert's reason leads, so a long title cannot cut it off.
            let parts = if alert {
                [event.text.as_str(), title]
            } else {
                [title, event.text.as_str()]
            };
            let rest = parts
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            base.items_center()
                .gap(px(8.0))
                .px(cells(1.0))
                .child(cell_column(5.0, quiet(form, event.at.clone())))
                .child(cell_column(
                    1.0,
                    text(cell_glyph(event))
                        .text_color(ink)
                        .when(alert, |t| t.font_weight(FontWeight::BOLD)),
                ))
                .child(cell_column(
                    17.0,
                    text(label)
                        .number_of_lines(1u32)
                        .truncate()
                        .text_color(ink)
                        .font_weight(if alert {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                ))
                .child(cell_column(7.0, quiet(form, event.id.clone())))
                .child(
                    text(rest)
                        .flex_1()
                        .min_w(px(0.0))
                        .number_of_lines(1u32)
                        .truncate()
                        .text_color(color(Token::Ink)),
                )
                .child(cell_column(
                    9.0,
                    view()
                        .flex_1()
                        .flex_row()
                        .justify_end()
                        .child(quiet(form, event.who)),
                ))
                .into_element()
        }
    }
}
