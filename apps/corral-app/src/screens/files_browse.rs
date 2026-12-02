//! Insight › Files: one project's tree at one exact version, without a session. The head names
//! the project and version (`files-version`, `files-live` for a worktree), offers HEAD and the
//! newest branches (`files-at-<label>`) and the other projects (`files-project-<id>`), and,
//! after Open file, the way back to the page it left (`btn-files-return`). Under it the search
//! (`field-files-search`), the breadcrumbs (`files-crumb-<n>`) and the rows (`files-row-<path>`,
//! a folder's fold `files-toggle-<path>`). A file opens in the shared preview beside the tree
//! (pushed on the phone, one pane at a time); the preview's Show in folder comes back here at its
//! version. The same tree stands in a preview's place over any other page (`folder`). With no
//! project it asks for one (`files-pick-<project>`).

use nsh_core::prelude::*;

use crate::model::files::FileTarget;
use crate::model::files::browse::{
    self, ASK_HEADING, ASK_WORDS, Action, HINT, LOADING, Page, RESOLVING, SEARCH_FIELD,
    SEARCH_LABEL, State, Status, TITLE,
};
use crate::model::projects::Scope;
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::filters::search_field;
use crate::ui::kit::notice::{empty, loading};
use crate::ui::kit::page::{body, head, measure_fill, measured_head};
use crate::ui::kit::text::plain;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_PAGE, Token, color};

/// Left explorer rail width on Desktop `Insight › Files`.
const TREE_RAIL_WIDTH: f32 = 310.0;

/// Which tree: the Files page's own, or the one in an open file's place over another page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tree {
    Page,
    Folder,
}

impl Tree {
    /// Tracked.
    pub(super) fn state(self, app: AppState) -> State {
        match self {
            Tree::Page => app.files.page.get(),
            Tree::Folder => app
                .files
                .folder
                .with(|folder| folder.as_ref().map(|(_, state)| state.clone()))
                .unwrap_or_default(),
        }
    }

    pub(super) fn state_untracked(self, app: AppState) -> State {
        untracked(|| self.state(app))
    }

    pub(super) fn act(self, app: AppState, action: Action) {
        match self {
            Tree::Page => app.files_act(action),
            Tree::Folder => app.files.folder.update(|folder| {
                if let Some((_, state)) = folder {
                    state.act(action);
                }
            }),
        }
    }

    /// Opens a file in the shared preview: beside the Files page, or in the folder's place.
    pub(super) fn open(self, app: AppState, target: FileTarget) {
        if self == Tree::Page {
            app.files_act(Action::Select(Some(target.path.clone())));
        }
        app.open_file(target);
    }
}

pub fn screen(app: AppState) -> AnyElement {
    follow_scope(app);
    let asking = computed(move || app.files.page.with(|state| state.project.is_none()));
    let content = dynamic(move || {
        if asking.get() {
            untracked(|| picker(app))
        } else if app.form == Form::Desktop {
            untracked(|| split_workbench(app))
        } else {
            untracked(|| explorer(app, Tree::Page))
        }
    });
    let actions = page_actions(app);
    let top = if app.form == Form::Phone || app.form == Form::Desktop {
        head(app, TITLE, None, vec![actions])
    } else {
        measured_head(app, MEASURE_PAGE, TITLE, None, vec![actions])
    };
    let body = if app.form == Form::Desktop {
        view()
            .flex_1()
            .flex_col()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .child(content)
            .into_element()
    } else {
        measure_fill(app, MEASURE_PAGE, content.into_element())
    };
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(top)
        .child(body)
        .into_element()
}

/// Desktop split-pane workbench: full-width repository/ref context bar over a `BgSunk` explorer
/// rail and a `Bg` code/file review pane.
fn split_workbench(app: AppState) -> AnyElement {
    keep(app, Tree::Page);
    let data = computed(move || {
        let state = Tree::Page.state(app);
        app.feed.with(|feed| browse::page(&state, feed))
    });
    let opened = computed(move || app.nav.with(|nav| nav.file().cloned()));
    let review = dynamic(move || {
        let target = opened.get();
        untracked(move || match target {
            Some(target) => super::files::embedded(app, target),
            None => review_empty(app),
        })
    });
    let rail = view()
        .w(px(TREE_RAIL_WIDTH))
        .flex_none()
        .min_h(px(0.0))
        .flex_col()
        .bg(color(Token::BgSunk))
        .border_r_1()
        .border_color(color(Token::Rule))
        .child(explorer_body(app, Tree::Page, data, false));
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(super::files_tree::context_bar(app, Tree::Page, data, true))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_row()
                .child(rail)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex_col()
                        .bg(color(Token::Bg))
                        .child(review),
                ),
        )
        .into_element()
}

fn review_empty(app: AppState) -> AnyElement {
    let facts = computed(move || {
        app.files.page.with(|state| {
            (
                state.project.clone().unwrap_or_default(),
                state.version.label(),
            )
        })
    });
    let subtitle = dynamic(move || {
        let (project, version) = facts.get();
        if project.is_empty() {
            return None;
        }
        Some(untracked(|| {
            chip(app, format!("{project} · {version}"), Hue::Corral)
        }))
    });
    view()
        .test_id("files-review-empty")
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(28.0))
        .child(
            view()
                .max_w(px(460.0))
                .p(px(24.0))
                .gap(px(10.0))
                .items_start()
                .rounded(px(10.0))
                .border_1()
                .border_color(color(Token::Rule))
                .bg(color(Token::Surface))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(icon(Icon::Files, 22.0, color(Token::AccentInk)))
                        .child(
                            text("Select a file to review")
                                .font_family(FONT_TEXT)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(color(Token::Ink)),
                        ),
                )
                .child(subtitle)
                .child(quiet(app, HINT)),
        )
        .into_element()
}

/// The tree in an open file's place (Show in folder over another page): its title, the way
/// back to the file and Close over the same tree as the Files page.
pub fn folder(app: AppState, beside: bool) -> AnyElement {
    let title = text("Folder")
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink));
    let title = match app.form {
        Form::Terminal => title,
        _ => title.font_family(FONT_TEXT).text_size(px(15.0)),
    };
    let mut buttons = vec![button(
        app,
        "Show file",
        ButtonKind::Quiet,
        "btn-file-show-preview",
        move || app.show_file_again(),
    )];
    if beside {
        buttons.push(button(
            app,
            if app.form == Form::Terminal {
                "×"
            } else {
                "Close"
            },
            ButtonKind::Quiet,
            "btn-file-close",
            move || {
                app.close_file();
            },
        ));
    }
    let top = view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(view().flex_1().child(title))
        .children(buttons);
    let column = view()
        .test_id("file-folder")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 8.0 }));
    let column = match app.form {
        Form::Phone => column.px(px(16.0)).py(px(8.0)),
        Form::Desktop => column.p(px(14.0)),
        Form::Terminal => column.px(term::cells(1.0)),
    };
    let tree = explorer(app, Tree::Folder);
    // The phone's shell scrolls the page; beside a page the tree scrolls on its own.
    let tree = match app.form {
        Form::Phone => tree,
        _ => scroll().flex_1().child(tree).into_element(),
    };
    column.child(top).child(tree).into_element()
}

/// Follows the scope switcher: a project chosen there since Files last followed one is the
/// one browsed, old results going with the old project. A saved scope that only settles once
/// the projects arrive is no switch, so an address's project stays. With no project, the page
/// starts at the scoped one.
fn follow_scope(app: AppState) {
    let scoped = computed(move || match app.project_scope() {
        Scope::Project(id) => Some(id.to_string()),
        Scope::All => None,
    });
    effect(move || {
        let switches = app.files.switched.get();
        let project = scoped.get();
        untracked(|| {
            let switched = app.files.followed.get() != switches;
            app.files.followed.set(switches);
            let none = app.files.page.with(|state| state.project.is_none());
            if let Some(project) = project
                && (none || switched)
            {
                app.files_act(Action::Follow(project));
            }
        });
    });
    // Leaving Files forgets the page Open file left: a later visit has its own way back.
    cleanup(move || {
        if app
            .nav
            .with_untracked(|nav| nav.destination != crate::model::Destination::Files)
        {
            app.files.from.set(None);
        }
    });
}

/// Open file's way back to the page it left.
fn page_actions(app: AppState) -> AnyElement {
    let from = computed(move || {
        app.files
            .from
            .with(|from| from.as_ref().map(|(n, _)| n.clone()))
    });
    dynamic(move || {
        let from = from.get();
        untracked(|| {
            let back = from.map(|name| {
                button(
                    app,
                    format!("Back to {name}"),
                    ButtonKind::Ghost,
                    "btn-files-return",
                    move || app.return_from_files(),
                )
            });
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .children(back)
                .into_element()
        })
    })
    .into_element()
}

fn picker(app: AppState) -> AnyElement {
    let projects = computed(move || {
        app.feed.with(|feed| {
            crate::model::projects::known_projects(feed)
                .into_iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
        })
    });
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
                        id.clone(),
                        ButtonKind::Ghost,
                        format!("files-pick-{id}"),
                        move || app.files_act(Action::Follow(pick.clone())),
                    )
                }))
                .into_element()
        })
    })
    .into_element();
    body(
        app,
        "files",
        empty(app, ASK_HEADING, ASK_WORDS, Some(choices)),
    )
}

/// Keeps the tree's reads loaded while it shows (read again if evicted), resolves a selection
/// afresh, and pins the tree to the exact version it resolved to.
fn keep(app: AppState, tree: Tree) {
    let missing = computed(move || {
        let state = tree.state(app);
        let reads = browse::reads(&state);
        app.feed.with(|feed| {
            reads
                .into_iter()
                .filter(|read| {
                    feed.detail(read)
                        .is_none_or(|cache| cache.stale || cache.error.is_some())
                })
                .collect::<Vec<_>>()
        })
    });
    effect(move || {
        let reads = missing.get();
        untracked(|| reads.into_iter().for_each(|read| app.load(read)));
    });
    // A live worktree's files move: the tree reads them again each time it is shown.
    untracked(|| {
        let state = tree.state(app);
        if matches!(state.version, crate::model::files::Version::Live { .. }) {
            browse::reads(&state)
                .into_iter()
                .for_each(|read| app.refresh(read));
        }
    });
    // A selection names a moving ref: resolve it again whenever the tree comes to it, and pin
    // only to the answer to that read, never to one cached from before or sent earlier.
    let resolve = computed(move || browse::resolve_read(&tree.state(app)));
    let visit = stored(Visit::Fresh);
    effect(move || {
        let Some(read) = resolve.get() else {
            return;
        };
        untracked(|| {
            let cache = app
                .feed
                .with(|feed| feed.detail(&read).map(|cache| cache.loading));
            visit.replace(match cache {
                _ if app.data.get() == crate::model::DataState::Fixture => Visit::Fresh,
                None => Visit::Fresh,
                Some(true) => Visit::Superseded,
                Some(false) => Visit::Asked,
            });
            if visit.get() != Visit::Superseded {
                app.refresh(read);
            }
        });
    });
    let settled = computed(move || {
        let read = resolve.get()?;
        app.feed
            .with(|feed| feed.detail(&read).map(|cache| cache.loading))
    });
    effect(move || {
        let loading = settled.get() == Some(true);
        match visit.get() {
            Visit::Superseded if !loading => {
                visit.replace(Visit::Asked);
                if let Some(read) = resolve.get_untracked() {
                    untracked(|| app.refresh(read));
                }
            }
            Visit::Asked if loading => {
                visit.replace(Visit::Fresh);
            }
            Visit::Fresh if settled.get().is_some() && !loading => untracked(|| {
                let state = tree.state(app);
                let to = app.feed.with(|feed| browse::resolved(feed, &state));
                if let (Some(project), Some(to)) = (state.project.clone(), to) {
                    tree.act(
                        app,
                        Action::Pin {
                            project,
                            from: state.version,
                            to,
                        },
                    );
                }
            }),
            _ => {}
        }
    });
}

/// Where this visit's own resolution of a moving ref stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    /// A read sent before this visit is still out: once it settles, ask again.
    Superseded,
    /// This visit asked; its read has not been seen going out yet.
    Asked,
    /// This visit's read went out: what settles now is its answer.
    Fresh,
}

/// The shared tree: version and project, search, breadcrumbs and rows.
pub fn explorer(app: AppState, tree: Tree) -> AnyElement {
    keep(app, tree);
    let data = computed(move || {
        let state = tree.state(app);
        app.feed.with(|feed| browse::page(&state, feed))
    });
    explorer_body(app, tree, data, true)
}

fn explorer_body(app: AppState, tree: Tree, data: Memo<Page>, include_context: bool) -> AnyElement {
    let search = search_field(
        app,
        SEARCH_FIELD,
        SEARCH_LABEL,
        move || tree.state(app).search,
        move |typed| tree.act(app, Action::Search(typed.to_owned())),
    );
    let form = app.form;
    let rows = view()
        .test_id(match tree {
            Tree::Page => "files",
            Tree::Folder => "file-folder-rows",
        })
        .flex_col()
        .child(status(app, data))
        .child(super::files_tree::rows(app, tree, data));
    let rows = match (tree, form) {
        (Tree::Page, Form::Desktop) => scroll()
            .flex_1()
            .min_h(px(0.0))
            .child(rows.py(px(4.0)))
            .into_element(),
        (Tree::Page, Form::Terminal) => scroll().flex_1().child(rows).into_element(),
        _ => rows.into_element(),
    };
    let bar = view()
        .flex_none()
        .flex_col()
        .gap(px(if form == Form::Terminal { 0.0 } else { 8.0 }))
        .children(include_context.then(|| super::files_tree::context_bar(app, tree, data, false)))
        .child(search)
        .child(crumbs(app, tree, data));
    let bar = match (tree, form) {
        (Tree::Page, Form::Desktop) => bar
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(8.0))
            .border_b_1()
            .border_color(color(Token::Rule)),
        (Tree::Page, Form::Phone) => bar.px(px(16.0)).py(px(8.0)),
        (Tree::Page, Form::Terminal) => bar.px(term::cells(1.0)),
        _ => bar,
    };
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .gap(px(
            if form == Form::Terminal || (tree == Tree::Page && form == Form::Desktop) {
                0.0
            } else {
                6.0
            },
        ))
        .child(bar)
        .child(rows)
        .into_element()
}

pub(super) fn quiet(app: AppState, words: impl Into<SharedString>) -> Text {
    let words = text(words.into()).text_color(color(Token::Ink3));
    match app.form {
        Form::Terminal => words,
        _ => words.font_family(FONT_TEXT).text_size(px(12.5)),
    }
}

/// The project's root › folder › …, each step but the last opening its folder, plus a
/// one-click Collapse all action on desktop/phone while folders are expanded.
fn crumbs(app: AppState, tree: Tree, data: Memo<Page>) -> AnyElement {
    let crumbs = computed(move || {
        data.with(|page| (page.crumbs.clone(), page.searching, page.expanded_count))
    });
    dynamic(move || {
        let (crumbs, searching, expanded_count) = crumbs.get();
        untracked(|| {
            let mut steps: Vec<AnyElement> = Vec::new();
            for (n, crumb) in crumbs.into_iter().enumerate() {
                if n > 0 {
                    steps.push(quiet(app, "/").into_element());
                }
                let id = format!("files-crumb-{n}");
                steps.push(if crumb.current && !searching {
                    plain(app, crumb.label)
                        .test_id(&id)
                        .font_weight(FontWeight::SEMIBOLD)
                        .into_element()
                } else {
                    let folder = crumb.folder.clone();
                    button(app, crumb.label, ButtonKind::Quiet, id, move || {
                        tree.act(app, Action::Open(folder.clone()))
                    })
                });
            }
            let collapse =
                (!searching && expanded_count > 0 && app.form != Form::Terminal).then(|| {
                    button(
                        app,
                        "Collapse all",
                        ButtonKind::Quiet,
                        "btn-files-collapse-all",
                        move || tree.act(app, Action::CollapseAll),
                    )
                });
            let trail = view()
                .test_id("files-crumbs")
                .role(AccessibilityRole::Group)
                .label("Breadcrumbs")
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .children(steps);
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(trail)
                .children(collapse)
                .into_element()
        })
    })
    .into_element()
}

/// Where the reads stand, and what the rows may leave out.
fn status(app: AppState, data: Memo<Page>) -> AnyElement {
    let shown = computed(move || {
        data.with(|page| {
            (
                page.status.clone(),
                page.note.clone(),
                page.rows.is_empty(),
                page.resolving,
            )
        })
    });
    dynamic(move || {
        let (status, note, empty_rows, resolving) = shown.get();
        untracked(|| {
            let block = match status {
                Status::Loading if empty_rows => Some(loading(
                    app,
                    if resolving { RESOLVING } else { LOADING },
                    &[(0.5, 1.0), (0.4, 1.0)],
                )),
                Status::Unavailable(words, retry) => {
                    let again = retry.map(|read| {
                        button(
                            app,
                            "Try again",
                            ButtonKind::Ghost,
                            "btn-files-retry",
                            move || app.refresh(read.clone()),
                        )
                    });
                    Some(
                        view()
                            .test_id("files-unavailable")
                            .flex_col()
                            .items_start()
                            .gap(px(8.0))
                            .child(plain(app, words).into_element())
                            .children(again)
                            .into_element(),
                    )
                }
                _ => None,
            };
            view()
                .flex_col()
                .gap(px(4.0))
                .children(block)
                .children(note.map(|note| {
                    view()
                        .test_id("files-note")
                        .child(quiet(app, note))
                        .into_element()
                }))
                .into_element()
        })
    })
    .into_element()
}
