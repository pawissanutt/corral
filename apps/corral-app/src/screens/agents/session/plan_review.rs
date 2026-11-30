//! Plan review (`session::PlanDoc`, `session::PlanReview`): the plan a session in plan mode
//! submitted, opened from its line in the dock. The document takes the conversation's place,
//! drawn as Markdown at the prose measure under its title and facts, with where the read of the
//! whole document stands; the dock holds its card: the model an execute option runs on with
//! Change (the session's model list), the host's options, the one field for feedback or a note,
//! and Not now. Its keys work while the dock has them, as a docked choice's do. The side pane's
//! session tab and Ask's drawer review in place the same way (`in_place`, the page's view bar
//! leading back); the phone sheet, a Home card and the Sessions inspector keep the review's line.
//! test ids `plan-review`, `btn-plan-retry`, `dock-<card>`, `opt-<card>-<n>`, `btn-plan-model`,
//! `field-answer-<card>-0`, `btn-plan-send`, `btn-card-not-now`.

use std::cell::Cell;
use std::rc::Rc;

use nsh_core::prelude::*;

use crate::model::hue::Hue;
use crate::model::session::{Body, PlanDoc, PlanReview, SessionPage};
use crate::model::{Form, Id};
use crate::screens::markdown::{markdown, provide_styles};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button, button_with};
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::page::measure;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_PROSE, Token, color};

use super::super::run;
use super::cards::{foot_row, frame, hint, options_list, press, quiet, standing, tint, words};
use super::decision::text_row;

/// Ask's transcript place: `chat` (the transcript) until a plan review opens on the session,
/// then the document, as the page's main view does; each is drawn again only when that changes.
pub(super) fn in_place(
    app: AppState,
    page: Memo<SessionPage>,
    chat: fn(AppState, Memo<SessionPage>) -> AnyElement,
) -> AnyElement {
    let reviewing = computed(move || page.with(|p| matches!(p.body, Body::PlanReview(_))));
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(dynamic(move || {
            let reviewing = reviewing.get();
            untracked(|| {
                if reviewing {
                    document(app, page)
                } else {
                    chat(app, page)
                }
            })
        }))
        .into_element()
}

/// The plan document in the conversation's place, in its own scroll.
pub(super) fn document(app: AppState, page: Memo<SessionPage>) -> AnyElement {
    let doc = computed(move || {
        page.with(|p| match &p.body {
            Body::PlanReview(doc) => Some(doc.clone()),
            _ => None,
        })
    });
    let shown =
        dynamic(move || doc.with(|doc| doc.as_ref().map(|doc| untracked(|| content(app, doc)))));
    scroll()
        .test_id("plan-review")
        .flex_1()
        .min_h(px(0.0))
        .child(shown)
        .into_element()
}

fn content(app: AppState, doc: &PlanDoc) -> AnyElement {
    let form = app.form;
    let title = text(doc.title.clone())
        .role(AccessibilityRole::Header)
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink));
    let title = match form {
        Form::Terminal => title,
        _ => title
            .font_family(FONT_TEXT)
            .text_size(px(17.0))
            .line_height(px(24.0)),
    };
    let facts = (!doc.facts.is_empty()).then(|| quiet(form, doc.facts.clone()));
    let note = doc.note.clone().map(|(hue, said)| {
        let retry = doc.retry.clone().map(|action| {
            button(
                app,
                "Retry",
                ButtonKind::Quiet,
                "btn-plan-retry",
                move || run(app, action.clone()),
            )
        });
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(if form == Form::Terminal { 16.0 } else { 8.0 }))
            .child(words(form, said, tint(hue)).flex_1().min_w(px(0.0)))
            .children(retry)
    });
    provide_styles(app);
    let body = doc.body.as_ref().map(|body| markdown(app, body, false));
    let column = view()
        .gap(px(if form == Form::Terminal { 0.0 } else { 8.0 }))
        .child(title)
        .children(facts)
        .children(note)
        .children((form == Form::Terminal).then(term::blank))
        .children(body);
    match form {
        Form::Terminal => column.px(term::cells(1.0)).into_element(),
        Form::Desktop => measure(
            app,
            MEASURE_PROSE,
            column.px(px(18.0)).py(px(14.0)).into_element(),
        ),
        Form::Phone => column.px(px(16.0)).py(px(12.0)).into_element(),
    }
}

/// The opened review's card in the dock (`dock.plan`), built once per card.
pub(super) fn choices(app: AppState, page: Memo<SessionPage>) -> AnyElement {
    let card = computed(move || page.with(|p| p.dock.plan.clone()));
    let id = computed(move || card.with(|c| c.as_ref().map(|c| c.card.clone())));
    dynamic(move || id.get().map(|_| untracked(|| review_card(app, page, card))))
}

fn review_card(
    app: AppState,
    page: Memo<SessionPage>,
    card: Memo<Option<PlanReview>>,
) -> AnyElement {
    let form = app.form;
    let test_id = untracked(|| card.with(|c| c.as_ref().map(|c| c.id.clone()).unwrap_or_default()));
    let model =
        computed(move || card.with(|c| c.as_ref().map(|c| (c.model.clone(), c.change.clone()))));
    let model_trailing = dynamic(move || {
        let (model, change) = model.get()?;
        Some(untracked(|| {
            let short = model.strip_prefix("Model: ").unwrap_or(&model);
            let short = short.rsplit('/').next().unwrap_or(short);
            if form == Form::Terminal {
                return view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(words(form, model, color(Token::Ink2)))
                    .child(button(
                        app,
                        "Change",
                        ButtonKind::Quiet,
                        "btn-plan-model",
                        move || run(app, change.clone()),
                    ))
                    .into_element();
            }
            button_with(
                app,
                format!("{short} ▾"),
                ButtonKind::Ghost,
                ButtonOptions {
                    compact: form == Form::Desktop,
                    ..ButtonOptions::default()
                },
                "btn-plan-model",
                move || run(app, change.clone()),
            )
            .into_element()
        }))
    });
    let options =
        computed(move || card.with(|c| c.as_ref().map(|c| c.options.clone()).unwrap_or_default()));
    let keyed = computed(move || page.with(SessionPage::plan_option_keys));
    let armed = Rc::new(Cell::new(true));
    let rows = options_list(app, options, armed.clone(), Some(keyed), true, None);
    let row = computed(move || card.with(|c| c.as_ref().map(|c| c.words.clone())));
    let submit = computed(move || card.with(|c| c.as_ref().and_then(|c| c.submit.clone())));
    let asking = computed(move || card.with(|c| c.as_ref().is_some_and(|c| c.asking)));
    // Keep planning asks for the feedback: the field is drawn again with the keys on it.
    let field = dynamic(move || {
        let asking = asking.get();
        let armed = armed.clone();
        untracked(|| {
            row.get()
                .map(|first| text_row(app, first, row, armed, submit, asking))
        })
    });
    let state = computed(move || {
        card.with(|c| {
            c.as_ref().map(|c| {
                (
                    c.read.clone(),
                    c.sending,
                    c.inert.clone(),
                    c.preparing.clone(),
                )
            })
        })
    });
    // The host took the choice and prepares the execution's context: its words, not `sending…`.
    let state = dynamic(move || {
        let (read, sending, inert, preparing) = state.get()?;
        untracked(|| match preparing.filter(|_| inert.is_none()) {
            Some(said) => Some(preparing_line(app, said)),
            None => standing(app, read, sending, inert.as_deref()),
        })
    });
    let retry = computed(move || card.with(|c| c.as_ref().and_then(|c| c.probe_retry.clone())));
    let retry = dynamic(move || {
        retry.get().map(|action| {
            untracked(|| {
                button(
                    app,
                    "Retry status",
                    ButtonKind::Quiet,
                    "btn-plan-status-retry",
                    move || run(app, action.clone()),
                )
                .into_element()
            })
        })
    });
    let foot = computed(move || {
        card.with(|c| {
            c.as_ref().map(|c| {
                (
                    c.submit.clone().filter(|_| c.asking),
                    c.not_now.clone(),
                    c.hint.clone(),
                )
            })
        })
    });
    let foot = dynamic(move || {
        let (send, not_now, keys) = foot.get()?;
        let show_keys = keyed.get();
        Some(untracked(|| {
            let not_now = press(
                app,
                "Not now",
                ButtonKind::Quiet,
                "btn-card-not-now",
                not_now,
                ButtonOptions {
                    key_hint: Some("Esc"),
                    ..ButtonOptions::default()
                },
            );
            let send = send.map(|action| {
                press(
                    app,
                    "Send feedback",
                    ButtonKind::Primary,
                    "btn-plan-send",
                    action,
                    ButtonOptions::default(),
                )
            });
            foot_row(
                app,
                if show_keys { hint(app, &keys) } else { None },
                [not_now].into_iter().chain(send).collect(),
            )
        }))
    });
    frame(
        app,
        &test_id,
        move || card.with(|c| c.as_ref().map(|c| c.title.clone()).unwrap_or_default()),
        Some(model_trailing),
        vec![rows, field, state, retry, foot],
        false,
    )
}

/// Banner shown at the top of the docked side pane while its Plan Review is expanded to the main
/// page, keeping the conversation live in the pane with a one-click return.
pub(super) fn elsewhere_banner(app: AppState, id: Id) -> AnyElement {
    let form = app.form;
    let back_id = id.clone();
    let row = view()
        .test_id("plan-review-in-page")
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .child(
            words(form, "Reviewing plan in main view", hue_ink(Hue::You))
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w(px(0.0)),
        )
        .child(button_with(
            app,
            "Bring back",
            ButtonKind::Quiet,
            ButtonOptions {
                compact: form == Form::Desktop,
                ..ButtonOptions::default()
            },
            "btn-plan-return-pane",
            move || app.return_plan_to_pane(&back_id),
        ));
    match form {
        Form::Terminal => row.px(term::cells(1.0)).into_element(),
        _ => view()
            .flex_none()
            .px(px(10.0))
            .pt(px(8.0))
            .child(
                row.px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(color(Token::YouBg))
                    .border_1()
                    .border_color(color(Token::You).opacity(0.35)),
            )
            .into_element(),
    }
}

/// `Choice received; preparing a clean context…` with the running mark, while the host prepares
/// the context the plan executes in; the options stay muted until it starts or says why not.
fn preparing_line(app: AppState, said: String) -> AnyElement {
    let form = app.form;
    view()
        .test_id("plan-preparing")
        .flex_row()
        .items_center()
        .gap(px(if form == Form::Terminal { 8.0 } else { 6.0 }))
        .children(super::state_mark(app, true, None, Hue::Worker))
        .child(words(form, said, tint(Hue::Worker)).flex_1().min_w(px(0.0)))
        .into_element()
}
