//! Insight › Documents: one project's owner-curated library of folders and documents. The head
//! offers Refresh, New folder and Publish; under it the search field with the actions on what
//! is open (Rename and Move a folder; Revise, Move and Rename a document) and the breadcrumbs.
//! Then the folder's contents (or what the search finds) beside the open folder or document
//! (`doc.rs`): its source artifact, revisions, links and the shown revision's content. A form
//! (`form.rs`) opens in the detail's place. With All projects in scope the page asks for one.
//! Every word and branch is `model::documents`'.
//!
//! Test ids: "page-title", "btn-documents-refresh", "btn-documents-retry",
//! "btn-documents-new-folder", "btn-documents-publish", "btn-documents-<rename|move>-folder",
//! "btn-documents-<revise|move|rename>", "field-documents-search", "documents",
//! "documents-crumb-<n>", "documents-row-<F-n|D-n>", "documents-empty", "system-pick-<project>",
//! "inspector", plus `doc.rs`'s and `form.rs`'s.

mod doc;
mod form;

use nsh_core::prelude::*;

use crate::model::act::ActStatus;
use crate::model::documents::open::Go;
use crate::model::documents::{
    ASK_HEADING, ASK_WORDS, Action, Crumb, Draft, EMPTY_HEADING, EMPTY_WORDS, FormKind, HINT, Item,
    LOADING, MOVE, NEW_FOLDER, PUBLISH, Page, REFRESH, RENAME, REVISE, Row, SEARCH_FIELD,
    SEARCH_LABEL, STALE, Status, TITLE, UNAVAILABLE_HEADING, page, served_tree, unavailable,
};
use crate::model::list::inspector_width;
use crate::model::projects::Scope;
use crate::model::text::span;
use crate::model::{Form, Hue, Id, Live};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::filters::search_field;
use crate::ui::kit::notice::{empty, loading, notice};
use crate::ui::kit::page::{
    Width, body, columns, context, head, measure_fill, measured_head, pane,
};
use crate::ui::kit::rows::{list_row, list_row_tall};
use crate::ui::kit::text::plain;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_PAGE, Token, color};

/// The least terminal page that keeps the detail beside the list.
const BESIDE_CELLS: f32 = 100.0;
/// A stacked terminal detail's rows.
const STACKED_ROWS: f32 = 14.0;
/// The desktop list's width beside the detail: room for a title and its type.
const LIST_WIDTH: f32 = 360.0;

pub fn screen(app: AppState) -> AnyElement {
    let data = computed(move || {
        let scope = app.project_scope();
        let state = app.documents.get();
        app.feed.with(|feed| page(&state, feed, &scope, app.form))
    });
    keep_loaded(app, data);
    follow_opens(app);
    follow_sent(app, data);
    let asking = computed(move || data.with(|page| page.project.is_none()));
    let content = dynamic(move || {
        if asking.get() {
            untracked(|| picker(app, data))
        } else {
            untracked(|| shown(app, data))
        }
    });
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(page_head(app, data))
        .child(measure_fill(app, MEASURE_PAGE, content.into_element()))
        .into_element()
}

/// Follows the scope's project and keeps its tree read, and the open document with the
/// artifact its shown revision names (its catalog row too, which tells how to draw it).
fn keep_loaded(app: AppState, data: Memo<Page>) {
    let project = computed(move || data.with(|page| page.project.clone()));
    effect(move || {
        if let Some(project) = project.get() {
            untracked(|| app.documents_act(Action::Follow(project)));
        }
    });
    let wanted = computed(move || {
        if !app.daemon() {
            return Vec::new();
        }
        data.with(crate::model::documents::page::reads)
    });
    effect(move || {
        let targets = wanted.get();
        untracked(|| targets.into_iter().for_each(|target| app.load(target)));
    });
    // Opening a document or choosing a revision reads the document again: a held copy may name
    // a source that has left the project since, and the page opens none until corrald answers.
    let opening = computed(move || {
        let revision = app.documents.with(|state| state.revision);
        data.with(|page| {
            page.document
                .as_ref()
                .map(|document| (document.target.clone(), revision))
        })
    });
    effect(move || {
        if let Some((target, _)) = opening.get()
            && app.daemon()
        {
            untracked(|| app.refresh(target));
        }
    });
}

/// Sends the check a pressed source, task or evidence waits for, and opens it once corrald
/// allows it; a refusal says so and opens nothing.
fn follow_opens(app: AppState) {
    let check = computed(move || {
        app.documents
            .with(|state| state.opening.as_ref().map(|opening| opening.target.clone()))
    });
    effect(move || {
        if let Some(target) = check.get() {
            untracked(|| app.load(target));
        }
    });
    let outcome = computed(move || {
        app.feed.with(|feed| {
            app.documents
                .with(|state| crate::model::documents::open::checked(state, feed))
        })
    });
    effect(move || {
        let Some(outcome) = outcome.get() else {
            return;
        };
        untracked(|| {
            app.documents_act(Action::Checked);
            match outcome {
                Ok(Go::Artifact(reference)) => {
                    app.artifacts_act(crate::model::artifacts::Action::Cite {
                        reference,
                        section: None,
                    })
                }
                Ok(Go::Checked(row)) => {
                    app.artifacts_act(crate::model::artifacts::Action::OpenChecked(row))
                }
                Ok(Go::Task(task)) => app.open_live(Live::Task(Id::from(task.as_str()))),
                Err(why) => app.run(vec![crate::model::effect::Effect::Toast(why)]),
            }
        });
    });
}

/// The loaded reads, for Refresh and after an operation corrald applied.
fn refresh_all(app: AppState, data: Memo<Page>) {
    let targets = data.with_untracked(|page| {
        let mut targets: Vec<_> = page.target.clone().into_iter().collect();
        if let Some(document) = &page.document {
            targets.push(document.target.clone());
        }
        targets
    });
    targets.into_iter().for_each(|target| app.refresh(target));
}

/// Settles the open form by its operation's outcome, and opens what a create or a publish made
/// once the refreshed tree shows it. A refusal opens the app's refusal sheet; the form stays.
fn follow_sent(app: AppState, data: Memo<Page>) {
    let outcome = computed(move || {
        let key = app.documents.with(|state| state.sent.clone())?;
        match app.act_status(&key)? {
            ActStatus::Done | ActStatus::Running => Some(true),
            ActStatus::Refused(_) | ActStatus::Failed(_) => Some(false),
            ActStatus::Pending => None,
        }
    });
    effect(move || match outcome.get() {
        Some(true) => untracked(|| {
            app.documents_act(Action::Done);
            refresh_all(app, data);
        }),
        Some(false) => untracked(|| app.documents_act(Action::Unsent)),
        None => {}
    });
    let made = computed(move || {
        let project = app
            .documents
            .with(|state| state.awaiting.as_ref().and(state.project.clone()))?;
        app.feed.with(|feed| {
            let tree = served_tree(feed, &project)?;
            app.documents.with(|state| state.made(tree))
        })
    });
    effect(move || {
        if let Some(item) = made.get() {
            untracked(|| app.documents_act(Action::Made(item)));
        }
    });
}

pub(super) fn quiet(app: AppState, words: impl Into<SharedString>) -> Text {
    let t = text(words.into()).text_color(color(Token::Ink3));
    if app.form == Form::Terminal {
        t
    } else {
        t.font_family(FONT_TEXT).text_size(px(12.0))
    }
}

fn open_form(app: AppState, draft: Draft) {
    app.documents_act(Action::Form(Some(draft)));
}

/// New folder and Publish, into the folder in view.
fn create_buttons(app: AppState, data: Memo<Page>) -> Vec<AnyElement> {
    let here = move || data.with_untracked(|page| page.here.clone());
    vec![
        button(
            app,
            NEW_FOLDER,
            ButtonKind::Ghost,
            "btn-documents-new-folder",
            move || open_form(app, Draft::new(FormKind::NewFolder, here())),
        ),
        button(
            app,
            PUBLISH,
            ButtonKind::Ghost,
            "btn-documents-publish",
            move || open_form(app, Draft::new(FormKind::Publish, here())),
        ),
    ]
}

fn page_head(app: AppState, data: Memo<Page>) -> AnyElement {
    let has_project = computed(move || data.with(|page| page.project.is_some()));
    let actions = dynamic(move || {
        let project = has_project.get();
        Some(untracked(|| {
            let mut buttons = Vec::new();
            if project {
                buttons.push(button(
                    app,
                    REFRESH,
                    ButtonKind::Ghost,
                    "btn-documents-refresh",
                    move || refresh_all(app, data),
                ));
                buttons.extend(create_buttons(app, data));
            }
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .children(buttons)
                .into_element()
        }))
    })
    .into_element();
    if app.form == Form::Phone {
        return head(app, TITLE, None, vec![actions]);
    }
    measured_head(app, MEASURE_PAGE, TITLE, None, vec![actions])
}

/// All projects in scope: the page asks for one, as Insight's other pages do.
fn picker(app: AppState, data: Memo<Page>) -> AnyElement {
    let projects = computed(move || data.with(|page| page.projects.clone()));
    let choices = dynamic(move || {
        let projects = projects.get();
        untracked(|| {
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .children(projects.into_iter().map(|id| {
                    let pick = id.clone();
                    button(
                        app,
                        id.to_string(),
                        ButtonKind::Ghost,
                        format!("system-pick-{id}"),
                        move || app.set_scope(Scope::Project(pick.clone())),
                    )
                }))
                .into_element()
        })
    })
    .into_element();
    body(
        app,
        "documents",
        empty(app, ASK_HEADING, ASK_WORDS, Some(choices)),
    )
}

/// The actions on the open folder or document, each opening its form.
fn context_buttons(app: AppState, data: Memo<Page>) -> AnyElement {
    // Only what the buttons need, so a content read does not rebuild them.
    let open = computed(move || {
        data.with(|page| {
            let folder = page
                .folder
                .as_ref()
                .map(|f| (f.id.clone(), f.name.clone(), f.parent.clone()));
            let document = page.document.as_ref().map(|d| {
                (
                    d.id.clone(),
                    d.current,
                    d.folder.clone(),
                    d.title.clone(),
                    d.doc_type.clone(),
                    d.description.clone().unwrap_or_default(),
                )
            });
            (folder, document)
        })
    });
    dynamic(move || {
        let (folder, document) = open.get();
        untracked(|| {
            let mut buttons = Vec::new();
            if let Some((id, name, parent)) = folder {
                let rename = id.clone();
                buttons.push(button(
                    app,
                    RENAME,
                    ButtonKind::Ghost,
                    "btn-documents-rename-folder",
                    move || {
                        let mut draft = Draft::new(
                            FormKind::RenameFolder {
                                folder: rename.clone(),
                            },
                            None,
                        );
                        draft.name = name.clone();
                        open_form(app, draft)
                    },
                ));
                buttons.push(button(
                    app,
                    MOVE,
                    ButtonKind::Ghost,
                    "btn-documents-move-folder",
                    move || {
                        open_form(
                            app,
                            Draft::new(FormKind::MoveFolder { folder: id.clone() }, parent.clone()),
                        )
                    },
                ));
            }
            if let Some((id, base, place, title, doc_type, description)) = document {
                let revise = id.clone();
                buttons.push(button(
                    app,
                    REVISE,
                    ButtonKind::Ghost,
                    "btn-documents-revise",
                    move || {
                        open_form(
                            app,
                            Draft::new(
                                FormKind::Revise {
                                    document: revise.clone(),
                                    base,
                                },
                                None,
                            ),
                        )
                    },
                ));
                let moved = id.clone();
                buttons.push(button(
                    app,
                    MOVE,
                    ButtonKind::Ghost,
                    "btn-documents-move",
                    move || {
                        open_form(
                            app,
                            Draft::new(
                                FormKind::MoveDocument {
                                    document: moved.clone(),
                                },
                                place.clone(),
                            ),
                        )
                    },
                ));
                buttons.push(button(
                    app,
                    RENAME,
                    ButtonKind::Ghost,
                    "btn-documents-rename",
                    move || {
                        let kind = FormKind::RenameDocument {
                            document: id.clone(),
                            title: title.clone(),
                            doc_type: doc_type.clone(),
                            description: description.clone(),
                        };
                        open_form(app, Draft::new(kind, None))
                    },
                ));
            }
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .children(buttons)
                .into_element()
        })
    })
    .into_element()
}

/// Root › folder › … › document, each step but the last opening its place.
fn crumbs(app: AppState, data: Memo<Page>) -> AnyElement {
    let crumbs = computed(move || data.with(|page| page.crumbs.clone()));
    dynamic(move || {
        let crumbs = crumbs.get();
        untracked(|| {
            let mut steps: Vec<AnyElement> = Vec::new();
            for (n, Crumb { label, to, current }) in crumbs.into_iter().enumerate() {
                if n > 0 {
                    steps.push(quiet(app, "›").into_element());
                }
                let id = format!("documents-crumb-{n}");
                steps.push(if current {
                    plain(app, label)
                        .test_id(&id)
                        .font_weight(FontWeight::SEMIBOLD)
                        .number_of_lines(1u32)
                        .into_element()
                } else {
                    button(app, label, ButtonKind::Quiet, id, move || {
                        app.documents_act(Action::Open(to.clone()))
                    })
                });
            }
            view()
                .test_id("documents-crumbs")
                .role(AccessibilityRole::Group)
                .label("Breadcrumbs")
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .children(steps)
                .into_element()
        })
    })
    .into_element()
}

/// The search field, the actions on what is open, and the breadcrumbs.
fn bar(app: AppState, data: Memo<Page>) -> AnyElement {
    let form = app.form;
    let search = search_field(
        app,
        SEARCH_FIELD,
        SEARCH_LABEL,
        move || app.documents.with(|state| state.search.clone()),
        move |typed| app.documents_act(Action::Search(typed.to_owned())),
    );
    let top = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(search)
        .child(context_buttons(app, data))
        .into_element();
    view()
        .flex_none()
        .flex_col()
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .when(form == Form::Terminal, |v| v.px(term::cells(1.0)))
        .when(form != Form::Terminal, |v| {
            v.px(px(16.0))
                .py(px(8.0))
                .border_b(px(1.0))
                .border_color(color(Token::Rule))
        })
        .child(top)
        .child(crumbs(app, data))
        .into_element()
}

/// Where the tree's read stands, when it is not simply shown.
fn state_block(app: AppState, data: Memo<Page>) -> AnyElement {
    let status = computed(move || {
        data.with(|page| {
            if page.empty && page.status == Some(Status::Ready) {
                return None;
            }
            page.status
                .clone()
                .filter(|status| !(!page.rows.is_empty() && *status == Status::Loading))
        })
    });
    dynamic(move || {
        let status = status.get()?;
        Some(untracked(|| match status {
            Status::Ready => view().into_element(),
            Status::Loading => loading(app, LOADING, &[(0.6, 1.0), (0.45, 1.0), (0.7, 1.0)]),
            Status::Unavailable(why) => {
                let retry = button(
                    app,
                    REFRESH,
                    ButtonKind::Ghost,
                    "btn-documents-retry",
                    move || refresh_all(app, data),
                );
                empty(app, UNAVAILABLE_HEADING, unavailable(&why), Some(retry))
            }
            Status::Stale(why) => {
                notice(app, Hue::Held, &vec![span(format!("{STALE} {why}"))], None)
            }
        }))
    })
    .into_element()
}

fn item_id(item: &Item) -> &str {
    match item {
        Item::Folder(id) | Item::Document(id) => id,
    }
}

fn row_view(app: AppState, row: Row) -> AnyElement {
    let form = app.form;
    let item = row.item.clone();
    let selected = move || {
        app.documents
            .with(|state| state.at.as_ref() == Some(&item) || state.cursor.as_ref() == Some(&item))
    };
    let open = row.item.clone();
    let press = move || app.documents_act(Action::Open(Some(open.clone())));
    let id = format!("documents-row-{}", item_id(&row.item));
    let kind = if form == Form::Terminal {
        quiet(app, format!("[{}]", row.kind))
            .flex_shrink_0()
            .into_element()
    } else {
        let hue = if matches!(row.item, Item::Folder(_)) {
            Hue::Neutral
        } else {
            Hue::Corral
        };
        chip(app, row.kind.clone(), hue)
    };
    let mark = if matches!(row.item, Item::Folder(_)) {
        "▸ "
    } else {
        ""
    };
    let title = plain(app, format!("{mark}{}", row.title))
        .number_of_lines(1u32)
        .font_weight(FontWeight::SEMIBOLD);
    let words = quiet(app, row.words.clone()).number_of_lines(1u32);
    if form == Form::Terminal {
        let title = view().flex_1().min_w(px(0.0)).child(title).into_element();
        return list_row(
            app,
            row.label,
            id,
            selected,
            press,
            vec![title, kind, words.flex_shrink_0().into_element()],
        );
    }
    let first = view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(view().flex_1().min_w(px(0.0)).child(title))
        .child(kind)
        .into_element();
    let lines = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(first)
        .children((!row.words.is_empty()).then(|| words.into_element()))
        .into_element();
    list_row_tall(app, row.label, id, selected, press, vec![lines])
}

/// The folder's contents or what the search finds; for an empty library, how to start.
fn list(app: AppState, data: Memo<Page>) -> AnyElement {
    let rows =
        computed(move || data.with(|page| (page.rows.clone(), page.none.clone(), page.empty)));
    let shown = dynamic(move || {
        let (rows, none, empty_tree) = rows.get();
        untracked(|| {
            if empty_tree {
                let starts = view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(8.0))
                    .children(create_buttons(app, data))
                    .into_element();
                return view()
                    .test_id("documents-empty")
                    .child(empty(app, EMPTY_HEADING, EMPTY_WORDS, Some(starts)))
                    .into_element();
            }
            view()
                .test_id("documents-rows")
                .children(none.map(|words| {
                    view()
                        .when(app.form == Form::Desktop, |v| v.px(px(16.0)).py(px(8.0)))
                        .when(app.form == Form::Phone, |v| v.px(px(18.0)).py(px(10.0)))
                        .when(app.form == Form::Terminal, |v| v.pl(term::cells(1.0)))
                        .child(quiet(app, words))
                        .into_element()
                }))
                .children(rows.into_iter().map(|row| row_view(app, row)))
                .into_element()
        })
    })
    .into_element();
    view()
        .flex_col()
        .min_w(px(0.0))
        .child(state_block(app, data))
        .child(shown)
        .into_element()
}

/// The open form, else the open document or folder, else a hint.
fn detail(app: AppState, data: Memo<Page>) -> AnyElement {
    // A form is rebuilt for every draft opened, not only when the first one opens: another
    // action pressed while a form shows must show (and send) its own fields.
    let which = computed(move || {
        let drafting = app
            .documents
            .with(|state| state.draft.is_some().then_some(state.opened));
        data.with(|page| match drafting {
            Some(opened) => (1, opened),
            None if page.document.is_some() => (2, 0),
            None if page.folder.is_some() => (3, 0),
            None => (0, 0),
        })
    });
    dynamic(move || {
        let (which, opened) = which.get();
        untracked(|| match which {
            1 => form::form(app, data, opened),
            2 => doc::document(app, data),
            3 => doc::folder(app, data),
            _ => quiet(app, HINT).into_element(),
        })
    })
    .into_element()
}

fn shown(app: AppState, data: Memo<Page>) -> AnyElement {
    let form = app.form;
    let page = match form {
        Form::Phone => phone(app, data),
        Form::Desktop => columns(
            app,
            vec![
                (
                    Width::Fixed(LIST_WIDTH),
                    pane(app, "documents", list(app, data)),
                ),
                (Width::Fill, context(app, "inspector", detail(app, data))),
            ],
            1,
        ),
        Form::Terminal => terminal(app, data),
    };
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(bar(app, data))
        .when(form == Form::Terminal, |v| v.child(term::hrule()))
        .child(page)
        .into_element()
}

/// The phone stacks: an open document or a form fills the page, the breadcrumbs above leading
/// back; otherwise the folder's own facts over its contents.
fn phone(app: AppState, data: Memo<Page>) -> AnyElement {
    let focused = computed(move || {
        app.documents.with(|state| state.draft.is_some())
            || data.with(|page| page.document.is_some())
    });
    let content = dynamic(move || {
        let focused = focused.get();
        untracked(|| {
            if focused {
                context(app, "inspector", detail(app, data))
            } else {
                view()
                    .child(context(app, "inspector", detail(app, data)))
                    .child(list(app, data))
                    .into_element()
            }
        })
    })
    .into_element();
    pane(app, "documents", content)
}

/// A wide terminal keeps the detail beside the list; a narrow one puts it under the list.
fn terminal(app: AppState, data: Memo<Page>) -> AnyElement {
    let room = untracked(|| term::page_columns(app));
    if room >= BESIDE_CELLS {
        let side = inspector_width(room, true) * 1.6;
        return columns(
            app,
            vec![
                (Width::Fill, body(app, "documents", list(app, data))),
                (
                    Width::Fixed(side * 12.0),
                    context(app, "inspector", detail(app, data)),
                ),
            ],
            0,
        );
    }
    view()
        .flex_1()
        .flex_col()
        .min_h(px(0.0))
        .child(body(app, "documents", list(app, data)))
        .child(term::hrule())
        .child(
            scroll()
                .test_id("inspector")
                .h(term::rows(STACKED_ROWS))
                .child(view().px(term::cells(1.0)).child(detail(app, data))),
        )
        .into_element()
}
