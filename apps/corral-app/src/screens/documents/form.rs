//! The open curation form, in the detail's place: its title and lead, its fields, the folder it
//! puts something in, and Send and Cancel. Nothing is checked here: the form sends what is
//! typed as its `Op::Document`, and a refusal opens the app's refusal sheet with the form
//! kept as typed. Escape closes it (`state.rs`).
//!
//! Test ids: "documents-form", "field-documents-<slug>", "seg-documents-type-<type>",
//! "seg-documents-place-<root|F-n>", "btn-documents-send", "btn-documents-cancel".

use nsh_core::prelude::*;

use super::quiet;
use crate::model::Form;
use crate::model::act::{Act, ActStatus};
use crate::model::documents::{
    Action, CANCEL, Draft, Field, FormKind, Made, PLACE, Page, SENDING, TYPE_CAPTION, served_tree,
    tree,
};
use crate::model::effect::Effect;
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::entry::{caption, look};
use crate::ui::kit::text::h3;
use crate::ui::tokens::{Token, color};

/// Sends the open form's operation for the page's project and keeps its key, so the form
/// closes when corrald applies it.
fn send(app: AppState, data: Memo<Page>, opened: u64) {
    // Only the draft this form was drawn for: never one opened since.
    if app.documents.with_untracked(|state| state.opened) != opened {
        return;
    }
    let Some(project) = data.with_untracked(|page| page.project.clone()) else {
        return;
    };
    // One send per form: a second press while corrald works on the first would repeat it.
    let Some(draft) = app
        .documents
        .with_untracked(|state| state.sent.is_none().then(|| state.draft.clone()).flatten())
    else {
        return;
    };
    // The highest numbers the tree holds now: what was made is the one past them.
    let (folders, documents) = app.feed.with_untracked(|feed| {
        served_tree(feed, &project)
            .map(tree::highest)
            .unwrap_or_default()
    });
    let made = match draft.kind {
        FormKind::NewFolder => Some((
            Made::Folder {
                parent: draft.place.clone(),
                name: draft.name.clone(),
            },
            folders,
        )),
        FormKind::Publish | FormKind::AddArtifact { .. } => Some((
            Made::Document {
                artifact: draft.artifact.clone(),
            },
            documents,
        )),
        _ => None,
    };
    let op = draft.op(&project);
    let mut key = None;
    app.act(app.work, |state, _| {
        let act = Act::new(&mut state.ids, op, false);
        key = Some(act.key.clone());
        vec![Effect::Act(act)]
    });
    // The dispatcher drops an identical operation still waiting for corrald (a form cancelled
    // and opened again while its first send is out): this form then waits for nothing.
    if let Some(key) = key
        && untracked(|| app.act_status(&key).is_some())
    {
        app.documents_act(Action::Sent { key, made });
    }
}

fn value(app: AppState, field: Field) -> String {
    app.documents.with(|state| {
        state
            .draft
            .as_ref()
            .map(|draft| draft.value(field).to_owned())
            .unwrap_or_default()
    })
}

fn input(app: AppState, data: Memo<Page>, field: Field, opened: u64) -> AnyElement {
    let form = app.form;
    let multiline = matches!(field, Field::Description | Field::Note);
    let entry = copyable_input(app, None, move || value(app, field))
        .test_id(&format!("field-documents-{}", field.slug()))
        .label(field.label())
        .placeholder(field.placeholder())
        .on_change(move |typed: &str| app.documents_act(Action::Edit(field, typed.to_owned())));
    // A prose field takes Enter as a new line; a one-line field sends the form.
    let entry = if multiline {
        entry
    } else {
        entry.on_submit(move |_: &str| send(app, data, opened))
    };
    view()
        .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(caption(form, field.label()))
        .child(look(entry, form, multiline))
        .into_element()
}

/// The types the tree uses beside the usual ones; a press types it.
fn types(app: AppState, data: Memo<Page>) -> AnyElement {
    // Tracked, as the destinations are: the tree's types arrive with it.
    let types = computed(move || data.with(|page| page.types.clone()));
    dynamic(move || {
        let types = types.get();
        untracked(|| {
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(quiet(app, TYPE_CAPTION))
                .children(types.into_iter().map(|kind| {
                    let typed = kind.clone();
                    button(
                        app,
                        kind.clone(),
                        ButtonKind::Quiet,
                        format!("seg-documents-type-{kind}"),
                        move || app.documents_act(Action::Edit(Field::Type, typed.clone())),
                    )
                }))
                .into_element()
        })
    })
    .into_element()
}

/// The destination: the root, then every folder by its path, the chosen one marked.
fn places(app: AppState, data: Memo<Page>) -> AnyElement {
    // Tracked: a form opened from Artifacts can show before the tree is read, and the folders
    // it offers must follow the tree once it arrives.
    let places = computed(move || data.with(|page| page.places.clone()));
    let chosen = computed(move || {
        app.documents
            .with(|state| state.draft.as_ref().map(|draft| draft.place.clone()))
    });
    let choices = dynamic(move || {
        let chosen = chosen.get().flatten();
        let places = places.get();
        untracked(|| {
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .role(AccessibilityRole::Group)
                .label(PLACE)
                .children(places.into_iter().map(|(place, label)| {
                    let kind = if place == chosen {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Ghost
                    };
                    let id = format!("seg-documents-place-{}", place.as_deref().unwrap_or("root"));
                    button(app, label, kind, id, move || {
                        app.documents_act(Action::Place(place.clone()))
                    })
                }))
                .into_element()
        })
    })
    .into_element();
    view()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(caption(app.form, PLACE))
        .child(choices)
        .into_element()
}

/// The form for the draft open when it was built; the detail rebuilds it for another one.
pub(super) fn form(app: AppState, data: Memo<Page>, opened: u64) -> AnyElement {
    let Some(draft) = app.documents.with_untracked(|state| {
        (state.opened == opened)
            .then(|| state.draft.clone())
            .flatten()
    }) else {
        return view().into_element();
    };
    let form = app.form;
    let mut parts = vec![
        h3(app, draft.title(), None),
        quiet(app, draft.lead()).into_element(),
    ];
    for field in draft.fields() {
        parts.push(input(app, data, *field, opened));
        if *field == Field::Type {
            parts.push(types(app, data));
        }
    }
    if draft.places() {
        parts.push(places(app, data));
    }
    let sending = computed(move || {
        let key = app.documents.with(|state| state.sent.clone())?;
        matches!(app.act_status(&key), Some(ActStatus::Pending)).then_some(())
    });
    let status = dynamic(move || {
        sending.get()?;
        Some(untracked(|| quiet(app, SENDING).into_element()))
    })
    .into_element();
    let submit = draft_submit(&draft);
    parts.push(
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(button(
                app,
                submit,
                ButtonKind::Primary,
                "btn-documents-send",
                move || send(app, data, opened),
            ))
            .child(button(
                app,
                CANCEL,
                ButtonKind::Quiet,
                "btn-documents-cancel",
                move || app.close_documents_form(),
            ))
            .child(status)
            .into_element(),
    );
    view()
        .test_id("documents-form")
        .role(AccessibilityRole::Group)
        .label(draft.title())
        .gap(px(if form == Form::Terminal { 0.0 } else { 10.0 }))
        .when(form != Form::Terminal, |v| {
            v.p(px(12.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(color(Token::Rule))
        })
        .children(parts)
        .into_element()
}

fn draft_submit(draft: &Draft) -> &'static str {
    draft.submit()
}
