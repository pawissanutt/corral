//! Collapsed Desktop & web icon rail: swaps between the grouped workspace icons and the
//! 13 icon-labeled Settings sections, with tooltips and group dividers.

use nsh_core::AccessibilityCurrent;
use nsh_core::prelude::*;

use crate::model::agents::switcher::{AGENTS_KEY, AGENTS_LABEL};
use crate::model::commands::area_key;
use crate::model::nav::{PALETTE_HINT, PALETTE_KEY};
use crate::model::{Area, Destination, SettingsGroup};
use crate::shell::desktop::focus_ring;
use crate::shell::desktop_nav::{NavGroup, available_destinations};
use crate::state::AppState;
use crate::ui::atoms::{area_spoken, control_height, count};
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::scope::{ScopeFace, scope_switcher};
use crate::ui::tokens::{FONT_MONO, RADIUS_SM, Token, color, row_height_for};

const RAIL_WIDTH: f32 = 56.0;
const RAIL_BUTTON: f32 = 40.0;
const RADIUS_CONTROL: f32 = RADIUS_SM;

/// Collapsed icon rail: swaps cleanly to Settings section icons when in Settings mode,
/// or shows every page icon grouped with dividers.
pub(super) fn rail(app: AppState, last_page: Signal<Destination>) -> AnyElement {
    let in_settings = computed(move || app.destination() == Destination::Settings);
    let inner = dynamic(move || {
        if in_settings.get() {
            untracked(|| rail_settings(app, last_page))
        } else {
            untracked(|| rail_main(app))
        }
    });
    view()
        .role(AccessibilityRole::Navigation)
        .w(px(RAIL_WIDTH))
        .flex_shrink_0()
        .min_h(px(0.0))
        .items_center()
        .pt(px(10.0))
        .pb(px(10.0))
        .gap(px(2.0))
        .bg(color(Token::Shell))
        .border_r(px(1.0))
        .border_r_color(color(Token::ShellRule))
        .child(view().flex_1().min_h(px(0.0)).items_center().child(inner))
        .into_element()
}

fn rail_divider() -> AnyElement {
    view()
        .w(px(RAIL_BUTTON - 12.0))
        .h(px(1.0))
        .my(px(4.0))
        .flex_shrink_0()
        .bg(color(Token::ShellRule))
        .into_element()
}

fn rail_dest_button(
    app: AppState,
    dest: Destination,
    area: Option<Area>,
    with_count: bool,
) -> AnyElement {
    let selected = move || app.destination() == dest;
    let key = area.map(|a| area_key(a).to_owned());
    let spoken = move || {
        if let Some(area) = area {
            area_spoken(app, area)()
        } else if let Some(words) = app.snapshot().count_words(dest) {
            format!("{}, {words}", dest.label()).into()
        } else {
            SharedString::from(dest.label())
        }
    };
    let badge = with_count.then(|| {
        view()
            .absolute()
            .top(px(1.0))
            .right(px(0.0))
            .child(count(app, dest))
    });
    rail_button(
        app,
        Hint {
            name: dest.label(),
            key,
        },
        spoken,
        format!("nav-{}", dest.slug()),
        selected,
        move || app.go(dest),
    )
    .child(dynamic(move || {
        icon(
            Icon::destination(dest),
            17.0,
            color(if selected() {
                Token::ShellAccent
            } else {
                Token::ShellInk2
            }),
        )
    }))
    .children(badge)
    .into_element()
}

fn rail_main(app: AppState) -> AnyElement {
    let available = computed(move || available_destinations(app));
    let pages = dynamic(move || {
        let allowed = available.get();
        untracked(move || {
            let mut items: Vec<AnyElement> = Vec::new();
            if allowed.contains(&Destination::Home) {
                items.push(rail_dest_button(
                    app,
                    Destination::Home,
                    Some(Area::Home),
                    true,
                ));
            }
            if allowed.contains(&Destination::Inbox) {
                items.push(rail_dest_button(app, Destination::Inbox, None, true));
            }
            if allowed.contains(&Destination::Tasks) {
                items.push(rail_dest_button(
                    app,
                    Destination::Tasks,
                    Some(Area::Tasks),
                    true,
                ));
            }
            if allowed.contains(&Destination::Sessions) {
                items.push(rail_dest_button(
                    app,
                    Destination::Sessions,
                    Some(Area::Sessions),
                    true,
                ));
            }
            for group in NavGroup::ALL {
                let group_pages: Vec<Destination> = group
                    .pages()
                    .into_iter()
                    .filter(|p| allowed.contains(p))
                    .collect();
                if !group_pages.is_empty() {
                    items.push(rail_divider());
                    for page in group_pages {
                        items.push(rail_dest_button(app, page, None, false));
                    }
                }
            }
            view()
                .items_center()
                .gap(px(2.0))
                .children(items)
                .into_element()
        })
    });

    view()
        .flex_1()
        .min_h(px(0.0))
        .items_center()
        .gap(px(2.0))
        .child(scope_switcher(app, ScopeFace::Rail))
        .child(scroll().flex_1().min_h(px(0.0)).child(pages))
        .child(rail_footer(app))
        .into_element()
}

fn rail_footer(app: AppState) -> AnyElement {
    view()
        .flex_shrink_0()
        .items_center()
        .gap(px(2.0))
        .child(rail_divider())
        .child(
            rail_button(
                app,
                Hint {
                    name: AGENTS_LABEL,
                    key: Some(AGENTS_KEY.to_owned()),
                },
                move || SharedString::from(AGENTS_LABEL),
                "agents-open".into(),
                move || app.switcher.get(),
                move || app.open_agents(),
            )
            .child(icon(Icon::Agents, 18.0, color(Token::ShellInk2))),
        )
        .child(
            rail_button(
                app,
                Hint {
                    name: PALETTE_HINT,
                    key: Some(PALETTE_KEY.to_owned()),
                },
                move || SharedString::from(PALETTE_HINT),
                "palette-open".into(),
                || false,
                move || app.open_palette(),
            )
            .child(icon(Icon::Search, 18.0, color(Token::ShellInk2))),
        )
        .child(
            rail_button(
                app,
                Hint {
                    name: Area::Settings.label(),
                    key: Some(area_key(Area::Settings).to_owned()),
                },
                area_spoken(app, Area::Settings),
                "nav-settings".into(),
                move || app.destination() == Destination::Settings,
                move || app.go_area(Area::Settings),
            )
            .child(icon(Icon::Settings, 18.0, color(Token::ShellInk2))),
        )
        .into_element()
}

fn rail_settings(app: AppState, last_page: Signal<Destination>) -> AnyElement {
    let list = view().items_center().gap(px(2.0)).children(
        SettingsGroup::ALL
            .into_iter()
            .enumerate()
            .map(|(idx, group)| {
                let divider = (idx > 0).then(rail_divider);
                view()
                    .items_center()
                    .gap(px(2.0))
                    .children(divider)
                    .children(group.sections().map(|section| {
                        let selected = move || {
                            app.nav.with(|nav| {
                                nav.destination == Destination::Settings && nav.settings == section
                            })
                        };
                        rail_button(
                            app,
                            Hint {
                                name: section.label(),
                                key: None,
                            },
                            super::section_spoken(app, section),
                            format!("settings-{}", section.slug()),
                            selected,
                            move || app.go_settings(section),
                        )
                        .child(dynamic(move || {
                            icon(
                                Icon::settings_section(section),
                                16.0,
                                color(if selected() {
                                    Token::ShellAccent
                                } else {
                                    Token::ShellInk2
                                }),
                            )
                        }))
                        .children(super::section_badge(app, section))
                        .into_element()
                    }))
                    .into_element()
            }),
    );

    view()
        .flex_1()
        .min_h(px(0.0))
        .items_center()
        .gap(px(2.0))
        .child(
            rail_button(
                app,
                Hint {
                    name: "Back to app",
                    key: None,
                },
                || SharedString::from("Back to app"),
                "btn-settings-back".into(),
                || false,
                move || app.go(last_page.get_untracked()),
            )
            .child(icon(Icon::Back, 18.0, color(Token::ShellInk2))),
        )
        .child(rail_divider())
        .child(scroll().flex_1().min_h(px(0.0)).child(list))
        .child(rail_footer(app))
        .into_element()
}

struct Hint {
    name: &'static str,
    key: Option<String>,
}

fn rail_button(
    app: AppState,
    hint: Hint,
    spoken: impl Fn() -> SharedString + 'static,
    test_id: String,
    selected: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    let selected = computed(selected);
    view()
        .relative()
        .w(px(control_height(RAIL_BUTTON)))
        .h(move || px(control_height(row_height_for(app) + 8.0)))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_CONTROL))
        .cursor_pointer()
        .transition_colors()
        .duration(120.0_f32)
        .bg(move || {
            if selected.get() {
                color(Token::ShellSel)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(color(Token::ShellHover)))
        .active(|s| s.bg(color(Token::ShellSel)))
        .focus_visible(focus_ring)
        .role(AccessibilityRole::Button)
        .label(spoken)
        .accessibility_state(move || AccessibilityState {
            current: selected.get().then_some(AccessibilityCurrent::Page),
            ..AccessibilityState::default()
        })
        .test_id(&test_id)
        .tooltip(rail_hint(hint))
        .on_press(on_press)
}

fn rail_hint(hint: Hint) -> AnyElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(RADIUS_CONTROL))
        .bg(color(Token::Surface))
        .border_1()
        .border_color(color(Token::Rule2))
        .accessibility_elements_hidden(true)
        .child(
            text(hint.name)
                .number_of_lines(1u32)
                .text_size(px(11.5))
                .text_color(color(Token::Ink)),
        )
        .children(hint.key.map(|key| {
            text(key)
                .number_of_lines(1u32)
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(color(Token::Ink3))
        }))
        .into_element()
}
