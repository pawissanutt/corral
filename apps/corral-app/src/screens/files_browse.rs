//! Insight › Files: one project's tree at one exact version, without a session. The head names
//! the project and version (`files-version`, `files-live` for a worktree), offers HEAD and the
//! newest branches (`files-at-<label>`) and the other projects (`files-project-<id>`), and,
//! after Open file, the way back to the page it left (`btn-files-return`); at a run's worktree,
//! that session's own Files (`btn-files-session-files`). Under it the search
//! (`field-files-search`), the breadcrumbs (`files-crumb-<n>`) and the rows (`files-row-<path>`,
//! a folder's fold `files-toggle-<path>`). A file opens in the shared preview beside the tree
//! (pushed on the phone, one pane at a time); the preview's Show in folder comes back here at its
//! version. The same tree stands in a preview's place over any other page (`folder`). With no
//! project it asks for one (`files-pick-<project>`).

use nsh_core::prelude::*;

use crate::model::files::FileTarget;
use crate::model::files::browse::{
    self, ASK_HEADING, ASK_WORDS, Action, HINT, LOADING, Page, RESOLVING, Row, SEARCH_FIELD,
    SEARCH_LABEL, State, Status, TITLE,
};
use crate::model::projects::Scope;
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::filters::search_field;
use crate::ui::kit::notice::{empty, loading};
use crate::ui::kit::page::{body, head, measure_fill, measured_head};
use crate::ui::kit::rows::list_row;
use crate::ui::kit::text::plain;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_PAGE, Token, color};

/// Which tree: the Files page's own, or the one in an open file's place over another page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tree {
    Page,
    Folder,
}

impl Tree {
    /// Tracked.
    fn state(self, app: AppState) -> State {
        match self {
            Tree::Page => app.files.page.get(),
            Tree::Folder => app
                .files
                .folder
                .with(|folder| folder.as_ref().map(|(_, state)| state.clone()))
                .unwrap_or_default(),
        }
    }

    fn act(self, app: AppState, action: Action) {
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
    fn open(self, app: AppState, target: FileTarget) {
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
        } else {
            untracked(|| explorer(app, Tree::Page))
        }
    });
    let actions = page_actions(app);
    let top = if app.form == Form::Phone {
        head(app, TITLE, None, vec![actions])
    } else {
        measured_head(app, MEASURE_PAGE, TITLE, None, vec![actions])
    };
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .child(top)
        .child(measure_fill(app, MEASURE_PAGE, content.into_element()))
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

/// Open file's way back to the page it left, and a run's own session Files.
fn page_actions(app: AppState) -> AnyElement {
    let from = computed(move || {
        app.files
            .from
            .with(|from| from.as_ref().map(|(n, _)| n.clone()))
    });
    // A run's worktree keeps the session's own Files one step away, also when Files cannot
    // read it (an older checkout corrald does not pin).
    let classic = computed(move || {
        let (project, version, selected) = app.files.page.with(|state| {
            (
                state.project.clone(),
                state.version.clone(),
                state.selected.clone(),
            )
        });
        let session = app.feed.with(|feed| {
            crate::model::files::preview::classic_of(feed, project.as_deref()?, &version)
        })?;
        Some((session, selected))
    });
    dynamic(move || {
        let from = from.get();
        let classic = classic.get();
        untracked(|| {
            let classic = classic.map(|(session, selected)| {
                button(
                    app,
                    "Open in session Files",
                    ButtonKind::Quiet,
                    "btn-files-session-files",
                    move || app.open_session_files(session.clone(), selected.clone()),
                )
            });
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
                .children(classic)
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
        .child(rows(app, tree, data));
    let rows = match (tree, form) {
        (Tree::Page, Form::Desktop) => scroll().flex_1().child(rows.px(px(16.0))).into_element(),
        (Tree::Page, Form::Terminal) => scroll().flex_1().child(rows).into_element(),
        _ => rows.into_element(),
    };
    let bar = view()
        .flex_none()
        .flex_col()
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(version(app, tree, data))
        .child(search)
        .child(crumbs(app, tree, data));
    let bar = match (tree, form) {
        (Tree::Page, Form::Desktop | Form::Phone) => bar.px(px(16.0)).py(px(8.0)),
        (Tree::Page, Form::Terminal) => bar.px(term::cells(1.0)),
        _ => bar,
    };
    view()
        .flex_1()
        .flex_col()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(bar)
        .child(rows)
        .into_element()
}

fn quiet(app: AppState, words: impl Into<SharedString>) -> Text {
    let words = text(words.into()).text_color(color(Token::Ink3));
    match app.form {
        Form::Terminal => words,
        _ => words.font_family(FONT_TEXT).text_size(px(12.5)),
    }
}

/// The project and exact version read, whether it is live, and the other choices.
fn version(app: AppState, tree: Tree, data: Memo<Page>) -> AnyElement {
    let facts = computed(move || {
        data.with(|page| {
            (
                page.project.clone().unwrap_or_default(),
                page.version.clone(),
                page.live,
                page.version_hint.clone(),
                page.versions.clone(),
                page.projects.clone(),
            )
        })
    });
    dynamic(move || {
        let (project, label, live, hint, versions, projects) = facts.get();
        untracked(|| {
            let pinned = view()
                .test_id("files-version")
                .child(chip(
                    app,
                    format!("{project} · {label}"),
                    if live { Hue::Held } else { Hue::Corral },
                ))
                .into_element();
            let kind = if live {
                view()
                    .test_id("files-live")
                    .child(chip(app, "Live", Hue::Held))
                    .into_element()
            } else {
                chip(app, "Read only", Hue::Neutral)
            };
            let mut choices: Vec<AnyElement> = Vec::new();
            if tree == Tree::Page {
                choices.extend(versions.into_iter().map(|(name, version)| {
                    button(
                        app,
                        name.clone(),
                        ButtonKind::Quiet,
                        format!("files-at-{name}"),
                        move || app.files_act(Action::Version(version.clone())),
                    )
                }));
                if projects.len() > 1 {
                    choices.extend(projects.into_iter().filter(|id| *id != project).map(|id| {
                        let pick = id.clone();
                        button(
                            app,
                            id.clone(),
                            ButtonKind::Ghost,
                            format!("files-project-{id}"),
                            move || app.files_act(Action::Follow(pick.clone())),
                        )
                    }));
                }
            }
            view()
                .flex_col()
                .gap(px(4.0))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(pinned)
                        .child(kind)
                        .children(choices),
                )
                .child(quiet(app, hint).into_element())
                .into_element()
        })
    })
    .into_element()
}

/// The project's root › folder › …, each step but the last opening its folder.
fn crumbs(app: AppState, tree: Tree, data: Memo<Page>) -> AnyElement {
    let crumbs = computed(move || data.with(|page| (page.crumbs.clone(), page.searching)));
    dynamic(move || {
        let (crumbs, searching) = crumbs.get();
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
            view()
                .test_id("files-crumbs")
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

fn rows(app: AppState, tree: Tree, data: Memo<Page>) -> AnyElement {
    let shown = computed(move || data.with(|page| (page.rows.clone(), page.searching)));
    dynamic(move || {
        let (rows, searching) = shown.get();
        untracked(|| {
            let hint = (tree == Tree::Page && !rows.is_empty() && app.form != Form::Phone)
                .then(|| quiet(app, HINT).into_element());
            view()
                .flex_col()
                .children(
                    rows.into_iter()
                        .map(|row| row_view(app, tree, row, searching)),
                )
                .children(hint)
                .into_element()
        })
    })
    .into_element()
}

fn row_view(app: AppState, tree: Tree, row: Row, searching: bool) -> AnyElement {
    let form = app.form;
    let indent = match form {
        Form::Terminal => term::cells(2.0 * row.depth as f32),
        _ => px(16.0 * row.depth as f32),
    };
    let fold = row.directory.then(|| {
        let path = row.path.clone();
        button(
            app,
            if row.expanded { "▾" } else { "▸" },
            ButtonKind::Quiet,
            format!("files-toggle-{}", row.path),
            move || tree.act(app, Action::Toggle(path.clone())),
        )
    });
    let name = plain(
        app,
        if row.directory {
            format!("{}/", row.name)
        } else {
            row.name.clone()
        },
    )
    .number_of_lines(1u32)
    .font_weight(if row.directory {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    })
    .into_element();
    let mut content = vec![name];
    if searching && !row.folder.is_empty() {
        content.push(
            quiet(app, row.folder.clone())
                .number_of_lines(1u32)
                .flex_1()
                .min_w(px(0.0))
                .into_element(),
        );
    }
    let path = row.path.clone();
    let selected = move || tree.state(app).selected.as_deref() == Some(path.as_str());
    let press = {
        let path = row.path.clone();
        let directory = row.directory;
        move || {
            if directory {
                tree.act(app, Action::Open(path.clone()));
            } else if let Some(target) = tree.state_untracked(app).target(&path) {
                tree.open(app, target);
            }
        }
    };
    let label = if row.directory {
        format!("Open folder {}", row.path)
    } else {
        format!("Preview {}", row.path)
    };
    let line = list_row(
        app,
        label,
        format!("files-row-{}", row.path),
        selected,
        press,
        content,
    );
    view()
        .flex_row()
        .items_center()
        .pl(indent)
        .child(
            view()
                .w(match form {
                    Form::Terminal => term::cells(2.0),
                    _ => px(28.0),
                })
                .flex_none()
                .children(fold),
        )
        .child(view().flex_1().min_w(px(0.0)).child(line))
        .into_element()
}

impl Tree {
    fn state_untracked(self, app: AppState) -> State {
        untracked(|| self.state(app))
    }
}
