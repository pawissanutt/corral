//! Settings. Desktop and terminal: the section selected in the navigation (the sidebar lists
//! the sections under their groups), in a scrolling body. Phone: the root list of sections in
//! their groups, and each section as a pushed page (Agents and Advanced a list of their parts,
//! each pushed in turn). A served feed — corrald's, or the explicitly chosen synthetic preview
//! — draws each section from its settings (`live_*`): the Workspace sections' editor of the
//! configuration set (`config`), this daemon, devices, pairing and push. Without a connection,
//! Connection says how to connect, General and Appearance keep this device's preferences,
//! Help reads the guides built into the app, and every other section says why it waits and
//! leads to Connection. Settings search (`search`) sits atop the phone's list, and stands in
//! the page's place in a terminal or under a folded sidebar.

mod appearance;
mod config;
mod config_fields;
mod config_profiles;
mod config_routing;
mod connection;
mod enrolment;
mod general;
mod guide;
mod help;
mod live_devices;
mod live_sections;
mod overview;
mod parts;
mod qr;
pub(crate) mod search;
mod who_runs;

use nsh_core::prelude::*;

use crate::model::settings::editor::Part;
use crate::model::settings::live;
use crate::model::{DataState, Destination, Form, SettingsGroup, SettingsSection};
use crate::screens::PhonePage;
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::page::{body, body_kept, pane};
use crate::ui::kit::rows::list_row;
use crate::ui::tokens::{FONT_TEXT, Token, color};

/// The Settings destination. Desktop and terminal: the selected section, drawn again when the
/// selection changes, scrolling inside itself. Phone: the root list of sections; a row opens
/// its section (`app.go_settings_list`).
pub fn screen(app: AppState) -> AnyElement {
    if app.form == Form::Phone {
        return root(app);
    }
    let section = computed(move || app.nav.with(|nav| nav.settings));
    // Choosing a section shows it, not the search that stood in the page's place.
    let seen = stored(section.get_untracked());
    effect(move || {
        let now = section.get();
        if seen.replace(now) != now {
            untracked(|| app.settings_search.open.set(false));
        }
    });
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(color(Token::Bg))
        .child(dynamic(move || {
            let section = section.get();
            let data = app.data.get();
            let searching = app.settings_search.open.get();
            untracked(move || {
                if searching {
                    return body(app, "settings-body", search::panel(app));
                }
                if section.is_workspace() && data != DataState::Disconnected {
                    return config::screen(app, section);
                }
                if section == SettingsSection::Help {
                    return help::page(app);
                }
                let content = page(app, section, data);
                if section == SettingsSection::Appearance {
                    let kept = app.appearance;
                    return body_kept(app, "settings-body", content, kept.offset, kept.restore);
                }
                body(app, "settings-body", content)
            })
        }))
        .into_element()
}

/// One section as the phone pushes it, under the back control to Settings; the shell scrolls
/// it and keeps the Ask button over it. Drawn again when the data state changes, so pairing or
/// choosing the preview replaces a waiting section with its content.
pub fn section_phone(app: AppState, section: SettingsSection) -> PhonePage {
    if section.is_workspace() && untracked(|| app.daemon()) {
        return config::phone(app, section);
    }
    let data = computed(move || app.data.get());
    let body = dynamic(move || {
        let data = data.get();
        untracked(move || page(app, section, data))
    })
    .into_element();
    // Appearance scrolls itself, so a palette that builds the page again keeps its place.
    let kept = section == SettingsSection::Appearance;
    let body = if kept {
        let editor = app.appearance;
        body_kept(app, "settings-body", body, editor.offset, editor.restore)
    } else {
        body
    };
    PhonePage {
        title: section.label().to_owned(),
        body,
        trailing: None,
        bar: None,
        ask: true,
        scroll: !kept && section != SettingsSection::Help,
    }
}

/// A part of Agents or Advanced as the phone pushes it over the list of the section's parts.
/// Without a connection it is the section's waiting page.
pub fn part_phone(app: AppState, part: Part) -> PhonePage {
    if untracked(|| app.daemon()) {
        return config::part_phone(app, part);
    }
    let mut page = section_phone(app, part.section());
    page.title = part.label().to_owned();
    page
}

/// The section's content on the current form: Connection, General, Appearance and Help in
/// every data state, the rest from the served feed or waiting for one.
fn page(app: AppState, section: SettingsSection, data: DataState) -> AnyElement {
    match section {
        SettingsSection::Connection => connection::page(app),
        SettingsSection::General => general::page(app),
        SettingsSection::Appearance => appearance::page(app),
        SettingsSection::Help => help::page(app),
        other if data == DataState::Disconnected => waiting(app, other),
        SettingsSection::Devices => live_devices::page(app),
        SettingsSection::Daemon => live_sections::daemon(app),
        SettingsSection::Notifications => live_sections::notifications(app),
        // Drawn with the save bar by `screen`; here only a section's own content is asked.
        workspace => config::screen(app, workspace),
    }
}

/// A section that waits for corrald: its own title (none on the phone, whose pushed head
/// names it), why it waits, and the way to Connection and to the preview.
fn waiting(app: AppState, section: SettingsSection) -> AnyElement {
    parts::frame(
        app,
        section.label(),
        12.0,
        vec![crate::screens::unavailable_body(app, Destination::Settings)],
    )
}

/// The phone's Settings root: the sections under their groups' headings, each row with what
/// the served feed says of it (or what waits for a connection) and a chevron; a row opens its
/// section. It scrolls itself, the Ask clearance under it.
fn root(app: AppState) -> AnyElement {
    let groups = move || {
        view()
            .children(SettingsGroup::ALL.into_iter().map(|group| {
                view().child(group_heading(group)).child(
                    view()
                        .border_t_1()
                        .border_t_color(color(Token::Rule))
                        .children(group.sections().map(|section| root_row(app, section))),
                )
            }))
            .into_element()
    };
    pane(
        app,
        "settings-root",
        view()
            .mt(px(8.0))
            .child(search::phone_root(app, groups))
            .into_element(),
    )
}

/// A group's heading over its rows on the phone's root.
fn group_heading(group: SettingsGroup) -> AnyElement {
    let id = match group {
        SettingsGroup::Workspace => "settings-group-workspace",
        SettingsGroup::Device => "settings-group-device",
        SettingsGroup::Access => "settings-group-access",
    };
    text(group.label().to_uppercase())
        .test_id(id)
        .role(AccessibilityRole::Header)
        .font_family(FONT_TEXT)
        .text_size(px(12.0))
        .letter_spacing(px(0.4))
        .text_color(color(Token::Ink3))
        .px(px(18.0))
        .pt(px(18.0))
        .pb(px(6.0))
        .into_element()
}

fn root_row(app: AppState, section: SettingsSection) -> AnyElement {
    let subtitle = move || {
        if !app.daemon() {
            return app
                .feed
                .with(|feed| live::disconnected_subtitle(feed, section).to_owned());
        }
        if section == SettingsSection::Connection
            && let Some(reach) = app.snapshot().health.reach
        {
            return reach.into_owned();
        }
        app.feed.with(|feed| live::phone_subtitle(feed, section))
    };
    let words = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            text(section.label())
                .font_family(FONT_TEXT)
                .text_size(px(16.0))
                .text_color(color(Token::Ink)),
        )
        .child(
            text(subtitle)
                .font_family(FONT_TEXT)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(color(Token::Ink3)),
        )
        .into_element();
    list_row(
        app,
        section.label(),
        format!("settings-{}", section.slug()),
        || false,
        move || app.go_settings_list(section),
        vec![
            icon(Icon::settings_section(section), 18.0, color(Token::Ink2)),
            words,
            icon(Icon::Chevron, 16.0, color(Token::Ink3)),
        ],
    )
}
