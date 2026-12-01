//! The artifact finder on every form: the filter, which keeps the keyboard focus (↑ ↓ and the
//! page keys walk the results from it, Enter opens the selected one full size), the results
//! newest first with each one's kind, title, task, project and date, and the selected
//! artifact's preview beside them, under them where the page is narrow (always on a phone).
//! A press on a result selects it; a press on the selected one opens it full size. Walking to
//! the last result asks corrald for the next page; Load older artifacts does the same for the
//! pointer. Every word, number and branch is `model::artifacts`'.
//!
//! test ids: "field-artifacts", "artifacts" (the results' scroll), "artifact-<reference>" (a
//! result), "artifacts-count", "btn-load-more", "btn-retry-artifacts", and those of `shown`.

mod browser;
pub(crate) mod diagram;
mod diagram_compare;
mod save;
mod shown;
mod supporting;

use nsh_core::element::color as for_appearance;
use nsh_core::keymap::When;
use nsh_core::prelude::*;

use corral_protocol::detail::DetailRef;

use crate::client::requests::{self, ClientRequest};
use crate::model::artifacts::{
    self, Action, FIELD_LABEL, LOAD_MORE, LOADING, LOADING_MORE, More, PLACEHOLDER, Page, RETRY,
    Row, SHOW, Status, TITLE, Walk, library,
};
use crate::model::{Effect, Form, Hue};
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button, seg};
use crate::ui::kit::notice::notice;
use crate::ui::kit::page::{Width, columns, context, measure, measure_fill, measured_head, pane};
use crate::ui::kit::rows::{list_row_tall, revealing, titled, walked_row, walked_row_tall};
use crate::ui::kit::text::{dim, mono, plain};
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_FORM, MEASURE_PAGE, Token, color, text_size};

/// The results column's width on desktop: a share of the page between 440 pt (`.split`'s first
/// column) and 640, so a wide window widens the results rather than only the preview; in a
/// terminal, where a Cell stands for 12 points, room for a result's columns and its title.
const LIST: Width = Width::Between {
    share: 0.30,
    min: 440.0,
    max: 640.0,
};
const TERMINAL_LIST: f32 = 680.0;
/// The filter field's least width on desktop and phone.
const FIELD_MIN: f32 = 220.0;
/// Terminal Cells of a result's kind, task, run, project and date columns.
const KIND_CELLS: f32 = 10.0;
const TASK_CELLS: f32 = 5.0;
const RUN_CELLS: f32 = 3.0;
const PROJECT_CELLS: f32 = 7.0;
const DATE_CELLS: f32 = 6.0;

/// Activity › Artifacts.
pub fn screen(app: AppState) -> AnyElement {
    let page = computed(move || {
        let state = app.artifacts.get();
        app.feed
            .with(|feed| artifacts::page(&state, feed, app.form))
    });
    keep_loaded(app, page);
    // The finder is laid out again when it switches between Deliverables and All artifacts.
    let mode = computed(move || page.with(|page| (page.full.is_some(), page.all)));
    let downloads = save::downloads();
    let opens = browser::opens();
    dynamic(move || {
        if mode.get().0 {
            untracked(|| shown::full(app, page, downloads, opens))
        } else {
            untracked(|| finder(app, page, downloads, opens))
        }
    })
    .into_element()
}

/// Keeps the filter's list, the shown artifact's content and, as the list is walked, its next
/// page requested.
fn keep_loaded(app: AppState, page: Memo<Page>) {
    let list = computed(move || {
        app.daemon().then(|| {
            app.artifacts
                .with(|state| app.feed.with(|feed| state.request(feed)))
        })
    });
    effect(move || {
        if let Some(list) = list.get() {
            untracked(|| app.load(list));
        }
    });
    // A cited artifact shown full size may be outside the filter's rows: its task's detail,
    // which lists it, stays loaded while it shows.
    // The selected deliverable's task likewise, for its supporting evidence.
    let owner = computed(move || {
        let cited = app.artifacts.with(|state| {
            state
                .full
                .as_deref()
                .and_then(corral_types::Reference::parse)
                .map(|cited| crate::model::work::task_ref(cited.task()))
        });
        let supported = page.with(|page| {
            page.preview
                .as_ref()
                .and_then(|preview| preview.supporting.as_ref())
                .map(|supporting| crate::model::work::task_ref(supporting.task.as_str()))
        });
        let mut owners: Vec<DetailRef> = cited.into_iter().chain(supported).collect();
        owners.dedup();
        owners
    });
    crate::screens::task::keep::keep_details(app, owner, None);
    // A shown artifact that may be a workflow recipe is checked whole by corrald, and the
    // selected element's evidence is read at that recipe's digest.
    let diagram_reads = computed(move || {
        page.with(|page| {
            page.full
                .as_ref()
                .or(page.preview.as_ref())
                .map(|shown| {
                    shown
                        .diagram_read
                        .iter()
                        .cloned()
                        .chain(
                            shown
                                .diagram
                                .as_ref()
                                .and_then(artifacts::diagram::selected_target),
                        )
                        .collect()
                })
                .unwrap_or_default()
        })
    });
    crate::screens::task::keep::keep_details(
        app,
        diagram_reads,
        Some(corral_protocol::app::ARTIFACT_DIAGRAM_V1),
    );
    // A chosen comparison's summary and the selected element's comparison.
    let compare_reads = computed(move || {
        page.with(|page| {
            page.full
                .as_ref()
                .or(page.preview.as_ref())
                .and_then(|shown| shown.diagram.as_ref())
                .and_then(|graph| graph.compare.as_ref())
                .map(|compare| compare.reads.clone())
                .unwrap_or_default()
        })
    });
    crate::screens::task::keep::keep_details(
        app,
        compare_reads,
        Some(corral_protocol::app::ARTIFACT_DIAGRAM_COMPARE_V1),
    );
    // What shows, and whether full size: a preview reads only the head, full size all of it
    // within the device's bound.
    let shown = computed(move || {
        page.with(|page| match (&page.full, &page.preview) {
            (Some(full), _) => Some((full.read.clone(), true)),
            (None, Some(preview)) => Some((preview.read.clone(), false)),
            (None, None) => None,
        })
    });
    // The previewed artifact is read only to its head; one no longer previewed gives its head
    // up, so a view that needs all of it (full size, a review's gate log) reads it whole.
    let headed: std::rc::Rc<std::cell::RefCell<Option<DetailRef>>> = Default::default();
    let head = move |target: DetailRef, on: bool| {
        _ = requests::send(ClientRequest::ArtifactHead { target, on });
    };
    {
        let headed = headed.clone();
        effect(move || {
            let shown = shown.get();
            let target = shown
                .as_ref()
                .map(|(reference, _)| artifacts::content_target(reference));
            let whole = shown.is_some_and(|(_, full)| full);
            let wanted = target.clone().filter(|_| !whole);
            let previous = headed.replace(wanted.clone());
            untracked(|| {
                if let Some(previous) =
                    previous.filter(|previous| Some(previous) != wanted.as_ref())
                {
                    head(previous, false);
                }
                let Some(target) = target else { return };
                match wanted {
                    Some(target) => {
                        head(target.clone(), true);
                        app.load(target);
                    }
                    // A head read cut at the preview is dropped as its head mode ends, after
                    // which the whole is asked for again; one held whole stays.
                    None if app
                        .feed
                        .with_untracked(|feed| artifacts::cut_head(feed, &target)) =>
                    {
                        requests::detail(corral_protocol::detail::DetailGet {
                            target,
                            etag: None,
                            page: None,
                        });
                    }
                    None => app.load(target),
                }
            });
        });
    }
    cleanup(move || {
        if let Some(target) = headed.take() {
            head(target, false);
        }
    });
    // A library artifact opened full size (a document's source) outside the filter's rows:
    // its library is read page by page until the exact reference is among them.
    let library = computed(move || {
        if !app.daemon() {
            return None;
        }
        let state = app.artifacts.get();
        app.feed
            .with(|feed| artifacts::library_lookup(&state, feed))
    });
    effect(move || {
        if let Some((list, next)) = library.get() {
            untracked(|| {
                app.load(list);
                if let Some(next) = next {
                    app.run(vec![Effect::Detail(next)]);
                }
            });
        }
    });
    let more = computed(move || {
        let state = app.artifacts.get();
        app.feed.with(|feed| artifacts::more(&state, feed))
    });
    effect(move || {
        if let Some(next) = more.get() {
            untracked(|| app.run(vec![Effect::Detail(next)]));
        }
    });
}

/// The finder: the head, the filter, then the results and the preview.
fn finder(
    app: AppState,
    page: Memo<Page>,
    downloads: save::Downloads,
    opens: browser::Opens,
) -> AnyElement {
    let form = app.form;
    if form == Form::Phone {
        let content = view()
            .child(field_bar(app, page))
            .child(phone_head(app, page))
            .child(results(app, page))
            .child(context(
                app,
                "artifact-side",
                shown::preview(app, page, downloads, opens),
            ))
            .into_element();
        return pane(app, "artifacts", content);
    }
    let cols = columns(
        app,
        vec![
            (
                if form == Form::Terminal {
                    Width::Fixed(TERMINAL_LIST)
                } else {
                    LIST
                },
                pane(app, "artifacts", results(app, page)),
            ),
            (
                Width::Fill,
                context(
                    app,
                    "artifact-side",
                    shown::preview(app, page, downloads, opens),
                ),
            ),
        ],
        1,
    );
    // On a desktop the filter and the columns keep to the page's measure under the head, as
    // every Activity page does; the filter's rule runs edge to edge as the head's does.
    let filter = match form {
        Form::Desktop => view()
            .flex_none()
            .border_b(px(1.0))
            .border_color(color(Token::Rule))
            .child(measure(app, MEASURE_PAGE, field_bar(app, page)))
            .into_element(),
        Form::Phone | Form::Terminal => field_bar(app, page),
    };
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(measured_head(
            app,
            MEASURE_PAGE,
            TITLE,
            Some(page.with_untracked(|page| page.subtitle.to_owned())),
            Vec::new(),
        ))
        .child(filter)
        .when(form == Form::Terminal, |page| page.child(term::hrule()))
        .child(measure_fill(app, MEASURE_PAGE, cols))
        .into_element()
}

/// The filter's row: the field, then how many results show; on desktop and phone the tokens'
/// hint under it.
fn field_bar(app: AppState, page: Memo<Page>) -> AnyElement {
    let form = app.form;
    let count = text(move || page.with(|page| page.results.count.clone()))
        .test_id("artifacts-count")
        .number_of_lines(1u32)
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .text_color(color(Token::Ink3));
    match form {
        Form::Terminal => view()
            .flex_row()
            .items_center()
            .h(term::rows(1.0))
            .px(term::cells(1.0))
            .child(
                view()
                    .w(term::cells(2.0))
                    .flex_shrink_0()
                    .child(text("›").text_color(color(Token::Ink3))),
            )
            .child(field(app))
            .child(term::space(2.0))
            .child(count)
            .child(term::space(2.0))
            .child(show(app, page))
            .into_element(),
        Form::Desktop | Form::Phone => {
            let small = if form == Form::Phone { 12.5 } else { 11.5 };
            view()
                .flex_none()
                .gap(px(6.0))
                .px(px(18.0))
                .py(px(10.0))
                // The field keeps a form's width, so the count stays beside what was typed.
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .max_w(px(MEASURE_FORM))
                        .gap(px(10.0))
                        .child(field(app))
                        .child(count.font_family(FONT_TEXT).text_size(px(small)))
                        .when(form == Form::Desktop, |row| row.child(show(app, page))),
                )
                // The phone's switch spans its own row, so each mode keeps its whole name.
                .when(form == Form::Phone, |bar| bar.child(show(app, page)))
                .child(
                    text(page.with_untracked(|page| page.hint))
                        .max_w(px(MEASURE_FORM))
                        .font_family(FONT_TEXT)
                        .text_size(px(small))
                        .text_color(color(Token::Ink3)),
                )
                .into_element()
        }
    }
}

/// The phone's list head: what Deliverables holds, as the desktop's subtitle says it.
fn phone_head(app: AppState, page: Memo<Page>) -> AnyElement {
    view()
        .px(px(18.0))
        .pb(px(6.0))
        .child(dim(app, page.with_untracked(|page| page.subtitle)))
        .into_element()
}

/// The switch: the deliverables, or every artifact with routine evidence, submissions, records
/// and replaced ones (test ids "seg-artifacts-0", "seg-artifacts-1").
fn show(app: AppState, page: Memo<Page>) -> AnyElement {
    seg(
        app,
        &SHOW,
        move || page.with(|page| page.all),
        move |all| app.artifacts_act(Action::All(all)),
        "seg-artifacts",
    )
}

/// The filter field. While it has the keyboard focus ↑ ↓ and Page Up/Down walk the results and
/// Enter opens the selected one full size; it takes the focus back whenever the finder asks
/// (a press on a result, the way back from full size, Find in all artifacts).
fn field(app: AppState) -> AnyElement {
    let form = app.form;
    let handle = element_ref();
    let focused = signal(false);
    effect(move || {
        if !focused.get() {
            return;
        }
        let walking = KeyOptions {
            when: When::Always,
            repeat: true,
            ..KeyOptions::default()
        };
        for (keys, walk) in [
            ("up", Walk::Up),
            ("down", Walk::Down),
            ("pageup", Walk::PageUp),
            ("pagedown", Walk::PageDown),
        ] {
            on_key_with(keys, walking, move |_| {
                app.artifacts_act(Action::Walk(walk))
            });
        }
        let once = KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        };
        on_key_with("enter", once, move |_| {
            app.artifacts_act(Action::OpenSelected)
        });
    });
    if form != Form::Phone {
        let asked = computed(move || app.artifacts.with(|state| state.focus));
        effect(move || {
            let _ = asked.get();
            after_answer(move || handle.focus());
        });
    }
    let displayed = move || app.artifacts.with(|state| state.query.clone());
    let entry = copyable_input(app, Some(handle), displayed)
        .test_id("field-artifacts")
        .label(FIELD_LABEL)
        .placeholder(PLACEHOLDER)
        .on_change(move |typed: &str| app.artifacts_act(Action::Query(typed.to_owned())))
        .on_focus(move || {
            focused.set(true);
            app.artifacts.update(|state| state.typing = true);
        })
        .on_blur(move || {
            focused.set(false);
            app.artifacts.update(|state| state.typing = false);
        })
        .flex_1()
        .min_w(px(0.0))
        .text_color(color(Token::Ink))
        .placeholder_color(move || {
            for_appearance(color(if form == Form::Terminal {
                Token::Ink3
            } else {
                Token::Ink4
            }))
        })
        .caret_color(move || for_appearance(color(Token::Ink)))
        .selection_color(move || for_appearance(color(Token::Sel)))
        .bg(AdaptiveColor::TRANSPARENT);
    match form {
        Form::Terminal => entry.h(term::rows(1.0)).into_element(),
        Form::Desktop | Form::Phone => {
            let (height, size) = if form == Form::Phone {
                (44.0, 16.0)
            } else {
                (32.0, text_size(form))
            };
            // Wide enough to type in: a narrow page wraps the count and the switch under it.
            view()
                .flex_1()
                .min_w(px(FIELD_MIN))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(height))
                .px(px(10.0))
                .rounded(px(if form == Form::Phone { 10.0 } else { 6.0 }))
                .border_1()
                .border_color(color(Token::Rule2))
                .bg(color(Token::Surface))
                .focus_within(|s| s.border_color(color(Token::Focus)))
                .child(icon(Icon::Search, 14.0, color(Token::Ink3)))
                .child(
                    entry
                        .h(px(height))
                        .font_family(FONT_TEXT)
                        .text_size(px(size)),
                )
                .into_element()
        }
    }
}

/// The results, then the list's state under them: loading, why it failed with Retry, that
/// nothing matches, or the next page.
fn results(app: AppState, page: Memo<Page>) -> AnyElement {
    let rows = computed(move || page.with(|page| page.results.rows.clone()));
    let selected = computed(move || page.with(|page| page.results.selected.clone()));
    let state = computed(move || {
        page.with(|page| {
            (
                page.results.status.clone(),
                page.results.empty.clone(),
                page.results.more,
                page.results.to_all,
            )
        })
    });
    let deliverables = page.with_untracked(|page| !page.all);
    view()
        .role(AccessibilityRole::List)
        .label(TITLE)
        .child(dynamic(move || {
            let rows = rows.get();
            untracked(|| {
                view()
                    .children(rows.iter().map(|row| {
                        if deliverables && app.form != Form::Terminal {
                            deliverable(app, row, selected)
                        } else {
                            result(app, row, selected)
                        }
                    }))
                    .into_element()
            })
        }))
        .child(dynamic(move || {
            let (status, empty, more, to_all) = state.get();
            untracked(|| below(app, status, empty, more, to_all))
        }))
        .into_element()
}

/// What stands under the results.
fn below(
    app: AppState,
    status: Status,
    empty: Option<String>,
    more: More,
    to_all: bool,
) -> AnyElement {
    let pad = |part: AnyElement| match app.form {
        Form::Terminal => view()
            .flex_row()
            .px(term::cells(1.0))
            .child(part)
            .into_element(),
        Form::Desktop | Form::Phone => view()
            .flex_row()
            .px(px(16.0))
            .py(px(10.0))
            .child(part)
            .into_element(),
    };
    let line = match status {
        Status::Loading => Some(dim(app, LOADING).into_element()),
        Status::Failed(why) => {
            let retry = button(
                app,
                RETRY,
                ButtonKind::Ghost,
                "btn-retry-artifacts",
                move || {
                    let list = app.artifacts.with_untracked(|state| {
                        app.feed.with_untracked(|feed| state.request(feed))
                    });
                    app.refresh(list);
                },
            );
            Some(notice(
                app,
                Hue::Fail,
                &vec![crate::model::span(why)],
                Some(retry),
            ))
        }
        Status::Ready => empty.map(|empty| dim(app, empty).flex_1().min_w(px(0.0)).into_element()),
    };
    let more = match more {
        More::Done => None,
        More::Loading => Some(dim(app, LOADING_MORE).into_element()),
        More::Offer => Some(button(
            app,
            LOAD_MORE,
            ButtonKind::Quiet,
            "btn-load-more",
            move || app.artifacts_act(Action::LoadMore),
        )),
    };
    // An empty Deliverables says so and offers everything else, never an empty library alone.
    let to_all = to_all.then(|| {
        button(
            app,
            library::TO_ALL,
            ButtonKind::Ghost,
            "btn-show-all",
            move || app.artifacts_act(Action::All(true)),
        )
    });
    view()
        .children(line.into_iter().chain(to_all).chain(more).map(pad))
        .into_element()
}

/// One deliverable on desktop and phone: its title, then its kind and whose it is, then its
/// description when it was given one (test id "artifact-<reference>").
fn deliverable(app: AppState, row: &Row, selected: Memo<Option<String>>) -> AnyElement {
    let me = row.reference.clone();
    let is = computed(move || selected.with(|selected| selected.as_deref() == Some(me.as_str())));
    let reference = row.reference.clone();
    let press = move || app.artifacts_act(Action::Press(reference.clone()));
    let kind = if row.featured {
        format!("{} · {}", row.kind, library::FEATURED)
    } else {
        row.kind.clone()
    };
    let facts = format!("{kind} · {} · {}", row.context, row.at);
    let words = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            plain(app, row.title.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .truncate(),
        )
        .child(dim(app, facts).truncate())
        .children(row.description.clone().map(|description| {
            text(description)
                .font_family(FONT_TEXT)
                .text_size(px(if app.form == Form::Phone { 13.5 } else { 12.5 }))
                .text_color(color(Token::Ink2))
                .w_full()
                .number_of_lines(2u32)
        }));
    let content = vec![
        view()
            .pt(px(2.0))
            .flex_shrink_0()
            .child(icon(Icon::Files, 16.0, color(Token::Ink3)))
            .into_element(),
        words.into_element(),
    ];
    let label = row.label.clone();
    let test_id = format!("artifact-{}", row.reference);
    if app.form == Form::Phone {
        return list_row_tall(app, label, test_id, move || is.get(), press, content);
    }
    revealing(
        is,
        walked_row_tall(app, label, test_id, move || is.get(), press, content),
    )
}

/// One result: on desktop and in a terminal its kind, title (with the project's chip), task and
/// date on one line; on a phone the title over the rest.
fn result(app: AppState, row: &Row, selected: Memo<Option<String>>) -> AnyElement {
    let form = app.form;
    let me = row.reference.clone();
    let is = computed(move || selected.with(|selected| selected.as_deref() == Some(me.as_str())));
    let reference = row.reference.clone();
    let press = move || app.artifacts_act(Action::Press(reference.clone()));
    let test_id = format!("artifact-{}", row.reference);
    if form == Form::Phone {
        let facts = [
            Some(row.kind.as_str()),
            (!row.library).then_some(row.task.as_str()),
            row.run.as_deref(),
            row.project.as_deref(),
            Some(row.at.as_str()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let content = vec![
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(plain(app, row.shown_title.clone()).truncate())
                .child(dim(app, facts).truncate())
                .into_element(),
        ];
        return list_row_tall(
            app,
            row.label.clone(),
            test_id,
            move || is.get(),
            press,
            content,
        );
    }
    let terminal = form == Form::Terminal;
    let fixed = |words: Text, cells: f32, points: f32| {
        let words = words.number_of_lines(1u32).flex_shrink_0();
        if terminal {
            words.w(term::cells(cells)).into_element()
        } else {
            words.w(px(points)).into_element()
        }
    };
    let content = vec![
        fixed(dim(app, row.kind.clone()), KIND_CELLS, 74.0),
        // The one-line row keeps a given description after its title, dimmed, cut with it.
        titled(
            app,
            plain(app, row.shown_title.clone())
                .children(row.description.as_ref().map(|description| {
                    text(format!(" — {description}")).text_color(color(Token::Ink3))
                }))
                .truncate(),
            None,
        ),
        fixed(
            mono(
                app,
                if row.library {
                    String::new()
                } else {
                    row.task.to_string()
                },
            )
            .text_color(color(Token::Ink2)),
            TASK_CELLS,
            44.0,
        ),
        fixed(
            dim(app, row.run.clone().unwrap_or_default()),
            RUN_CELLS,
            28.0,
        ),
        fixed(
            dim(app, row.project.clone().unwrap_or_default()).truncate(),
            PROJECT_CELLS,
            64.0,
        ),
        fixed(dim(app, row.at.clone()).text_right(), DATE_CELLS, 52.0),
    ];
    revealing(
        is,
        walked_row(
            app,
            row.label.clone(),
            test_id,
            move || is.get(),
            press,
            content,
        ),
    )
}
