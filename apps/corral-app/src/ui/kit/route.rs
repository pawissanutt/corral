//! A New or Edit form's routing note under its tags: the workspace's routing-label menu and the
//! engine's predicted worker for what the form holds now. Every word of both is corrald's
//! `route.preview` reply; drawing them again never asks or decides anything.

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::daemon::Operation;
use crate::model::work::Record;
use crate::model::work::{self, MENU_HINT, RouteLine, RouteWatch, Verb};
use crate::state::AppState;
use crate::ui::kit::marks::hue_ink;
use crate::ui::tokens::{FONT_TEXT, Token, color};

/// The note for `verb`'s form, asking again only when the draft the values make changes; `None`
/// for a form that files no task.
pub fn note(
    app: AppState,
    verb: Verb,
    values: Memo<Vec<String>>,
    initial: Vec<String>,
    record: Option<Record>,
) -> Option<AnyElement> {
    // Only a form that files a task has a draft; its first one is read by the effect below.
    if !matches!(verb, Verb::Edit | Verb::NewTask) {
        return None;
    }
    let watch = signal(RouteWatch::default());
    // Save patches the task as stored when it lands, so predict from the stored task as it is
    // now, not as it was when the form opened.
    let saved = computed(move || match &record {
        Some(Record::Task(id)) => app.feed.with(|feed| {
            crate::model::tasks::task_at(feed, id).map(|row| work::saved_route(row.task()))
        }),
        _ => None,
    });
    let draft = computed(move || {
        let saved = saved.get();
        values.with(|values| work::route_draft(verb, values, &initial, saved.as_ref()))
    });
    effect(move || {
        let Some(draft) = draft.get() else {
            return;
        };
        untracked(|| {
            let mut asked = None;
            watch.update(|watch| asked = watch.want(draft));
            if let Some(draft) = asked {
                let key = app.route_preview(corral_protocol::app::RoutePreviewQuery {
                    draft,
                    labels_from: None,
                });
                watch.update(|watch| watch.sent(key));
            }
        });
    });
    // The reply to the request in flight, once corrald has answered it.
    effect(move || {
        let Some(key) = watch.with(|watch| watch.pending().cloned()) else {
            return;
        };
        let reply: Option<Operation> = app.feed.with(|feed| {
            feed.operations
                .get(&key)
                .filter(|reply| !reply.loading)
                .cloned()
        });
        if let Some(reply) = reply {
            untracked(|| {
                watch.update(|watch| watch.settle(&key, &reply));
                // A menu larger than one reply reads on, page by page, for the same draft.
                if let Some((draft, from)) = watch.with(RouteWatch::more) {
                    let key = app.route_preview(corral_protocol::app::RoutePreviewQuery {
                        draft,
                        labels_from: Some(from),
                    });
                    watch.update(|watch| watch.paged(key));
                }
            });
        }
    });
    let form = app.form;
    Some(dynamic(move || {
        let note = watch.with(RouteWatch::note);
        let menu = note.menu.map(|entries| {
            view()
                .test_id("route-menu")
                .gap(px(if form == Form::Terminal { 0.0 } else { 2.0 }))
                .child(line(form, MENU_HINT.into(), Token::Ink2))
                .children(
                    entries
                        .into_iter()
                        .map(|entry| line(form, format!("· {entry}"), Token::Ink3)),
                )
        });
        let route = note.line.map(|RouteLine { words, hue }| {
            view()
                .test_id("route-predicted")
                .child(styled(form, text(words).text_color(hue_ink(hue))))
        });
        view()
            .test_id("route-note")
            .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
            .children(menu)
            .children(route)
            .into_element()
    }))
}

fn line(form: Form, words: String, ink: Token) -> AnyElement {
    styled(form, text(words).text_color(color(ink)))
}

fn styled(form: Form, words: Text) -> AnyElement {
    match form {
        Form::Terminal => words.into_element(),
        Form::Desktop | Form::Phone => words
            .font_family(FONT_TEXT)
            .text_size(px(12.0))
            .line_height(px(17.0))
            .into_element(),
    }
}
