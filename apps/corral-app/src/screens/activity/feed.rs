//! Activity › Feed: every event in the one project scope, newest first, under a heading per
//! local day, narrowed by the Feed's own filters (`feed_filter.rs`). Day cards group events cleanly
//! on Desktop and Phone while Terminal keeps aligned Cell columns with zero images. Test ids
//! `feed`, `feed-filters`, `feed-no-match`, `event-<seq>`, `btn-mark-seen`, `btn-older`,
//! `btn-feed-reset`.

use nsh_core::prelude::*;

use super::{feed_filter, feed_row};
use crate::model::work::{
    self, Button, FEED_RESET, FEED_SUB, FEED_TITLE, FeedDay, FeedFilter, FeedPage,
};
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::page::{group_head, measure, measured_head, pane};
use crate::ui::kit::text::dim;
use crate::ui::kit::work::pressable;
use crate::ui::term::cells;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, RADIUS_MD, RADIUS_PHONE, Token, color};

/// Focused width on desktop so event content and trailing metadata stay closely paired.
const FEED_WIDTH: f32 = 1080.0;

/// The Feed on every form: the head with unseen summary + Mark seen, the filter bar, then the
/// days inside one scrolling pane.
pub(super) fn screen(app: AppState) -> AnyElement {
    let page = computed(move || {
        let scope = app.project_scope();
        let filter = app.work.with(|state| state.feed.clone());
        app.feed.with(|feed| work::feed_page(feed, &scope, &filter))
    });
    let stale = computed(move || page.with(|page| page.status.dimmed));
    let counted = computed(move || page.with(|page| page.counted.clone()));
    let counts = computed(move || page.with(|page| page.counts.clone()));
    let rows = view()
        .style_when(move || stale.get(), |s| s.saturate(0.35).opacity(0.78))
        .child(dynamic(move || page.with(|page| days(app, page))))
        .into_element();
    let filters = feed_filter::bar(app, counted, counts);
    match app.form {
        Form::Phone => pane(
            app,
            "feed",
            view().child(filters).child(rows).into_element(),
        ),
        Form::Terminal => view()
            .flex_1()
            .min_h(px(0.0))
            .child(head(app, page))
            .child(filters)
            .child(pane(app, "feed", rows))
            .into_element(),
        Form::Desktop => view()
            .flex_1()
            .min_h(px(0.0))
            .child(head(app, page))
            .child(
                view()
                    .flex_none()
                    .border_b(px(1.0))
                    .border_color(color(Token::Rule))
                    .child(measure(app, FEED_WIDTH, filters)),
            )
            .child(pane(app, "feed", measure(app, FEED_WIDTH, rows)))
            .into_element(),
    }
}

/// The page's head: title, unseen count chip when applicable, and Mark seen.
fn head(app: AppState, page: Memo<FeedPage>) -> AnyElement {
    let state: Memo<(Option<Button>, usize)> =
        computed(move || page.with(|page| (page.mark_seen.clone(), page.counts.unseen)));
    dynamic(move || {
        let (mark, unseen) = state.get();
        let mut actions = Vec::new();
        if app.form != Form::Terminal && unseen > 0 {
            actions.push(chip(app, format!("{unseen} new"), Hue::Corral));
        }
        if let Some(button) = mark {
            actions.push(pressable(app, &button, false));
        }
        untracked(|| {
            measured_head(
                app,
                FEED_WIDTH,
                FEED_TITLE,
                Some(FEED_SUB.to_owned()),
                actions,
            )
        })
    })
    .into_element()
}

fn empty_card(
    app: AppState,
    badge_icon: Icon,
    words: String,
    action: Option<AnyElement>,
    test_id: Option<&'static str>,
) -> AnyElement {
    let form = app.form;
    if form == Form::Terminal {
        return view()
            .when_some(test_id, |v, id| v.test_id(id))
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .px(cells(1.0))
            .child(dim(app, words))
            .children(action)
            .into_element();
    }
    view()
        .when_some(test_id, |v, id| v.test_id(id))
        .when(form == Form::Phone, |v| v.mx(px(14.0)))
        .mt(px(14.0))
        .px(px(24.0))
        .py(px(32.0))
        .rounded(px(if form == Form::Phone {
            RADIUS_PHONE
        } else {
            RADIUS_MD
        }))
        .bg(color(Token::Surface))
        .border_1()
        .border_color(color(Token::Rule))
        .items_center()
        .gap(px(10.0))
        .child(
            view()
                .size(px(36.0))
                .rounded_full()
                .bg(color(Token::BgSunk))
                .border_1()
                .border_color(color(Token::Rule))
                .items_center()
                .justify_center()
                .child(icon(badge_icon, 16.0, color(Token::Ink3))),
        )
        .child(dim(app, words))
        .children(action)
        .into_element()
}

/// The days, or the notice/no-match state, then Load older while corrald has more.
fn days(app: AppState, page: &FeedPage) -> AnyElement {
    let form = app.form;
    let notice = page
        .notice
        .clone()
        .map(|words| empty_card(app, Icon::Events, words, None, None));
    let no_match = page.no_match.clone().map(|words| {
        let reset = button(
            app,
            FEED_RESET,
            ButtonKind::Ghost,
            "btn-feed-reset-empty",
            move || app.work.update(|state| state.feed = FeedFilter::default()),
        );
        empty_card(app, Icon::Search, words, Some(reset), Some("feed-no-match"))
    });
    let body = view()
        .when(form == Form::Desktop, |v| v.px(px(20.0)).pb(px(28.0)))
        .when(form == Form::Phone, |v| v.pb(px(18.0)))
        .children(notice)
        .children(no_match)
        .children(
            page.days
                .iter()
                .map(|day| day_block(app, day))
                .collect::<Vec<_>>(),
        )
        .children(page.older.as_ref().map(|older| {
            view()
                .flex_row()
                .when(form == Form::Terminal, |v| v.px(cells(1.0)))
                .when(form != Form::Terminal, |v| v.justify_center().py(px(16.0)))
                .child(pressable(app, older, false))
                .into_element()
        }));
    body.into_element()
}

fn day_block(app: AppState, day: &FeedDay) -> AnyElement {
    let total = day.events.len();
    let rows: Vec<AnyElement> = day
        .events
        .iter()
        .enumerate()
        .map(|(idx, event)| feed_row::row(app, event, idx == 0, idx + 1 == total))
        .collect();
    match app.form {
        Form::Desktop => {
            let alert_chip = (day.alerts > 0).then(|| {
                let noun = if day.alerts == 1 { "alert" } else { "alerts" };
                chip(app, format!("{} {noun}", day.alerts), Hue::Fail)
            });
            view()
                .role(AccessibilityRole::List)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(4.0))
                        .pt(px(18.0))
                        .pb(px(8.0))
                        .child(
                            text(day.label.clone())
                                .role(AccessibilityRole::Header)
                                .number_of_lines(1u32)
                                .font_family(FONT_TEXT)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(Token::Ink)),
                        )
                        .child(
                            view()
                                .px(px(7.0))
                                .py(px(1.5))
                                .rounded_full()
                                .bg(color(Token::BgSunk))
                                .border_1()
                                .border_color(color(Token::Rule))
                                .child(
                                    text(total.to_string())
                                        .number_of_lines(1u32)
                                        .font_family(FONT_MONO)
                                        .tabular_nums()
                                        .text_size(px(11.0))
                                        .text_color(color(Token::Ink3)),
                                ),
                        )
                        .children(alert_chip),
                )
                .child(
                    view()
                        .rounded(px(RADIUS_MD))
                        .bg(color(Token::Surface))
                        .border_1()
                        .border_color(color(Token::Rule))
                        .overflow_hidden()
                        .children(rows),
                )
                .into_element()
        }
        Form::Phone => view()
            .role(AccessibilityRole::List)
            .child(group_head(
                app,
                day.label.clone(),
                Some(total.to_string()),
                Hue::Neutral,
                None,
                None,
            ))
            .child(
                view()
                    .mx(px(14.0))
                    .rounded(px(RADIUS_PHONE))
                    .bg(color(Token::Surface))
                    .border_1()
                    .border_color(color(Token::Rule))
                    .overflow_hidden()
                    .children(rows),
            )
            .into_element(),
        Form::Terminal => view()
            .role(AccessibilityRole::List)
            .child(group_head(
                app,
                day.label.clone(),
                Some(total.to_string()),
                Hue::Neutral,
                None,
                None,
            ))
            .children(rows)
            .into_element(),
    }
}
