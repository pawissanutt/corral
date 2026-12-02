//! The desktop and web shell: a top bar across the window, the sidebar (delegated to
//! `desktop_nav`), and the content container that holds the connection banner and the current
//! page, with the Ask pane beside it, and overlays over both. On a touch tablet every shell
//! control reaches the touch target ([`control_height`]).

use std::collections::BTreeSet;

use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;

use crate::model::{Destination, Workspace, dock};
use crate::screens;
use crate::shell::desktop_nav::{NavGroup, peek, sidebar};
use crate::shell::desktop_rail::rail;
use crate::shell::{confirmation, sidebar_collapsed, stale, toast};
use crate::state::AppState;
use crate::ui::ask;
use crate::ui::atoms::{control_height, shell_key_hint};
use crate::ui::health_line::{HealthLayout, health_line};
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::notice;
use crate::ui::palette::palette;
use crate::ui::tokens::{FONT_MONO, RADIUS_SM, Token, color, text_size};

const TOP_BAR_HEIGHT: f32 = 38.0;
const RADIUS_CONTROL: f32 = RADIUS_SM;
const FOCUS_RING: f32 = 2.0;
/// The workspace path gives up its width long before the health line gives up any of its own:
/// flex shrinking is weighted by this factor against the health line's 1.
const PATH_SHRINK: f32 = 1000.0;
/// Narrower than this the path shows a few characters and an ellipsis, which says nothing.
const PATH_MIN_WIDTH: f32 = 56.0;
/// The board shown while corrald is down or this device offline is the last known one: it
/// recedes (the mock's `.is-stale .stalefx`, whose desaturation NSH has no filter for).
const STALE_OPACITY: f32 = 0.78;

pub fn shell(app: AppState) -> AnyElement {
    // Memos so a change elsewhere in the snapshot or the nav state does not rebuild rows.
    let workspace = computed(move || app.snapshot().workspace);
    let collapsed = computed(move || sidebar_collapsed(app));
    let mut initial = BTreeSet::new();
    initial.insert(NavGroup::Code);
    if let Some(group) = NavGroup::of(untracked(|| app.destination())) {
        initial.insert(group);
    }
    let expanded = signal(initial);
    let last_page = signal(Destination::Home);
    effect(move || {
        let dest = app.destination();
        untracked(|| {
            if dest != Destination::Settings {
                last_page.set(dest);
            }
            if let Some(group) = NavGroup::of(dest) {
                expanded.update(|set| {
                    set.insert(group);
                });
            }
        });
    });

    view()
        .flex_1()
        .min_h(px(0.0))
        .bg(color(Token::Shell))
        .child(top_bar(app, workspace, collapsed))
        .child(
            view()
                .flex_1()
                .flex_row()
                .relative()
                .min_h(px(0.0))
                .child(dynamic(move || {
                    if collapsed.get() {
                        untracked(|| rail(app, last_page))
                    } else {
                        untracked(|| sidebar(app, workspace, expanded, last_page))
                    }
                }))
                .child(content(app))
                .child(when(
                    move || collapsed.get() && app.sidebar_peeking(),
                    move || untracked(|| peek(app, workspace, expanded, last_page)),
                )),
        )
        .child(ask::hotkey(app))
        .into_element()
}

fn top_bar(app: AppState, workspace: Memo<Option<Workspace>>, collapsed: Memo<bool>) -> AnyElement {
    view()
        .h(px(control_height(TOP_BAR_HEIGHT)))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .pl(px(8.0))
        .pr(px(10.0))
        .bg(color(Token::Shell))
        .border_b(px(1.0))
        .border_b_color(color(Token::ShellRule))
        .child(
            view()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.0))
                .child(sidebar_toggle(app, collapsed))
                .child(icon(Icon::Brand, 18.0, color(Token::ShellAccent)))
                .child(
                    text("Corral")
                        .text_size(px(text_size(app.form) - 1.0))
                        .font_weight(FontWeight::BOLD)
                        .letter_spacing(px(0.1))
                        .text_color(color(Token::ShellInk)),
                ),
        )
        .child(dynamic(move || {
            workspace.get().map(|ws| workspace_path(app, ws))
        }))
        // Sized from the health line's own width (not from zero) so that, when the bar runs
        // short, the path shrinks first and the health line keeps its room.
        .child(
            view()
                .flex_auto()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(health_line(app, HealthLayout::Bar)),
        )
        .child(bar_pane_toggle(app))
        .into_element()
}

/// The top bar's Side pane control, in the shell's colours: shows or hides the pane (tinted
/// while it shows), with its chord. test_id "side-pane-open-bar".
fn bar_pane_toggle(app: AppState) -> AnyElement {
    let quiet = color(Token::ShellInk2);
    let open = computed(move || app.pane_open());
    let held = computed(move || app.dock_tabs().len());
    let tab_count = dynamic(move || {
        let held = held.get();
        (held > 0).then(|| {
            text(held.to_string())
                .test_id("side-pane-count")
                .text_size(px(text_size(app.form) - 2.0))
                .text_color(quiet)
        })
    })
    .into_element();
    view()
        .h(px(control_height(28.0)))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .rounded(px(RADIUS_CONTROL))
        .cursor_pointer()
        .transition_colors()
        .duration(120.0_f32)
        .bg(move || {
            if open.get() {
                color(Token::ShellSel)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(color(Token::ShellHover)))
        .active(|s| s.bg(color(Token::ShellSel)))
        .focus_visible(focus_ring)
        .role(AccessibilityRole::Button)
        .label(dock::TOGGLE)
        .accessibility_state(move || AccessibilityState {
            expanded: Some(open.get()),
            ..AccessibilityState::default()
        })
        .test_id("side-pane-open-bar")
        .on_press(move || app.toggle_pane())
        .child(icon(Icon::Split, 15.0, quiet))
        .child(
            text(dock::PANE)
                .number_of_lines(1u32)
                .text_size(px(text_size(app.form) - 1.0))
                .text_color(quiet),
        )
        .child(tab_count)
        .child(shell_key_hint(dock::KEY))
        .into_element()
}

/// Shrinks with an ellipsis as the bar runs short, then hides once too narrow to read; it keeps
/// its place, so hiding it never changes the room the health line gets.
fn workspace_path(app: AppState, ws: Workspace) -> AnyElement {
    let cramped = signal(false);
    text(ws.path.into_owned())
        .flex_shrink(PATH_SHRINK)
        .min_w(px(0.0))
        .truncate()
        .font_family(FONT_MONO)
        .text_size(px(text_size(app.form) - 1.5))
        .text_color(color(Token::ShellInk2))
        .on_layout(move |frame: &Bounds<Points>| {
            cramped.set(frame.size.width.0 < PATH_MIN_WIDTH);
        })
        .style_when(move || cramped.get(), |s| s.invisible())
        .into_element()
}

/// Folds or unfolds the sidebar, drawn as a window with its sidebar (a back chevron would read
/// as leaving the page); it says whether the labels are shown. test_id "sidebar-toggle".
pub(crate) fn sidebar_toggle(app: AppState, collapsed: Memo<bool>) -> AnyElement {
    view()
        .size(px(control_height(28.0)))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_CONTROL))
        .cursor_pointer()
        .transition_colors()
        .duration(120.0_f32)
        .hover(|s| s.bg(color(Token::ShellHover)))
        .active(|s| s.bg(color(Token::ShellSel)))
        .focus_visible(focus_ring)
        .role(AccessibilityRole::Button)
        .label("Show or hide sidebar labels")
        .accessibility_state(move || AccessibilityState {
            expanded: Some(!collapsed.get() || app.sidebar_peeking()),
            ..AccessibilityState::default()
        })
        .test_id("sidebar-toggle")
        .on_press(move || app.toggle_sidebar())
        .child(icon(Icon::Sidebar, 16.0, color(Token::ShellInk2)))
        .into_element()
}

/// The connection banner, then the page and Ask; overlays cover both panels.
fn content(app: AppState) -> AnyElement {
    view()
        .flex_1()
        .relative()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .overflow_hidden()
        .bg(color(Token::Bg))
        .on_layout(move |frame: &Bounds<Points>| app.pane.set_room(frame.size.width.0))
        .child(notice::connection(app))
        .child(super::pane::group(
            app,
            view()
                .role(AccessibilityRole::Region)
                .label(move || SharedString::from(app.destination().label()))
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .style_when(move || stale(app), |s| s.opacity(STALE_OPACITY))
                .child(screens::content(app))
                .into_element(),
        ))
        .child(super::pane::overlay(app))
        .child(super::pane::back_to_pane(app))
        .child(palette(app))
        .child(crate::screens::agents::rewind_sheet(app))
        .child(crate::screens::agents::remove_sheet(app))
        .child(crate::screens::proposal::sheet(app))
        .child(crate::screens::agents::start_sheet(app))
        .child(crate::shell::gate(app))
        .child(confirmation(app))
        .child(crate::shell::refusal(app))
        .child(crate::shell::switcher(app))
        .child(crate::ui::kit::more::overlays(app))
        .child(toast(app))
        .into_element()
}

/// The ring of a control on the shell: the shell's own focus colour, which reads on its ground.
pub(super) fn focus_ring(s: StyleRefinement) -> StyleRefinement {
    s.outline(px(FOCUS_RING))
        .outline_color(color(Token::ShellControlFocus))
        .outline_offset(px(1.0))
}
