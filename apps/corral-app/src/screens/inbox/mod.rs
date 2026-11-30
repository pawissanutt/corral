//! Activity › Inbox: the head with Refresh, then To review or History (`seg-inbox-<n>`) beside
//! the search field, then the items newest first, each its kind, title, project and task, and
//! its age (History: its outcome and when), an unread one marked; beside them (under them on
//! the phone and on a narrow terminal) the selected item's inspector (`inspector.rs`). The
//! project comes from the one scope. Every word and branch is `model::inbox`'s.
//!
//! Test ids: "page-title", "btn-inbox-refresh", "btn-inbox-retry", "seg-inbox-<0|1>",
//! "field-inbox", "inbox", "inbox-<id>", "inspector", "inspector-title", "btn-inbox-ack",
//! "btn-inbox-answer", "btn-inbox-unread", "btn-inbox-task", a task artifact's `cite-<reference>`,
//! a project library artifact's "inbox-artifact-<reference>"; a
//! placement's in `placement.rs`.

mod inspector;
mod placement;

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::inbox::{
    self, FILTER_LABEL, Inspector, LOADING, Page, REFRESH, Row, STALE, Status, TITLE,
    UNAVAILABLE_HEADING, VIEWS,
};
use crate::model::list::inspector_width;
use crate::model::text::span;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button, seg};
use crate::ui::kit::filters::search_field;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::notice::{empty, loading, notice};
use crate::ui::kit::page::{
    Width, body, columns, context, head, measure_fill, measured_head, pane,
};
use crate::ui::kit::rows::{list_row, list_row_tall};
use crate::ui::kit::text::plain;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_PAGE, Token, color};

/// The least terminal page that keeps the inspector beside the rows.
const BESIDE_CELLS: f32 = 100.0;
/// A stacked terminal inspector's rows.
const STACKED_ROWS: f32 = 14.0;

pub fn screen(app: AppState) -> AnyElement {
    let data = computed(move || {
        let scope = app.inbox_scope();
        app.inbox
            .with(|state| app.feed.with(|feed| inbox::page(state, feed, &scope)))
    });
    let target = computed(move || data.with(|page| page.target.clone()));
    effect(move || {
        let target = target.get();
        if app.daemon() {
            untracked(|| app.load(target));
        }
    });
    let content = view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(toolbar(app))
        .when(app.form == Form::Terminal, |v| v.child(term::hrule()))
        .child(shown(app, data))
        .into_element();
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(page_head(app, target))
        .child(measure_fill(app, MEASURE_PAGE, content))
        .into_element()
}

fn refresh(
    app: AppState,
    target: Memo<corral_protocol::detail::DetailRef>,
    id: &'static str,
) -> AnyElement {
    button(app, REFRESH, ButtonKind::Ghost, id, move || {
        app.refresh(target.get_untracked())
    })
}

fn page_head(app: AppState, target: Memo<corral_protocol::detail::DetailRef>) -> AnyElement {
    let actions = vec![refresh(app, target, "btn-inbox-refresh")];
    if app.form == Form::Phone {
        return head(app, TITLE, None, actions);
    }
    measured_head(app, MEASURE_PAGE, TITLE, None, actions)
}

/// To review or History, and the search field.
fn toolbar(app: AppState) -> AnyElement {
    let form = app.form;
    let views = seg(
        app,
        &VIEWS,
        move || app.inbox.with(|state| state.history),
        move |history| app.inbox_view(history),
        "seg-inbox",
    );
    let field = search_field(
        app,
        "field-inbox",
        FILTER_LABEL,
        move || app.inbox.with(|state| state.query.clone()),
        move |typed| app.inbox_search(typed),
    );
    let bar = view()
        .flex_none()
        .gap(px(8.0))
        .child(view().flex_none().child(views))
        .child(view().flex_1().min_w(px(0.0)).child(field));
    match form {
        Form::Phone => bar.flex_col().px(px(16.0)).py(px(8.0)).into_element(),
        Form::Terminal => bar
            .flex_row()
            .items_center()
            .px(term::cells(1.0))
            .into_element(),
        Form::Desktop => bar
            .flex_row()
            .items_center()
            .px(px(16.0))
            .py(px(8.0))
            .border_b(px(1.0))
            .border_color(color(Token::Rule))
            .into_element(),
    }
}

pub(super) fn quiet(app: AppState, words: impl Into<SharedString>) -> Text {
    let t = text(words.into()).text_color(color(Token::Ink3));
    if app.form == Form::Terminal {
        t
    } else {
        t.font_family(FONT_TEXT).text_size(px(12.0))
    }
}

/// Where the read stands, when it is not simply shown.
fn state_block(app: AppState, data: Memo<Page>) -> AnyElement {
    let status = computed(move || data.with(|page| page.status.clone()));
    let target = computed(move || data.with(|page| page.target.clone()));
    dynamic(move || {
        let status = status.get();
        Some(untracked(|| match status {
            Status::Ready => view().into_element(),
            Status::Loading => loading(app, LOADING, &[(0.6, 1.0), (0.45, 1.0), (0.7, 1.0)]),
            Status::Empty(heading, words) => empty(app, heading, words, None),
            Status::Unavailable(why) => empty(
                app,
                UNAVAILABLE_HEADING,
                why,
                Some(refresh(app, target, "btn-inbox-retry")),
            ),
            Status::Stale(why) => notice(
                app,
                crate::model::Hue::Held,
                &vec![span(format!("{STALE} {why}"))],
                None,
            ),
        }))
    })
    .into_element()
}

fn item_row(app: AppState, row: Row) -> AnyElement {
    let form = app.form;
    let id = row.id.clone();
    let selected = move || {
        app.inbox
            .with(|state| state.selected.as_deref() == Some(id.as_str()))
    };
    let pick = row.id.clone();
    let press = move || app.inbox_select(&pick);
    let dot = text(if row.unread { "●" } else { " " })
        .flex_shrink_0()
        .label(if row.unread { inbox::UNREAD } else { "" })
        .text_color(hue_ink(crate::model::Hue::You));
    let kind = text(row.kind)
        .flex_shrink_0()
        .number_of_lines(1u32)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hue_ink(row.hue));
    let title = plain(app, row.title.clone())
        .number_of_lines(1u32)
        .when(row.unread, |t| t.font_weight(FontWeight::BOLD));
    let title = view().flex_1().min_w(px(0.0)).child(title).into_element();
    let place = quiet(app, row.place.clone())
        .flex_shrink_0()
        .number_of_lines(1u32);
    let when = quiet(app, row.outcome.clone().unwrap_or_else(|| row.age.clone()))
        .flex_shrink_0()
        .number_of_lines(1u32);
    if form == Form::Phone {
        let first = view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(dot)
            .child(kind)
            .child(title)
            .into_element();
        let second = view()
            .flex_row()
            .flex_wrap()
            .gap(px(8.0))
            .child(place)
            .child(when)
            .into_element();
        let lines = view()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(4.0))
            .child(first)
            .child(second)
            .into_element();
        return list_row_tall(app, row.label, row.test_id, selected, press, vec![lines]);
    }
    let content = vec![
        dot.into_element(),
        kind.into_element(),
        title,
        place.into_element(),
        when.into_element(),
    ];
    list_row(app, row.label, row.test_id, selected, press, content)
}

fn rows(app: AppState, data: Memo<Page>) -> AnyElement {
    let rows = computed(move || data.with(|page| page.rows.clone()));
    let list = dynamic(move || {
        let rows = rows.get();
        untracked(|| {
            view()
                .test_id("inbox-rows")
                .children(rows.into_iter().map(|row| item_row(app, row)))
                .into_element()
        })
    })
    .into_element();
    view()
        .flex_col()
        .min_w(px(0.0))
        .child(state_block(app, data))
        .child(list)
        .into_element()
}

fn inspector_body(
    app: AppState,
    picked: Memo<Option<Inspector>>,
    history: Memo<bool>,
) -> AnyElement {
    dynamic(move || {
        let shown = picked.get();
        let history = history.get();
        untracked(|| match shown {
            None => quiet(app, inbox::HINT).into_element(),
            Some(shown) => inspector::inspected(app, shown, history),
        })
    })
    .into_element()
}

fn shown(app: AppState, data: Memo<Page>) -> AnyElement {
    let main = rows(app, data);
    let picked = computed(move || data.with(|page| page.inspector.clone()));
    let history = computed(move || data.with(|page| page.history));
    match app.form {
        Form::Phone => pane(
            app,
            "inbox",
            view()
                .child(main)
                .child(context(
                    app,
                    "inspector",
                    inspector_body(app, picked, history),
                ))
                .into_element(),
        ),
        Form::Desktop => columns(
            app,
            vec![
                (Width::Fill, pane(app, "inbox", main)),
                (
                    Width::Fixed(inspector_width(1200.0, false)),
                    context(app, "inspector", inspector_body(app, picked, history)),
                ),
            ],
            0,
        ),
        Form::Terminal => terminal(app, main, picked, history),
    }
}

/// A wide terminal keeps the inspector beside the rows; a narrow one puts it under them.
fn terminal(
    app: AppState,
    main: AnyElement,
    picked: Memo<Option<Inspector>>,
    history: Memo<bool>,
) -> AnyElement {
    let room = untracked(|| term::page_columns(app));
    if room >= BESIDE_CELLS {
        let side = inspector_width(room, true);
        return columns(
            app,
            vec![
                (Width::Fill, body(app, "inbox", main)),
                (
                    Width::Fixed(side * 12.0),
                    context(app, "inspector", inspector_body(app, picked, history)),
                ),
            ],
            0,
        );
    }
    let below = view()
        .flex_none()
        .flex_col()
        .child(term::hrule())
        .child(
            scroll()
                .test_id("inspector")
                .h(term::rows(STACKED_ROWS))
                .child(
                    view()
                        .px(term::cells(1.0))
                        .child(inspector_body(app, picked, history)),
                ),
        )
        .into_element();
    view()
        .flex_1()
        .flex_col()
        .min_h(px(0.0))
        .child(body(app, "inbox", main))
        .child(below)
        .into_element()
}
