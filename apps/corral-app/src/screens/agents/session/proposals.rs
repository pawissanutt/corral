//! The dock's configuration proposal lines: each proposal this conversation prepared or checked
//! (`model::proposal::in_session`, remembered in `proposal::State::known` so one that scrolled
//! out of the loaded transcript stays), newest first, with the daemon's state, and Review, which
//! opens the shared review sheet (`screens::proposal`). Past `MAX_SHOWN`, `+n older` unfolds the
//! rest. The lines come back after a reconnect, so a proposal outlives the turn that made it.
//! A fresh connection reads only the newest transcript page: `btn-proposal-further` (or the
//! conversation's own scroll back) reads the page before it, whose proposals then join the dock.
//! Only the lines on screen read their reviews.
//! test ids `proposal-<id>`, `btn-proposal-review-<id>`, `btn-proposal-older`,
//! `btn-proposal-further`.

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::proposal::{Action, Line, MAX_SHOWN, in_session, line, older_available};
use crate::model::session::SessionPage;
use crate::screens::proposal::run;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};

use super::cards::{TARGET, tint, words};

/// The conversation `page` shows: its scope, the proposals it has named, newest first, and
/// whether its transcript has an older page to look in.
pub(super) fn found(app: AppState, page: Memo<SessionPage>) -> Memo<(String, Vec<String>, bool)> {
    let scope = computed(move || page.with(|p| p.id.to_string()));
    let named = computed(move || {
        let scope = scope.get();
        app.feed.with(|feed| in_session(feed, &scope))
    });
    effect(move || {
        let ids = named.get();
        if !ids.is_empty() {
            let session = scope.get();
            untracked(|| run(app, Action::Seen { session, ids }));
        }
    });
    computed(move || {
        let scope = scope.get();
        let known = app
            .proposals
            .with(|state| state.known.get(&scope).cloned().unwrap_or_default());
        let older = app.feed.with(|feed| older_available(feed, &scope));
        (scope, known, older)
    })
}

pub(super) fn lines(app: AppState, found: Memo<(String, Vec<String>, bool)>) -> AnyElement {
    let form = app.form;
    let all = signal(false);
    // Only the lines on screen read their reviews; unfolding reads the rest.
    let wanted = computed(move || {
        let (_, mut ids, _) = found.get();
        if !all.get() {
            ids.truncate(MAX_SHOWN);
        }
        ids
    });
    effect(move || {
        let ids = wanted.get();
        if !ids.is_empty() {
            untracked(|| run(app, Action::Shown(ids)));
        }
    });
    let shown = computed(move || {
        let (_, ids, _) = found.get();
        app.proposals.with(|state| {
            app.feed.with(|feed| {
                ids.iter()
                    .map(|id| line(state, feed, id))
                    .collect::<Vec<Line>>()
            })
        })
    });
    dynamic(move || {
        let mut lines = shown.get();
        let older = lines.len().saturating_sub(MAX_SHOWN);
        let unfolded = all.get();
        if !unfolded {
            lines.truncate(MAX_SHOWN);
        }
        let (scope, _, older_page) = found.get();
        (!lines.is_empty()).then(|| {
            untracked(|| {
                // A fresh connection reads only the newest transcript page: look further back
                // for proposals named before it, one page per press.
                let further = older_page.then(|| {
                    let session = crate::model::Id::from(scope.as_str());
                    button(
                        app,
                        "Look further back",
                        ButtonKind::Quiet,
                        "btn-proposal-further",
                        move || {
                            app.session_press(crate::model::session::Action::Older(session.clone()))
                        },
                    )
                });
                let toggle = (older > 0).then(|| {
                    button(
                        app,
                        if unfolded {
                            "Fewer proposals".to_owned()
                        } else {
                            format!("+{older} older")
                        },
                        ButtonKind::Quiet,
                        "btn-proposal-older",
                        move || all.update(|all| *all = !*all),
                    )
                });
                view()
                    .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
                    .children(lines.into_iter().map(|l| row(app, l)).collect::<Vec<_>>())
                    .children(toggle)
                    .children(further)
                    .into_element()
            })
        })
    })
    .into_element()
}

fn row(app: AppState, line: Line) -> AnyElement {
    let form = app.form;
    let id = line.id.clone();
    let text = words(form, line.text, tint(line.hue))
        .flex_1()
        .min_w(px(0.0));
    let review = button(
        app,
        "Review",
        ButtonKind::Ghost,
        format!("btn-proposal-review-{}", line.id),
        move || run(app, Action::Open(id.clone())),
    );
    view()
        .test_id(&format!("proposal-{}", line.id))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .when(form == Form::Phone, |r| r.min_h(px(TARGET)))
        .child(text)
        .child(review)
        .into_element()
}
