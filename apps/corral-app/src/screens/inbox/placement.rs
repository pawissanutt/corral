//! A document placement in the inspector: the proposal (its exact source, opened in the
//! artifact finder; the title and reason; where it would go, a new folder or an existing
//! document at its revision said so), where a decided one actually went (opened in Documents at
//! that revision), and in To review Accept, Redirect… and Dismiss. Redirect lists the library
//! as corrald serves it now and sends nothing until the destination shown is confirmed. Every
//! word and branch is `model::inbox::placement`'s.
//!
//! Test ids: "btn-inbox-accept", "btn-inbox-redirect", "btn-inbox-dismiss",
//! "btn-inbox-source", "btn-inbox-proposed-doc", "btn-inbox-placed", "inbox-redirect",
//! "field-inbox-redirect", "redirect-same", "redirect-doc-<D-n>", "redirect-folder-<root|F-n>",
//! "field-inbox-new-folder", "btn-inbox-redirect-confirm", "btn-inbox-redirect-cancel",
//! "inbox-placement-status".

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::act::ActStatus;
use crate::model::effect::Effect;
use crate::model::inbox::placement::{self, Choice, Picker, Proposal, TreeStatus};
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::entry::{caption, look};
use crate::ui::kit::filters::search_field;
use crate::ui::kit::text::{h3, label_value, plain};

use super::quiet;

fn gap(app: AppState) -> f32 {
    if app.form == Form::Terminal { 0.0 } else { 8.0 }
}

fn facts(app: AppState, facts: &[(&'static str, String)]) -> Vec<AnyElement> {
    facts
        .iter()
        .map(|(label, value)| label_value(app, *label, plain(app, value.clone()).into_element()))
        .collect()
}

/// The proposal, and where a decided one went.
pub(super) fn proposal(app: AppState, shown: &Proposal) -> Vec<AnyElement> {
    let mut parts = vec![h3(app, placement::PROPOSED, None)];
    if let Some(source) = shown.source.clone() {
        let cite = source.clone();
        let open = button(
            app,
            format!("{} {source}", placement::OPEN_SOURCE),
            ButtonKind::Ghost,
            "btn-inbox-source",
            // Already canonical (`T-12:3` or `<project>:4`): the finder opens it as named.
            move || {
                app.run(vec![Effect::OpenArtifact {
                    reference: cite.clone(),
                    section: None,
                }])
            },
        );
        parts.push(label_value(app, placement::SOURCE, open));
    }
    parts.extend(facts(app, &[(placement::TITLE_LABEL, shown.title.clone())]));
    if let Some(reason) = shown.reason.clone() {
        parts.extend(facts(app, &[(placement::REASON, reason)]));
    }
    parts.extend(facts(app, &shown.proposed));
    if let (Some(project), Some((document, revision))) =
        (shown.project.clone(), shown.document.clone())
    {
        parts.push(button(
            app,
            format!("Open {document} at revision {revision}"),
            ButtonKind::Quiet,
            "btn-inbox-proposed-doc",
            move || app.inbox_open_document(&project, &document, revision),
        ));
    }
    if let Some(placed) = shown.placed.clone() {
        parts.push(h3(app, placement::PLACED, None));
        parts.extend(facts(app, &placed.facts));
        if let Some(project) = shown.project.clone() {
            parts.push(button(
                app,
                placed.open.clone(),
                ButtonKind::Ghost,
                "btn-inbox-placed",
                move || app.inbox_open_document(&project, &placed.document, placed.revision),
            ));
        }
    }
    parts
}

/// Accept, Redirect… and Dismiss for an open placement, then what stands under them.
pub(super) fn actions(
    app: AppState,
    id: &str,
    shown: Option<&Proposal>,
) -> (Vec<AnyElement>, Vec<AnyElement>) {
    let project = shown.and_then(|shown| shown.project.clone());
    let (accept_id, accept_project) = (id.to_owned(), project.clone());
    let (dismiss_id, dismiss_project) = (id.to_owned(), project.clone());
    let mut row = vec![button(
        app,
        placement::ACCEPT,
        ButtonKind::Primary,
        "btn-inbox-accept",
        move || app.inbox_accept(&accept_id, accept_project.clone()),
    )];
    if let Some(project) = project.clone() {
        let item = id.to_owned();
        row.push(button(
            app,
            placement::REDIRECT,
            ButtonKind::Ghost,
            "btn-inbox-redirect",
            move || app.inbox_redirect(&item, &project),
        ));
    }
    row.push(button(
        app,
        placement::DISMISS,
        ButtonKind::Quiet,
        "btn-inbox-dismiss",
        move || app.inbox_dismiss(&dismiss_id, dismiss_project.clone()),
    ));
    let mut below = vec![quiet(app, placement::NOTE).into_element(), status(app, id)];
    if project.is_none() {
        below.push(quiet(app, placement::NO_PROJECT).into_element());
    }
    below.push(redirect(
        app,
        id,
        shown.and_then(|shown| shown.target.clone()),
    ));
    (row, below)
}

/// Sending, or why the last decision on this item did nothing.
fn status(app: AppState, id: &str) -> AnyElement {
    let item = id.to_owned();
    let line = computed(move || {
        let (sent, refused) = app.inbox.with(|state| {
            (
                state
                    .sent
                    .as_ref()
                    .filter(|sent| sent.item == item)
                    .map(|sent| sent.key.clone()),
                state.refused.as_deref() == Some(item.as_str()),
            )
        });
        match sent {
            Some(key) => matches!(app.act_status(&key), Some(ActStatus::Pending) | None)
                .then_some(placement::SENDING),
            None => refused.then_some(placement::REFUSED),
        }
    });
    dynamic(move || {
        let line = line.get()?;
        Some(untracked(|| {
            quiet(app, line)
                .test_id("inbox-placement-status")
                .into_element()
        }))
    })
    .into_element()
}

/// The Redirect panel while it is open for this item.
fn redirect(
    app: AppState,
    id: &str,
    proposed: Option<corral_types::placement::PlacementTarget>,
) -> AnyElement {
    let item = id.to_owned();
    let open = computed(move || {
        app.inbox.with(|state| {
            state
                .redirect
                .as_ref()
                .is_some_and(|redirect| redirect.item == item)
        })
    });
    dynamic(move || {
        if !open.get() {
            return None;
        }
        let proposed = proposed.clone();
        Some(untracked(|| panel(app, proposed)))
    })
    .into_element()
}

fn panel(app: AppState, proposed: Option<corral_types::placement::PlacementTarget>) -> AnyElement {
    let picker = computed(move || {
        app.inbox.with(|state| {
            let redirect = state.redirect.as_ref()?;
            Some(
                app.feed
                    .with(|feed| placement::picker(redirect, proposed.as_ref(), feed)),
            )
        })
    });
    let choices = computed(move || {
        picker.with(|picker| {
            picker.as_ref().map(|picker| Picker {
                chosen: Vec::new(),
                creates: false,
                ..picker.clone()
            })
        })
    });
    let chosen = computed(move || {
        picker.with(|picker| {
            picker
                .as_ref()
                .map(|picker| picker.chosen.clone())
                .unwrap_or_default()
        })
    });
    let creates = computed(move || {
        picker.with(|picker| picker.as_ref().is_some_and(|picker| picker.creates))
    });
    let filter = search_field(
        app,
        "field-inbox-redirect",
        placement::FILTER_LABEL,
        move || {
            app.inbox.with(|state| {
                state
                    .redirect
                    .as_ref()
                    .map(|redirect| redirect.filter.clone())
                    .unwrap_or_default()
            })
        },
        move |typed| app.inbox_redirect_filter(typed),
    );
    let list = dynamic(move || {
        let shown = choices.get()?;
        Some(untracked(|| choice_list(app, shown)))
    })
    .into_element();
    let new_folder =
        dynamic(move || creates.get().then(|| untracked(|| folder_field(app)))).into_element();
    let summary = dynamic(move || {
        let chosen = chosen.get();
        Some(untracked(|| confirm(app, &chosen)))
    })
    .into_element();
    view()
        .test_id("inbox-redirect")
        .role(AccessibilityRole::Group)
        .label(placement::REDIRECT_HEAD)
        .gap(px(gap(app)))
        .child(h3(app, placement::REDIRECT_HEAD, None))
        .child(quiet(app, placement::REDIRECT_LEAD))
        .child(filter)
        .child(list)
        .child(new_folder)
        .child(summary)
        .into_element()
}

fn choice_button(app: AppState, choice: Choice) -> AnyElement {
    let kind = if choice.picked {
        ButtonKind::Primary
    } else {
        ButtonKind::Ghost
    };
    let destination = choice.destination.clone();
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(button(app, choice.label, kind, choice.test_id, move || {
            app.inbox_redirect_pick(destination.clone())
        }))
        .child(quiet(app, choice.words))
        .into_element()
}

fn choice_list(app: AppState, picker: Picker) -> AnyElement {
    let mut parts: Vec<AnyElement> = Vec::new();
    match picker.status {
        TreeStatus::Reading => parts.push(quiet(app, placement::READING).into_element()),
        TreeStatus::Unavailable(why) => parts.push(quiet(app, why).into_element()),
        TreeStatus::Ready => {
            if let Some(same) = picker.same {
                parts.push(choice_button(app, same));
            }
            if !picker.documents.is_empty() {
                parts.push(caption(app.form, placement::EXISTING).into_element());
                parts.extend(
                    picker
                        .documents
                        .into_iter()
                        .map(|choice| choice_button(app, choice)),
                );
            }
            if !picker.folders.is_empty() {
                parts.push(caption(app.form, placement::CREATE).into_element());
                parts.extend(
                    picker
                        .folders
                        .into_iter()
                        .map(|choice| choice_button(app, choice)),
                );
            }
            if picker.more > 0 {
                parts.push(
                    quiet(app, format!("{} more: type to narrow them", picker.more)).into_element(),
                );
            }
            if parts.is_empty() {
                parts.push(quiet(app, placement::NOTHING).into_element());
            }
        }
    }
    view()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 4.0 }))
        .children(parts)
        .into_element()
}

fn folder_field(app: AppState) -> AnyElement {
    let form = app.form;
    let entry = copyable_input(app, None, move || {
        app.inbox.with(|state| {
            state
                .redirect
                .as_ref()
                .map(|redirect| redirect.new_folder.clone())
                .unwrap_or_default()
        })
    })
    .test_id("field-inbox-new-folder")
    .label(placement::NEW_FOLDER_LABEL)
    .on_change(move |typed: &str| app.inbox_redirect_new_folder(typed));
    view()
        .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(caption(form, placement::NEW_FOLDER_LABEL))
        .child(look(entry, form, false))
        .into_element()
}

/// The pick in words and Redirect here; Cancel always.
fn confirm(app: AppState, chosen: &[(&'static str, String)]) -> AnyElement {
    let mut parts: Vec<AnyElement> = Vec::new();
    let mut buttons: Vec<AnyElement> = Vec::new();
    if !chosen.is_empty() {
        parts.push(h3(app, placement::CHOSEN, None));
        parts.extend(facts(app, chosen));
        buttons.push(button(
            app,
            placement::CONFIRM,
            ButtonKind::Primary,
            "btn-inbox-redirect-confirm",
            move || app.inbox_redirect_confirm(),
        ));
    }
    buttons.push(button(
        app,
        placement::CANCEL,
        ButtonKind::Quiet,
        "btn-inbox-redirect-cancel",
        move || app.inbox_redirect_cancel(),
    ));
    parts.push(
        view()
            .flex_row()
            .flex_wrap()
            .gap(px(8.0))
            .children(buttons)
            .into_element(),
    );
    view().gap(px(gap(app))).children(parts).into_element()
}
