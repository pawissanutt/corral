//! Activity › Feed's filter bar: the search field (`field-feed`), the category options
//! (`seg-feed-category-<all|task|run|review|note|problem>`) with live counts, who acted
//! (`seg-feed-actor-<all|owner|agent|automation>`) and, while any filter is set, how many loaded
//! rows pass with Clear filters (`btn-feed-reset`). They write `work::State.feed` only; the
//! project scope, Mark seen and Load older stay apart.

use nsh_base::toggle;
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::work::{Category, FEED_RESET, FEED_SEARCH, FeedCounts, FeedFilter, Who};
use crate::state::AppState;
use crate::ui::atoms::control_height;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::filters::{Size, search_field, track};
use crate::ui::kit::text::dim;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color, text_size};

const TARGET: f32 = 44.0;

fn set(app: AppState, change: impl FnOnce(&mut FeedFilter)) {
    app.work.update(|state| change(&mut state.feed));
}

/// One segmented option that keeps `nsh_base::toggle` mounted across selection and count updates
/// so keyboard focus stays on the pressed control.
fn feed_option(
    app: AppState,
    label: &'static str,
    count: impl Fn() -> Option<usize> + Copy + 'static,
    alert_count: bool,
    on: impl Fn() -> bool + Copy + 'static,
    test_id: String,
    pick: impl Fn() + 'static,
) -> AnyElement {
    let form = app.form;
    let (height, words_size, pad, radius) = match form {
        Form::Desktop => (control_height(24.0), 12.0, 9.0, 5.0),
        Form::Phone => (32.0, 13.5, 11.0, 16.0),
        Form::Terminal => (16.0, text_size(form), 1.0, 0.0),
    };
    let words = text(label)
        .number_of_lines(1u32)
        .text_color(move || {
            color(if on() || form == Form::Terminal {
                Token::Ink
            } else {
                Token::Ink3
            })
        })
        .style_when(on, |s| s.font_weight(FontWeight::SEMIBOLD))
        .when(form != Form::Terminal, |t| {
            t.font_family(FONT_TEXT).text_size(px(words_size))
        });

    let badge = dynamic(move || {
        let Some(value) = count() else {
            return view().into_element();
        };
        let label = value.to_string();
        let active = on();
        let urgent = alert_count && value > 0;
        let ink = if urgent && !active {
            color(Token::Fail)
        } else if active {
            color(Token::Ink2)
        } else if form == Form::Terminal {
            color(Token::Ink3)
        } else {
            color(Token::Ink4)
        };
        let figure = text(label).number_of_lines(1u32).text_color(ink);
        match form {
            Form::Terminal => figure.into_element(),
            Form::Desktop | Form::Phone => figure
                .font_family(FONT_MONO)
                .tabular_nums()
                .text_size(px(words_size - 1.0))
                .when(urgent, |t| t.font_weight(FontWeight::SEMIBOLD))
                .into_element(),
        }
    });

    let face = view()
        .test_id(&test_id)
        .flex_row()
        .items_center()
        .gap(px(if form == Form::Terminal { 6.0 } else { 5.0 }))
        .child(words)
        .child(badge);
    let handle = element_ref();
    let target = toggle()
        .element_ref(&handle)
        .pressed(on)
        .on_change(move |_: &bool| pick())
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .cursor_pointer();
    match form {
        Form::Terminal => target
            .h(term::rows(1.0))
            .pr(term::cells(1.0))
            .child(term::focus_cell(term::focus_of(handle)))
            .child(face)
            .into_element(),
        Form::Desktop | Form::Phone => target
            .h(px(height))
            .when(form == Form::Phone, |t| {
                let slop = px((TARGET - height) / 2.0);
                t.hit_slop(EdgeInsets {
                    top: slop,
                    right: px(0.0),
                    bottom: slop,
                    left: px(0.0),
                })
            })
            .px(px(pad))
            .rounded(px(radius))
            .border_1()
            .bg(move || {
                if on() {
                    color(Token::Surface)
                } else if form == Form::Phone {
                    color(Token::BgSunk)
                } else {
                    AdaptiveColor::TRANSPARENT
                }
            })
            .border_color(move || {
                if on() {
                    color(Token::Rule2)
                } else if form == Form::Phone {
                    color(Token::Rule)
                } else {
                    AdaptiveColor::TRANSPARENT
                }
            })
            .hover(|s| s.bg(color(Token::Hover)))
            .focus_visible(|s| {
                s.outline(px(2.0))
                    .outline_color(color(Token::Focus))
                    .outline_offset(px(1.0))
            })
            .child(face)
            .into_element(),
    }
}

fn category_track(app: AppState, counts: Memo<FeedCounts>) -> AnyElement {
    let chosen = computed(move || app.work.with(|state| state.feed.category));
    let all = feed_option(
        app,
        "All",
        move || Some(counts.with(|c| c.all_categories)),
        false,
        move || chosen.get().is_none(),
        "seg-feed-category-all".to_owned(),
        move || set(app, |filter| filter.category = None),
    );
    let rest = Category::ALL.into_iter().enumerate().map(|(idx, value)| {
        feed_option(
            app,
            value.label(),
            move || Some(counts.with(|c| c.by_category[idx])),
            value == Category::Problem,
            move || chosen.get() == Some(value),
            format!("seg-feed-category-{}", value.slug()),
            move || set(app, |filter| filter.category = Some(value)),
        )
    });
    track(
        app,
        Size::Bar,
        "Event category",
        std::iter::once(all).chain(rest).collect(),
    )
}

fn actor_track(app: AppState) -> AnyElement {
    let chosen = computed(move || app.work.with(|state| state.feed.who));
    let all = feed_option(
        app,
        "Anyone",
        || None,
        false,
        move || chosen.get().is_none(),
        "seg-feed-actor-all".to_owned(),
        move || set(app, |filter| filter.who = None),
    );
    let rest = Who::ALL.into_iter().map(|value| {
        feed_option(
            app,
            value.label(),
            || None,
            false,
            move || chosen.get() == Some(value),
            format!("seg-feed-actor-{}", value.slug()),
            move || set(app, |filter| filter.who = Some(value)),
        )
    });
    track(
        app,
        Size::Bar,
        "Who acted",
        std::iter::once(all).chain(rest).collect(),
    )
}

/// The filter bar: search, category tabs with live counts, actor tabs, and active summary strip.
pub(super) fn bar(
    app: AppState,
    counted: Memo<Option<String>>,
    counts: Memo<FeedCounts>,
) -> AnyElement {
    let form = app.form;
    let field = search_field(
        app,
        "field-feed",
        FEED_SEARCH,
        move || app.work.with(|state| state.feed.search.clone()),
        move |typed| set(app, |filter| typed.clone_into(&mut filter.search)),
    );
    let categories = category_track(app, counts);
    let actors = actor_track(app);
    let choices = view()
        .when(form != Form::Phone, |row| {
            row.flex_row().flex_wrap().items_center()
        })
        .when(form == Form::Terminal, |row| row.gap_x(term::cells(2.0)))
        .when(form == Form::Desktop, |row| row.gap(px(8.0)))
        .when(form == Form::Phone, |column| column.gap(px(10.0)))
        .child(categories)
        .child(actors);
    let reset = dynamic(move || {
        let counted = counted.get();
        untracked(move || {
            let Some(words) = counted else {
                return view().into_element();
            };
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(if form == Form::Terminal { 8.0 } else { 10.0 }))
                .when(form == Form::Desktop, |row| row.px(px(2.0)))
                .child(dim(app, words))
                .child(button(
                    app,
                    FEED_RESET,
                    ButtonKind::Ghost,
                    "btn-feed-reset",
                    move || set(app, |filter| *filter = FeedFilter::default()),
                ))
                .into_element()
        })
    });
    let bar = view().flex_none().test_id("feed-filters");
    match form {
        Form::Desktop => bar
            .px(px(20.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .gap(px(10.0))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(field)
                    .child(choices),
            )
            .child(reset)
            .into_element(),
        Form::Phone => bar
            .gap(px(10.0))
            .px(px(14.0))
            .pt(px(8.0))
            .pb(px(10.0))
            .child(field)
            .child(choices)
            .child(reset)
            .into_element(),
        Form::Terminal => bar
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(term::cells(2.0))
            .min_h(term::rows(1.0))
            .px(term::cells(1.0))
            .child(field)
            .child(choices)
            .child(reset)
            .into_element(),
    }
}
