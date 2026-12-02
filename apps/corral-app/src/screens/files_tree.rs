//! VS Code-style explorer tree rows for `Insight › Files` (`files_browse`), with continuous
//! vertical indent guides, SVG chevrons & open/closed folder icons, inline expand/collapse on
//! clicking any folder row, and pure-text indented rows on Terminal.

use nsh_core::prelude::*;

use crate::model::files::Version;
use crate::model::files::browse::{Action, HINT, Page, Row, RowKind};
use crate::model::{Form, Hue};
use crate::screens::files_browse::{Tree, quiet};
use crate::screens::files_code;
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::rows::list_row;
use crate::ui::kit::text::plain;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color};

/// Width of each tree depth guide step on desktop/phone.
const INDENT_STEP: f32 = 16.0;

/// Repository, branch/ref pills, and pinned version status bar. On Desktop (`full_width = true`)
/// renders as a sleek horizontal bar spanning the split workbench; on Phone/Folder stacks compactly.
pub(super) fn context_bar(
    app: AppState,
    tree: Tree,
    data: Memo<Page>,
    full_width: bool,
) -> AnyElement {
    let facts = computed(move || {
        let current_version = tree.state(app).version;
        data.with(|page| {
            (
                page.project.clone().unwrap_or_default(),
                page.version.clone(),
                page.live,
                page.version_hint.clone(),
                page.versions.clone(),
                page.projects.clone(),
                current_version,
            )
        })
    });
    dynamic(move || {
        let (project, label, live, hint, versions, projects, current_version) = facts.get();
        untracked(|| {
            if app.form == Form::Terminal {
                return terminal_context(
                    app,
                    tree,
                    &TerminalContext {
                        project: &project,
                        label: &label,
                        live,
                        hint: &hint,
                        versions,
                        projects,
                    },
                );
            }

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
            let status = view()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .child(pinned)
                .child(kind);

            let project_group = (tree == Tree::Page && projects.len() > 1).then(|| {
                view()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon(Icon::Project, 13.0, color(Token::Ink3)))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(2.0))
                            .p(px(2.0))
                            .rounded(px(6.0))
                            .bg(color(Token::BgSunk))
                            .border_1()
                            .border_color(color(Token::Rule))
                            .children(projects.into_iter().map(|id| {
                                if id == project {
                                    view()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(color(Token::Surface))
                                        .child(
                                            text(id)
                                                .font_family(FONT_TEXT)
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color(Token::Ink)),
                                        )
                                        .into_element()
                                } else {
                                    let pick = id.clone();
                                    view()
                                        .test_id(&format!("files-project-{id}"))
                                        .accessible(true)
                                        .role(AccessibilityRole::Button)
                                        .label(format!("Switch to {id}"))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .hover(|s| s.bg(color(Token::Surface2)))
                                        .focus_visible(|s| {
                                            s.outline(px(1.5))
                                                .outline_color(color(Token::Focus))
                                                .outline_offset(px(-1.0))
                                        })
                                        .on_press(move || {
                                            app.files_act(Action::Follow(pick.clone()))
                                        })
                                        .child(
                                            text(id)
                                                .font_family(FONT_TEXT)
                                                .text_size(px(12.0))
                                                .text_color(color(Token::Ink2)),
                                        )
                                        .into_element()
                                }
                            })),
                    )
                    .into_element()
            });

            let ref_strip = (tree == Tree::Page && !versions.is_empty()).then(|| {
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .child(icon(Icon::History, 13.0, color(Token::Ink3)))
                    .children(versions.into_iter().map(|(name, version)| {
                        let active = current_version == version || label == name;
                        let target_version = version.clone();
                        view()
                            .test_id(&format!("files-at-{name}"))
                            .accessible(true)
                            .role(AccessibilityRole::Button)
                            .label(format!("Switch to {name}"))
                            .cursor_pointer()
                            .min_h(px(22.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .border_1()
                            .border_color(if active {
                                color(Token::Rule2)
                            } else {
                                color(Token::Rule)
                            })
                            .bg(if active {
                                color(Token::Sel)
                            } else {
                                color(Token::BgSunk)
                            })
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(color(Token::Surface2)))
                            .focus_visible(|s| {
                                s.outline(px(1.5))
                                    .outline_color(color(Token::Focus))
                                    .outline_offset(px(-1.0))
                            })
                            .on_press(move || {
                                app.files_act(Action::Version(target_version.clone()))
                            })
                            .child(
                                text(name)
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        color(Token::Ink)
                                    } else {
                                        color(Token::Ink2)
                                    })
                                    .number_of_lines(1u32),
                            )
                            .into_element()
                    }))
                    .into_element()
            });

            if full_width {
                let divider = (project_group.is_some() && ref_strip.is_some()).then(|| {
                    view()
                        .w(px(1.0))
                        .h(px(16.0))
                        .flex_none()
                        .bg(color(Token::Rule))
                        .into_element()
                });
                let left = view()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .children(project_group)
                    .children(divider)
                    .children(ref_strip);
                return view()
                    .flex_none()
                    .bg(color(Token::Surface))
                    .border_b_1()
                    .border_color(color(Token::Rule))
                    .px(px(16.0))
                    .py(px(6.0))
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(left)
                    .child(status)
                    .into_element();
            }

            view()
                .flex_col()
                .gap(px(6.0))
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(status)
                        .children(project_group),
                )
                .children(ref_strip)
                .into_element()
        })
    })
    .into_element()
}

struct TerminalContext<'a> {
    project: &'a str,
    label: &'a str,
    live: bool,
    hint: &'a str,
    versions: Vec<(String, Version)>,
    projects: Vec<String>,
}

fn terminal_context(app: AppState, tree: Tree, ctx: &TerminalContext<'_>) -> AnyElement {
    let pinned = view()
        .test_id("files-version")
        .child(chip(
            app,
            format!("{} · {}", ctx.project, ctx.label),
            if ctx.live { Hue::Held } else { Hue::Corral },
        ))
        .into_element();
    let kind = if ctx.live {
        view()
            .test_id("files-live")
            .child(chip(app, "Live", Hue::Held))
            .into_element()
    } else {
        chip(app, "Read only", Hue::Neutral)
    };
    let mut choices: Vec<AnyElement> = Vec::new();
    if tree == Tree::Page {
        choices.extend(ctx.versions.iter().map(|(name, version)| {
            let version = version.clone();
            button(
                app,
                name.clone(),
                ButtonKind::Quiet,
                format!("files-at-{name}"),
                move || app.files_act(Action::Version(version.clone())),
            )
        }));
        if ctx.projects.len() > 1 {
            choices.extend(
                ctx.projects
                    .iter()
                    .filter(|id| id.as_str() != ctx.project)
                    .map(|id| {
                        let pick = id.clone();
                        button(
                            app,
                            id.clone(),
                            ButtonKind::Ghost,
                            format!("files-project-{id}"),
                            move || app.files_act(Action::Follow(pick.clone())),
                        )
                    }),
            );
        }
    }
    view()
        .flex_col()
        .gap(px(0.0))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(term::cells(1.0))
                .child(pinned)
                .child(kind)
                .children(choices),
        )
        .child(quiet(app, ctx.hint.to_owned()).into_element())
        .into_element()
}

pub(super) fn rows(app: AppState, tree: Tree, data: Memo<Page>) -> AnyElement {
    let shown = computed(move || data.with(|page| (page.rows.clone(), page.searching)));
    dynamic(move || {
        let (rows, searching) = shown.get();
        untracked(|| {
            let hint = (tree == Tree::Page && !rows.is_empty() && app.form == Form::Phone)
                .then(|| quiet(app, HINT).into_element());
            view()
                .flex_col()
                .gap(px(0.0))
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
    if row.kind != RowKind::Entry {
        return placeholder_view(app, &row);
    }
    let path = row.path.clone();
    let selected = move || tree.state(app).selected.as_deref() == Some(path.as_str());
    let press = {
        let path = row.path.clone();
        let directory = row.directory;
        move || {
            if directory {
                tree.act(app, Action::Toggle(path.clone()));
            } else if let Some(target) = tree.state_untracked(app).target(&path) {
                tree.open(app, target);
            }
        }
    };
    let label = if row.directory {
        let verb = if row.expanded { "Collapse" } else { "Expand" };
        format!("{verb} {}", row.path)
    } else {
        format!("Preview {}", row.path)
    };
    if form == Form::Terminal {
        return terminal_row(app, tree, &row, searching, label, selected, press);
    }

    let phone = form == Form::Phone;
    let fold_w = if phone { 26.0 } else { 18.0 };
    let row_h = if phone { 40.0 } else { 24.0 };
    let selected_now = selected();

    let bar_selected = {
        let path = row.path.clone();
        move || tree.state(app).selected.as_deref() == Some(path.as_str())
    };
    let active_bar = view()
        .w(px(2.0))
        .flex_none()
        .self_stretch()
        .style_when(bar_selected, |s| s.bg(color(Token::AccentInk)));

    let fold = if row.directory {
        let path = row.path.clone();
        let expanded = row.expanded;
        let verb = if expanded { "Collapse" } else { "Expand" };
        view()
            .test_id(&format!("files-toggle-{}", row.path))
            .accessible(true)
            .role(AccessibilityRole::Button)
            .label(format!("{verb} {}", row.name))
            .cursor_pointer()
            .w(px(fold_w))
            .self_stretch()
            .flex_none()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(color(Token::Surface2)))
            .focus_visible(|s| {
                s.outline(px(1.5))
                    .outline_color(color(Token::Focus))
                    .outline_offset(px(-1.0))
            })
            .on_press(move || tree.act(app, Action::Toggle(path.clone())))
            .child(icon(
                if expanded {
                    Icon::ChevronDown
                } else {
                    Icon::Chevron
                },
                12.0,
                if expanded {
                    color(Token::Ink2)
                } else {
                    color(Token::Ink3)
                },
            ))
            .into_element()
    } else {
        view().w(px(fold_w)).flex_none().into_element()
    };

    let glyph = if row.directory {
        icon(
            if row.expanded {
                Icon::FolderOpen
            } else {
                Icon::Project
            },
            15.0,
            if row.expanded {
                color(Token::AccentInk)
            } else {
                color(Token::Ink2)
            },
        )
    } else {
        icon(Icon::Files, 14.0, color(files_code::icon_token(&row.name)))
    };

    let name = text(row.name.clone())
        .font_family(FONT_TEXT)
        .text_size(px(if phone { 14.0 } else { 13.0 }))
        .font_weight(if row.directory || row.selected {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(color(Token::Ink))
        .number_of_lines(1u32);

    let sub = (searching && !row.folder.is_empty()).then(|| {
        text(row.folder.clone())
            .font_family(FONT_TEXT)
            .text_size(px(11.5))
            .text_color(color(Token::Ink3))
            .number_of_lines(1u32)
            .into_element()
    });

    let clickable = view()
        .test_id(&format!("files-row-{}", row.path))
        .accessible(true)
        .role(AccessibilityRole::Button)
        .label(label)
        .accessibility_state(AccessibilityState {
            selected: selected_now,
            ..AccessibilityState::default()
        })
        .cursor_pointer()
        .flex_1()
        .min_w(px(0.0))
        .self_stretch()
        .pl(px(2.0))
        .pr(px(10.0))
        .justify_center()
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_color(color(Token::Focus))
                .outline_offset(px(-2.0))
        })
        .on_press(press)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(view().flex_none().child(glyph))
                .child(view().flex_1().min_w(px(0.0)).child(name))
                .children(sub),
        );

    view()
        .flex_row()
        .items_center()
        .min_h(px(row_h))
        .rounded(px(0.0))
        .style_when(selected, |s| s.bg(color(Token::Sel)))
        .hover(|s| s.bg(color(Token::Surface2)))
        .child(active_bar)
        .child(view().w(px(8.0)).flex_none())
        .child(indent_guides(row.depth))
        .child(fold)
        .child(clickable)
        .into_element()
}

fn indent_guides(depth: usize) -> AnyElement {
    view()
        .flex_row()
        .self_stretch()
        .flex_none()
        .children((0..depth).map(|_| {
            view()
                .w(px(INDENT_STEP))
                .self_stretch()
                .pl(px(7.0))
                .child(view().w(px(1.0)).flex_1().bg(color(Token::Rule)))
                .into_element()
        }))
        .into_element()
}

fn placeholder_view(app: AppState, row: &Row) -> AnyElement {
    if app.form == Form::Terminal {
        let indent = term::cells(2.0 * (row.depth + 1) as f32);
        return view()
            .pl(indent)
            .child(quiet(app, row.name.clone()).number_of_lines(1u32))
            .into_element();
    }
    let phone = app.form == Form::Phone;
    let fold_w = if phone { 26.0 } else { 18.0 };
    let row_h = if phone { 34.0 } else { 22.0 };
    view()
        .flex_row()
        .items_center()
        .min_h(px(row_h))
        .child(view().w(px(2.0)).flex_none())
        .child(view().w(px(8.0)).flex_none())
        .child(indent_guides(row.depth))
        .child(view().w(px(fold_w)).flex_none())
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .pl(px(2.0))
                .pr(px(10.0))
                .child(
                    text(row.name.clone())
                        .font_family(FONT_TEXT)
                        .text_size(px(12.0))
                        .text_color(color(Token::Ink3))
                        .number_of_lines(1u32),
                ),
        )
        .into_element()
}

fn terminal_row(
    app: AppState,
    tree: Tree,
    row: &Row,
    searching: bool,
    label: String,
    selected: impl Fn() -> bool + Send + Sync + 'static,
    press: impl Fn() + Send + Sync + 'static,
) -> AnyElement {
    let indent = term::cells(2.0 * row.depth as f32);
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
        .child(view().w(term::cells(2.0)).flex_none().children(fold))
        .child(view().flex_1().min_w(px(0.0)).child(line))
        .into_element()
}
