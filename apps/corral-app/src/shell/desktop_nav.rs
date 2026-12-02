//! Desktop and web sidebar navigation, expandable page groups (`Code & Docs`, `Architecture`,
//! `Monitor`), and Option A dedicated Settings sidebar (`Back to app`, pinned search, 3 Settings
//! groups). The collapsed icon rail lives in `desktop_rail`.

use std::collections::{BTreeSet, HashSet};

use nsh_core::AccessibilityCurrent;
use nsh_core::prelude::*;

use crate::model::agents::switcher::{AGENTS_KEY, AGENTS_LABEL};
use crate::model::commands::area_key;
use crate::model::nav::{PALETTE_HINT, PALETTE_KEY, SIGNS_AS, THIS_DEVICE};
use crate::model::{Area, Destination, SettingsGroup, Workspace};
use crate::screens;
use crate::shell::{area_pages, places};
use crate::state::AppState;
use crate::ui::atoms::{area_spoken, control_height, count, nav_row_icon, shell_key_hint};
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::scope::{ScopeFace, scope_switcher};
use crate::ui::tokens::{
    FONT_MONO, FONT_TEXT, RADIUS_SM, Token, color, row_height_for, scrim, text_size,
};

pub(super) const SIDEBAR_WIDTH: f32 = 208.0;
const RADIUS_CONTROL: f32 = RADIUS_SM;

/// Collapsible sidebar sections that organize repo work, architecture maps, and live telemetry.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum NavGroup {
    Code,
    Architecture,
    Monitor,
}

impl NavGroup {
    pub(super) const ALL: [NavGroup; 3] = [Self::Code, Self::Architecture, Self::Monitor];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Code => "Code & Docs",
            Self::Architecture => "Architecture",
            Self::Monitor => "Monitor",
        }
    }

    pub(super) const fn icon(self) -> Icon {
        match self {
            Self::Code => Icon::Files,
            Self::Architecture => Icon::System,
            Self::Monitor => Icon::Changes,
        }
    }

    pub(super) const fn slug(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Architecture => "architecture",
            Self::Monitor => "monitor",
        }
    }

    pub(super) const fn pages(self) -> [Destination; 4] {
        match self {
            Self::Code => [
                Destination::Files,
                Destination::History,
                Destination::Documents,
                Destination::Artifacts,
            ],
            Self::Architecture => [
                Destination::Structure,
                Destination::Runtime,
                Destination::Data,
                Destination::Lenses,
            ],
            Self::Monitor => [
                Destination::Timeline,
                Destination::Feed,
                Destination::Usage,
                Destination::Host,
            ],
        }
    }

    pub(super) const fn of(destination: Destination) -> Option<NavGroup> {
        match destination {
            Destination::Files
            | Destination::History
            | Destination::Documents
            | Destination::Artifacts => Some(Self::Code),
            Destination::Structure
            | Destination::Runtime
            | Destination::Data
            | Destination::Lenses => Some(Self::Architecture),
            Destination::Timeline | Destination::Feed | Destination::Usage | Destination::Host => {
                Some(Self::Monitor)
            }
            _ => None,
        }
    }
}

/// All workspace destinations currently enabled by the feed's workspace capabilities.
pub(super) fn available_destinations(app: AppState) -> HashSet<Destination> {
    let mut allowed = HashSet::new();
    for area in places(app) {
        let pages = area_pages(app, area);
        if pages.is_empty() {
            match area {
                Area::Home => {
                    allowed.insert(Destination::Home);
                }
                Area::Tasks => {
                    allowed.insert(Destination::Tasks);
                }
                Area::Sessions => {
                    allowed.insert(Destination::Sessions);
                }
                _ => {}
            }
        } else {
            allowed.extend(pages);
        }
    }
    allowed
}

/// The expanded desktop/web sidebar: swaps cleanly into dedicated Settings navigation when
/// Settings is active, otherwise renders Core pages + expandable tree groups + footer utilities.
pub(super) fn sidebar(
    app: AppState,
    workspace: Memo<Option<Workspace>>,
    expanded: Signal<BTreeSet<NavGroup>>,
    last_page: Signal<Destination>,
) -> AnyElement {
    let in_settings = computed(move || app.destination() == Destination::Settings);
    let inner = dynamic(move || {
        if in_settings.get() {
            untracked(|| settings_sidebar(app, workspace, last_page))
        } else {
            untracked(|| main_sidebar(app, workspace, expanded))
        }
    });
    view()
        .role(AccessibilityRole::Navigation)
        .w(px(SIDEBAR_WIDTH))
        .flex_shrink_0()
        .min_h(px(0.0))
        .pt(px(10.0))
        .pb(px(10.0))
        .px(px(8.0))
        .flex_col()
        .bg(color(Token::Shell))
        .border_r(px(1.0))
        .border_r_color(color(Token::ShellRule))
        .child(view().flex_1().min_h(px(0.0)).flex_col().child(inner))
        .into_element()
}

fn main_sidebar(
    app: AppState,
    workspace: Memo<Option<Workspace>>,
    expanded: Signal<BTreeSet<NavGroup>>,
) -> AnyElement {
    let available = computed(move || available_destinations(app));
    let nav_body = dynamic(move || {
        let allowed = available.get();
        let open = expanded.get();
        untracked(move || {
            let mut core = Vec::new();
            if allowed.contains(&Destination::Home) {
                core.push(core_row(app, Destination::Home, Some(Area::Home)));
            }
            if allowed.contains(&Destination::Inbox) {
                core.push(core_row(app, Destination::Inbox, None));
            }
            if allowed.contains(&Destination::Tasks) {
                core.push(core_row(app, Destination::Tasks, Some(Area::Tasks)));
            }
            if allowed.contains(&Destination::Sessions) {
                core.push(core_row(app, Destination::Sessions, Some(Area::Sessions)));
            }
            let groups = NavGroup::ALL.into_iter().filter_map(|group| {
                let pages: Vec<Destination> = group
                    .pages()
                    .into_iter()
                    .filter(|p| allowed.contains(p))
                    .collect();
                (!pages.is_empty())
                    .then(|| nav_group(app, group, pages, open.contains(&group), expanded))
            });
            view()
                .flex_col()
                .gap(px(2.0))
                .children(core)
                .child(view().h(px(6.0)))
                .children(groups)
                .into_element()
        })
    });

    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap(px(4.0))
        .child(
            view()
                .flex_shrink_0()
                .mb(px(2.0))
                .child(scope_switcher(app, ScopeFace::Sidebar)),
        )
        .child(scroll().flex_1().min_h(px(0.0)).child(nav_body))
        .child(footer_utilities(app, true))
        .child(dynamic(move || {
            workspace.get().map(|ws| device_footer(app, ws))
        }))
        .into_element()
}

fn settings_sidebar(
    app: AppState,
    workspace: Memo<Option<Workspace>>,
    last_page: Signal<Destination>,
) -> AnyElement {
    let back = view()
        .h(move || px(control_height(28.0)))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .rounded(px(RADIUS_CONTROL))
        .cursor_pointer()
        .hover(|s| s.bg(color(Token::ShellHover)))
        .active(|s| s.bg(color(Token::ShellSel)))
        .focus_visible(super::desktop::focus_ring)
        .role(AccessibilityRole::Button)
        .label("Back to app")
        .test_id("btn-settings-back")
        .on_press(move || app.go(last_page.get_untracked()))
        .child(icon(Icon::Back, 15.0, color(Token::ShellInk2)))
        .child(
            text("Back to app")
                .font_family(FONT_TEXT)
                .text_size(px(text_size(app.form) - 0.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color(Token::ShellInk)),
        );

    let title = view()
        .test_id("nav-settings")
        .role(AccessibilityRole::Button)
        .label("Settings")
        .accessibility_state(AccessibilityState {
            selected: true,
            current: Some(AccessibilityCurrent::Page),
            ..AccessibilityState::default()
        })
        .cursor_pointer()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .py(px(3.0))
        .rounded(px(RADIUS_CONTROL))
        .hover(|s| s.bg(color(Token::ShellHover)))
        .focus_visible(super::desktop::focus_ring)
        .on_press(move || app.go_area(Area::Settings))
        .child(icon(Icon::Settings, 14.0, color(Token::ShellAccent)))
        .child(
            text("Settings")
                .font_family(FONT_TEXT)
                .text_size(px(text_size(app.form) - 1.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(Token::ShellInk2)),
        );

    let header = view()
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .pb(px(8.0))
        .mb(px(4.0))
        .border_b(px(1.0))
        .border_b_color(color(Token::ShellRule))
        .child(back)
        .child(title);

    let sections = move || {
        view()
            .flex_col()
            .gap(px(4.0))
            .pb(px(4.0))
            .children(SettingsGroup::ALL.map(|group| {
                view()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        text(group.label().to_uppercase())
                            .role(AccessibilityRole::Header)
                            .number_of_lines(1u32)
                            .font_family(FONT_TEXT)
                            .text_size(px(10.5))
                            .letter_spacing(px(0.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color(Token::ShellInk2))
                            .pt(px(8.0))
                            .pb(px(2.0))
                            .px(px(8.0)),
                    )
                    .children(group.sections().map(|section| {
                        nav_row_icon(
                            app,
                            Some(Icon::settings_section(section)),
                            section.label(),
                            super::section_spoken(app, section),
                            format!("settings-{}", section.slug()),
                            move || {
                                app.nav.with(|nav| {
                                    nav.destination == Destination::Settings
                                        && nav.settings == section
                                })
                            },
                            super::section_badge(app, section),
                            move || app.go_settings(section),
                        )
                    }))
                    .into_element()
            }))
            .into_element()
    };

    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .child(header)
        .child(screens::settings::search::sidebar(app, sections))
        .child(footer_utilities(app, false))
        .child(dynamic(move || {
            workspace.get().map(|ws| device_footer(app, ws))
        }))
        .into_element()
}

fn core_row(app: AppState, destination: Destination, area: Option<Area>) -> AnyElement {
    let count_item = match destination {
        Destination::Home | Destination::Inbox | Destination::Tasks | Destination::Sessions => {
            Some(count(app, destination))
        }
        _ => None,
    };
    let key_hint = area.map(|a| {
        text(area_key(a))
            .w(px(10.0))
            .font_family(FONT_MONO)
            .text_size(px(text_size(app.form) - 3.0))
            .text_color(color(Token::ShellInk2))
            .accessibility_elements_hidden(true)
    });
    let trailing = (count_item.is_some() || key_hint.is_some()).then(|| {
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .children(count_item)
            .children(key_hint)
            .into_element()
    });
    let spoken = move || {
        if let Some(area) = area {
            area_spoken(app, area)()
        } else if let Some(words) = app.snapshot().count_words(destination) {
            format!("{}, {words}", destination.label()).into()
        } else {
            SharedString::from(destination.label())
        }
    };
    nav_row_icon(
        app,
        Some(Icon::destination(destination)),
        destination.label(),
        spoken,
        format!("nav-{}", destination.slug()),
        move || app.destination() == destination,
        trailing,
        move || app.go(destination),
    )
}

fn nav_group(
    app: AppState,
    group: NavGroup,
    pages: Vec<Destination>,
    is_open: bool,
    expanded: Signal<BTreeSet<NavGroup>>,
) -> AnyElement {
    let contains_active = computed(move || NavGroup::of(app.destination()) == Some(group));
    let header = view()
        .h(move || px(control_height(row_height_for(app))))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .rounded(px(RADIUS_CONTROL))
        .cursor_pointer()
        .hover(|s| s.bg(color(Token::ShellHover)))
        .active(|s| s.bg(color(Token::ShellSel)))
        .focus_visible(super::desktop::focus_ring)
        .role(AccessibilityRole::Button)
        .label(group.label())
        .accessibility_state(AccessibilityState {
            expanded: Some(is_open),
            ..AccessibilityState::default()
        })
        .test_id(&format!("nav-group-{}", group.slug()))
        .on_press(move || {
            expanded.update(|set| {
                if !set.remove(&group) {
                    set.insert(group);
                }
            });
        })
        .child(icon(
            if is_open {
                Icon::ChevronDown
            } else {
                Icon::Chevron
            },
            12.0,
            color(Token::ShellInk2),
        ))
        .child(dynamic(move || {
            let active = contains_active.get();
            icon(
                group.icon(),
                14.0,
                color(if active {
                    Token::ShellAccent
                } else {
                    Token::ShellInk2
                }),
            )
        }))
        .child(
            text(group.label())
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .font_family(FONT_TEXT)
                .text_size(px(text_size(app.form) - 0.5))
                .font_weight(FontWeight::MEDIUM)
                .style_when(
                    move || contains_active.get(),
                    |s| s.font_weight(FontWeight::SEMIBOLD),
                )
                .text_color(move || {
                    color(if contains_active.get() {
                        Token::ShellInk
                    } else {
                        Token::ShellInk2
                    })
                }),
        );

    let children = is_open.then(|| {
        view()
            .ml(px(13.0))
            .pl(px(8.0))
            .border_l(px(1.0))
            .border_l_color(color(Token::ShellRule))
            .flex_col()
            .gap(px(1.0))
            .children(pages.into_iter().map(|page| {
                nav_row_icon(
                    app,
                    Some(Icon::destination(page)),
                    page.label(),
                    move || SharedString::from(page.label()),
                    format!("nav-{}", page.slug()),
                    move || app.destination() == page,
                    None,
                    move || app.go(page),
                )
            }))
            .into_element()
    });

    view()
        .flex_col()
        .gap(px(2.0))
        .child(header)
        .children(children)
        .into_element()
}

fn footer_utilities(app: AppState, include_settings: bool) -> AnyElement {
    let settings = include_settings.then(|| {
        let settings_key = text(area_key(Area::Settings))
            .w(px(10.0))
            .font_family(FONT_MONO)
            .text_size(px(text_size(app.form) - 3.0))
            .text_color(color(Token::ShellInk2))
            .accessibility_elements_hidden(true)
            .into_element();
        nav_row_icon(
            app,
            Some(Icon::Settings),
            "Settings",
            || SharedString::from("Settings"),
            "nav-settings".into(),
            move || app.destination() == Destination::Settings,
            Some(settings_key),
            move || app.go_area(Area::Settings),
        )
    });
    view()
        .flex_shrink_0()
        .flex_col()
        .gap(px(2.0))
        .pt(px(6.0))
        .border_t(px(1.0))
        .border_t_color(color(Token::ShellRule))
        .child(opener(
            app,
            AGENTS_LABEL,
            Icon::Agents,
            AGENTS_KEY,
            "agents-open",
            move || app.switcher.get(),
            move || app.open_agents(),
        ))
        .child(opener(
            app,
            PALETTE_HINT,
            Icon::Search,
            PALETTE_KEY,
            "palette-open",
            || false,
            move || app.open_palette(),
        ))
        .children(settings)
        .into_element()
}

fn opener(
    app: AppState,
    label: &'static str,
    glyph: Icon,
    key: &'static str,
    test_id: &'static str,
    is_open: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    let quiet = color(Token::ShellInk2);
    let open = computed(is_open);
    view()
        .h(move || px(control_height(row_height_for(app))))
        .flex_shrink_0()
        .flex_row()
        .items_center()
        .gap(px(10.0))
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
        .focus_visible(super::desktop::focus_ring)
        .role(AccessibilityRole::Button)
        .label(label)
        .accessibility_state(move || AccessibilityState {
            expanded: Some(open.get()),
            ..AccessibilityState::default()
        })
        .test_id(test_id)
        .on_press(on_press)
        .child(icon(glyph, 16.0, quiet))
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(text_size(app.form)))
                .text_color(quiet),
        )
        .child(shell_key_hint(key))
        .into_element()
}

fn device_footer(app: AppState, ws: Workspace) -> AnyElement {
    let small = text_size(app.form) - 1.5;
    view()
        .flex_shrink_0()
        .mt(px(4.0))
        .pt(px(6.0))
        .px(px(8.0))
        .gap(px(2.0))
        .border_t(px(1.0))
        .border_t_color(color(Token::ShellRule))
        .child(
            text(format!("{THIS_DEVICE} "))
                .number_of_lines(1u32)
                .truncate()
                .text_size(px(small))
                .text_color(color(Token::ShellInk2))
                .children(ws.device.map(|name| {
                    text(name.into_owned())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(Token::ShellInk))
                })),
        )
        .child(
            text(format!("{SIGNS_AS} "))
                .number_of_lines(1u32)
                .truncate()
                .text_size(px(small))
                .text_color(color(Token::ShellInk2))
                .child(text(ws.via.into_owned()).font_family(FONT_MONO)),
        )
        .into_element()
}

/// Narrow-window sidebar peek overlay over the page.
pub(super) fn peek(
    app: AppState,
    workspace: Memo<Option<Workspace>>,
    expanded: Signal<BTreeSet<NavGroup>>,
    last_page: Signal<Destination>,
) -> AnyElement {
    view()
        .absolute()
        .inset_0()
        .test_id("sidebar-peek")
        .child(
            view()
                .absolute()
                .inset_0()
                .bg(scrim().opacity(0.35))
                .focusable(false)
                .accessibility_elements_hidden(true)
                .on_press(move || {
                    app.close_sidebar_peek();
                }),
        )
        .child(
            view()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(px(0.0))
                .flex_row()
                .bg(color(Token::Shell))
                .shadow_2xl()
                .shadow_color(scrim())
                .child(sidebar(app, workspace, expanded, last_page)),
        )
        .into_element()
}
