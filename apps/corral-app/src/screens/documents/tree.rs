//! Insight › Documents hierarchical explorer rail: search, library counts, expand/collapse
//! controls, vertical indent guides, and folder/document rows. Desktop and phone draw SVG file/
//! folder icons and compact inline fold chevrons (`documents-toggle-<F-n>`); terminal draws pure
//! text indented `Cell` rows.

use std::collections::BTreeSet;

use nsh_core::prelude::*;

use super::{
    EMPTY_HEADING, EMPTY_WORDS, Item, SEARCH_FIELD, SEARCH_LABEL, create_buttons, quiet,
    state_block,
};
use crate::model::documents::{Action, Page, Row};
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::filters::search_field;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::notice::empty;
use crate::ui::kit::rows::list_row;
use crate::ui::kit::text::plain;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color};

/// Width of each tree depth guide step on desktop/phone.
const INDENT_STEP: f32 = 16.0;

pub(super) fn rail_header(app: AppState, data: Memo<Page>) -> AnyElement {
    let form = app.form;
    let search = search_field(
        app,
        SEARCH_FIELD,
        SEARCH_LABEL,
        move || app.documents.with(|state| state.search.clone()),
        move |typed| app.documents_act(Action::Search(typed.to_owned())),
    );
    let summary = computed(move || {
        data.with(|page| {
            (
                page.folder_count,
                page.doc_count,
                page.collapsible.clone(),
                page.searching,
                page.empty,
            )
        })
    });
    let meta = dynamic(move || {
        let (folders, docs, collapsible, searching, empty_tree) = summary.get();
        if empty_tree || form == Form::Terminal {
            return None;
        }
        let all_collapsed = !collapsible.is_empty()
            && app
                .documents
                .with(|state| collapsible.iter().all(|id| state.collapsed.contains(id)));
        let label = format!(
            "{folders} {} · {docs} {}",
            if folders == 1 { "folder" } else { "folders" },
            if docs == 1 { "doc" } else { "docs" }
        );
        let toggle = (!searching && !collapsible.is_empty()).then(|| {
            let next: BTreeSet<String> = if all_collapsed {
                BTreeSet::new()
            } else {
                collapsible.into_iter().collect()
            };
            button(
                app,
                if all_collapsed {
                    "Expand all"
                } else {
                    "Collapse all"
                },
                ButtonKind::Quiet,
                "btn-documents-collapse-all",
                move || app.documents_act(Action::SetCollapsed(next.clone())),
            )
        });
        Some(untracked(|| {
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(quiet(app, label))
                .children(toggle)
                .into_element()
        }))
    });
    view()
        .flex_none()
        .flex_col()
        .gap(px(if form == Form::Terminal { 0.0 } else { 8.0 }))
        .when(form != Form::Terminal, |v| {
            v.px(px(12.0))
                .pt(px(10.0))
                .pb(px(8.0))
                .border_b_1()
                .border_color(color(Token::Rule))
        })
        .when(form == Form::Terminal, |v| v.px(term::cells(1.0)))
        .child(search)
        .child(meta)
        .into_element()
}

/// The folder tree or search results list, plus the status/empty state.
pub(super) fn list(app: AppState, data: Memo<Page>) -> AnyElement {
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
                .flex_col()
                .gap(px(0.0))
                .when(app.form != Form::Terminal, |v| v.py(px(4.0)))
                .children(none.map(|words| {
                    view()
                        .when(app.form == Form::Desktop, |v| v.px(px(8.0)).py(px(8.0)))
                        .when(app.form == Form::Phone, |v| v.px(px(10.0)).py(px(10.0)))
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

fn item_id(item: &Item) -> &str {
    match item {
        Item::Folder(id) | Item::Document(id) => id,
    }
}

pub(super) fn doc_hue(kind: &str) -> Hue {
    match kind {
        "decision" => Hue::Held,
        "guide" => Hue::Ok,
        "design" => Hue::Worker,
        "report" => Hue::Corral,
        _ => Hue::Neutral,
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
    if form == Form::Terminal {
        let indent = "  ".repeat(row.depth);
        let mark = match (&row.item, row.has_children, row.expanded) {
            (Item::Folder(_), true, true) => "▾ ",
            (Item::Folder(_), true, false) => "▸ ",
            (Item::Folder(_), false, _) => "  ",
            (Item::Document(_), _, _) => "• ",
        };
        let kind = quiet(app, format!("[{}]", row.kind))
            .flex_shrink_0()
            .into_element();
        let title = view()
            .flex_1()
            .min_w(px(0.0))
            .child(
                plain(app, format!("{indent}{mark}{}", row.title))
                    .number_of_lines(1u32)
                    .font_weight(if matches!(row.item, Item::Folder(_)) {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    }),
            )
            .into_element();
        return list_row(
            app,
            row.label,
            id,
            selected,
            press,
            vec![
                title,
                kind,
                quiet(app, row.words).flex_shrink_0().into_element(),
            ],
        );
    }

    let phone = form == Form::Phone;
    let is_folder = matches!(row.item, Item::Folder(_));
    let fold_w = if phone { 26.0 } else { 18.0 };
    let row_h = if phone { 40.0 } else { 26.0 };
    let selected_now = selected();

    let bar_selected = {
        let item = row.item.clone();
        move || {
            app.documents.with(|state| {
                state.at.as_ref() == Some(&item) || state.cursor.as_ref() == Some(&item)
            })
        }
    };
    let active_bar = view()
        .w(px(2.0))
        .flex_none()
        .self_stretch()
        .style_when(bar_selected, |s| s.bg(color(Token::AccentInk)));

    let folder_toggle_id = match &row.item {
        Item::Folder(fid) if row.has_children => Some(fid.clone()),
        _ => None,
    };
    let fold = match folder_toggle_id {
        Some(fid) => {
            let expanded = row.expanded;
            let verb = if expanded { "Collapse" } else { "Expand" };
            view()
                .test_id(&format!("documents-toggle-{fid}"))
                .accessible(true)
                .role(AccessibilityRole::Button)
                .label(format!("{verb} {}", row.title))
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
                .on_press(move || app.documents_act(Action::Toggle(fid.clone())))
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
        }
        None => view().w(px(fold_w)).flex_none().into_element(),
    };

    let guides = view()
        .flex_row()
        .self_stretch()
        .flex_none()
        .children((0..row.depth).map(|_| {
            view()
                .w(px(INDENT_STEP))
                .self_stretch()
                .pl(px(7.0))
                .child(view().w(px(1.0)).flex_1().bg(color(Token::Rule)))
                .into_element()
        }));

    let glyph = if is_folder {
        icon(
            if row.has_children && row.expanded {
                Icon::FolderOpen
            } else {
                Icon::Project
            },
            15.0,
            if selected_now || (row.has_children && row.expanded) {
                color(Token::AccentInk)
            } else {
                color(Token::Ink2)
            },
        )
    } else {
        icon(Icon::Files, 14.0, hue_ink(doc_hue(&row.kind)))
    };

    let trailing = if is_folder {
        text(row.count.to_string())
            .font_family(FONT_MONO)
            .text_size(px(11.0))
            .tabular_nums()
            .text_color(color(Token::Ink3))
            .flex_shrink_0()
            .into_element()
    } else {
        text(row.kind.clone())
            .font_family(FONT_TEXT)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hue_ink(doc_hue(&row.kind)))
            .flex_shrink_0()
            .into_element()
    };

    let title = text(row.title.clone())
        .font_family(FONT_TEXT)
        .text_size(px(if phone { 14.0 } else { 13.0 }))
        .font_weight(if is_folder {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(color(Token::Ink))
        .number_of_lines(1u32);

    let sub =
        (row.words.contains("in Documents") || (!is_folder && !row.words.is_empty())).then(|| {
            text(row.words.clone())
                .font_family(FONT_TEXT)
                .text_size(px(11.5))
                .text_color(color(Token::Ink3))
                .number_of_lines(1u32)
                .into_element()
        });

    let body = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(1.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(view().flex_none().child(glyph))
                .child(view().flex_1().min_w(px(0.0)).child(title))
                .child(trailing),
        )
        .children(sub);

    let clickable = view()
        .test_id(&id)
        .accessible(true)
        .role(AccessibilityRole::Button)
        .label(row.label)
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
        .py(px(if phone { 6.0 } else { 3.0 }))
        .justify_center()
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_color(color(Token::Focus))
                .outline_offset(px(-2.0))
        })
        .on_press(press)
        .child(body);

    view()
        .flex_row()
        .items_center()
        .min_h(px(row_h))
        .rounded(px(0.0))
        .style_when(selected, |s| s.bg(color(Token::Sel)))
        .hover(|s| s.bg(color(Token::Surface2)))
        .child(active_bar)
        .child(view().w(px(8.0)).flex_none())
        .child(guides)
        .child(fold)
        .child(clickable)
        .into_element()
}
