//! The three shells, the only idiom-specific code, and what every shell mounts once over its
//! pages: the toast, the fresh confirmation, the refusal sheet and the Agents switcher. The connection banner is the kit's
//! (`kit::notice::connection`): a phone page sets it under its large title.

pub mod desktop;
mod desktop_nav;
mod desktop_rail;
pub mod lock;
mod pane;
pub mod phone;
mod switcher;
pub mod terminal;
mod terminal_bar;
mod terminal_keys;

pub use switcher::{agents_trigger, switcher};

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::model::act::NextButton;
use crate::model::commands::{
    CONFIRM_CANCEL, CONFIRM_CHECK, CONFIRM_EFFECT_HEADING, CONFIRM_SUB, REFUSED_SUB,
    act_confirm_label, act_confirm_word,
};
use crate::model::nav;
use crate::model::settings::attention::{self, Badge};
use crate::model::settings::document;
use crate::model::{Area, DataState, Destination, Form, SettingsSection};
use crate::state::AppState;
use crate::ui::icons::Icon;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::overlay::{self, Confirm, Modal};
use crate::ui::kit::text::{h3, label_value, mono, plain};
use crate::ui::tokens::{FONT_MONO, Token, color};

/// Whether the board shows as stale: corrald down or this device offline, where what shows is
/// the last known state (the mock's `.is-stale`). Disconnected shows no earlier state to fade.
pub fn stale(app: AppState) -> bool {
    app.data.get() != DataState::Disconnected && app.env().conn.refuses()
}

/// Tracked: the places the sidebar and the key line list, in order. An assistant-only
/// workspace has no board, so its board places are left out rather than shown unavailable.
pub fn places(app: AppState) -> Vec<Area> {
    app.feed.with(nav::places)
}

/// Tracked: a place's pages in this workspace (Activity's and Insight's), which the sidebar
/// lists under the place while one of them shows; none for a place whose row is its page.
pub fn area_pages(app: AppState, area: Area) -> Vec<Destination> {
    app.feed.with(|feed| nav::area_pages(feed, area))
}

/// A page's name where the folded terminal sidebar lists it under its place's key.
pub const fn page_short(page: Destination) -> &'static str {
    match page {
        Destination::Inbox => "Inbox",
        Destination::Feed => "Feed",
        Destination::Timeline => "Time",
        Destination::Usage => "Usage",
        Destination::Artifacts => "Files",
        Destination::Host => "Host",
        Destination::Structure => "Struct",
        Destination::Runtime => "Run",
        Destination::Data => "Data",
        Destination::Lenses => "Lenses",
        Destination::Documents => "Docs",
        Destination::History => "History",
        Destination::Files => "Tree",
        page => page.label(),
    }
}

/// Whether the place lists its pages under its row: Activity and Insight.
pub const fn has_pages(area: Area) -> bool {
    matches!(area, Area::Activity | Area::Insight)
}

/// Tracked: the place whose row is current: the destination's, a page on top included (a
/// task's page is under Tasks, a session's under Sessions).
pub fn current_area(app: AppState) -> Area {
    app.destination().area()
}

/// A desktop window this narrow or narrower folds the sidebar to its rail of icons, whatever was
/// chosen while wide: the page's content needs about 760 pt beside the labels' 208, and a tablet
/// held either way lands at or under this width. The rail and its peek keep the sidebar there.
const DESKTOP_NARROW: f32 = 1024.0;

/// Whether the measured window or grid is too narrow for the sidebar's labels (tracked).
pub fn sidebar_narrow(app: AppState) -> bool {
    match app.form {
        Form::Desktop => window().width.0 <= DESKTOP_NARROW,
        Form::Terminal => crate::ui::term::sidebar_folds(app),
        Form::Phone => false,
    }
}

/// Whether the desktop layout gives the sidebar only its rail (tracked): always while narrow,
/// by choice while wide. Labels asked for while narrow open over the page instead.
pub fn sidebar_collapsed(app: AppState) -> bool {
    app.sidebar.get().collapsed(sidebar_narrow(app))
}

/// A Settings section's short name in the folded sidebar.
pub const fn section_short(section: SettingsSection) -> &'static str {
    section.short()
}

/// Tracked: the Overview badge, memoized over the draft and the feed; none while corral.toml is
/// not read yet, and one problem while the draft is not TOML.
fn overview_badge_memo(app: AppState) -> impl Fn() -> Option<Badge> + Copy {
    let memo = computed(move || -> Option<Badge> {
        app.settings.with(|state| {
            state.config.saved.as_ref()?;
            match document::parse(&state.config.view()) {
                Ok(doc) => app.feed.with(|feed| Badge::of(&attention::items(&doc, feed))),
                Err(_) => Some(Badge {
                    count: 1,
                    problem: true,
                }),
            }
        })
    });
    move || memo.get()
}

/// What a Settings section's row says to assistive technology: its name, Overview's with how
/// many things need attention.
pub fn section_spoken(app: AppState, section: SettingsSection) -> impl Fn() -> SharedString {
    let badge = (section == SettingsSection::Overview).then(|| overview_badge_memo(app));
    move || match badge.and_then(|badge| badge()) {
        Some(badge) => badge.spoken().into(),
        None => section.label().into(),
    }
}

/// The count beside Overview in the sidebar's section list and the rail, a bare figure like the
/// places' counts, in the fail tone while any item is a problem, else the warning tone; nothing
/// for another section or while nothing needs attention. test_id "settings-overview-badge".
pub fn section_badge(app: AppState, section: SettingsSection) -> Option<AnyElement> {
    (section == SettingsSection::Overview).then(|| {
        let badge = overview_badge_memo(app);
        let form = app.form;
        dynamic(move || {
            badge().map(|badge| {
                let words = badge.spoken();
                let tone = match (form, badge.problem) {
                    (Form::Desktop, true) => Token::ShellFail,
                    (Form::Desktop, false) => Token::ShellHeld,
                    (_, true) => Token::Fail,
                    (_, false) => Token::Held,
                };
                let figure = text(badge.count.to_string())
                    .test_id("settings-overview-badge")
                    .label(words)
                    .flex_shrink_0()
                    .font_weight(FontWeight::BOLD)
                    .text_color(color(tone));
                match form {
                    Form::Desktop => figure.font_family(FONT_MONO).tabular_nums().text_size(px(11.0)),
                    _ => figure,
                }
            })
        })
        .into_element()
    })
}

/// The toast over `app.toast`, leaving after 3.4 s or when the next one replaces it.
/// test_id "toast".
pub fn toast(app: AppState) -> AnyElement {
    overlay::toast(app, move || app.toast.get(), move || app.toast.set(None))
}

/// The one local question a destructive or forced operation asks: its title, the CLI line it
/// runs with every argument, its lasting effect and, when forced, what it skips; then Cancel
/// and the confirming button (`app.confirm_no()`, `app.confirm_yes()`). Nothing has been
/// sent while it shows. The phone shows it as a sheet; a terminal asks for the operation's
/// word to be typed. Escape and the scrim cancel. test_id "confirm" ("confirm-cancel",
/// "confirm-confirm", "confirm-word").
pub fn confirmation(app: AppState) -> AnyElement {
    overlay::modal(
        app,
        move || app.confirm.with(Option::is_some),
        move || app.confirm_no(),
        move || confirm_modal(app),
    )
}

/// What the sheet says in the labelled preview: the operation runs only in the sample.
const PREVIEW_SUB: &str = "Preview simulation · runs on this device only; nothing is sent.";

fn confirm_modal(app: AppState) -> Modal {
    let simulated = untracked(|| app.data.get()) == DataState::Fixture;
    let (title, heading, rows, sends) = app
        .confirm
        .with_untracked(|asked| {
            asked.as_ref().map(|asked| {
                (
                    asked.title().to_owned(),
                    asked.heading(),
                    asked.rows(),
                    asked.sends(),
                )
            })
        })
        .unwrap_or((String::new(), CONFIRM_EFFECT_HEADING, Vec::new(), true));
    let body = view()
        .child(h3(app, heading, None))
        .child(command_rows(app, rows))
        .into_element();
    let sub = match (sends, simulated) {
        (false, _) => LEAVE_SUB,
        (true, true) => PREVIEW_SUB,
        (true, false) => CONFIRM_SUB,
    };
    Modal {
        test_id: String::from("confirm"),
        sub: Some(sub.to_owned()),
        body,
        foot: None,
        done: None,
        confirm: Some(Confirm {
            label: act_confirm_label(&title, app.form),
            cancel: CONFIRM_CANCEL.to_owned(),
            word: act_confirm_word(&title),
            check: (sends && app.form == Form::Phone).then(|| CONFIRM_CHECK.to_owned()),
            on_confirm: Rc::new(move || app.confirm_yes()),
        }),
        title,
    }
}

/// What the sheet says when leaving with unsaved edits: nothing leaves this device.
const LEAVE_SUB: &str = "Asked once, on this device. Nothing is sent to corrald.";

/// The operation's rows as a label-value list, bounded so a long note scrolls inside the
/// sheet instead of pushing its buttons away.
fn command_rows(app: AppState, rows: Vec<(String, String)>) -> AnyElement {
    let list = view().gap(px(5.0)).children(
        rows.into_iter()
            .map(|(label, value)| label_value(app, label, mono(app, value).into_element())),
    );
    match app.form {
        Form::Terminal => list.into_element(),
        Form::Desktop | Form::Phone => scroll()
            .test_id("confirm-command")
            .max_h(px(200.0))
            .child(list)
            .into_element(),
    }
}

/// The engine's refusal of an operation: why, then one button per next step in the engine's
/// order, the first one filled. A forced step reads "… anyway" and says what it skips under
/// it, so pressing it is its one confirmation. Each button shows the CLI line it runs. Escape,
/// the scrim and Close dismiss it; nothing runs. test_id "refused" ("refused-done",
/// "btn-refusal-<n>").
pub fn refusal(app: AppState) -> AnyElement {
    overlay::modal(
        app,
        move || app.refusal.with(Option::is_some),
        move || app.close_refusal(),
        move || refusal_modal(app),
    )
}

/// The same exact-attempt view regardless of which task control opened it.
pub fn gate(app: AppState) -> AnyElement {
    dynamic(move || {
        let open = app.gate_open.get()?;
        Some(untracked(|| crate::screens::gate::overlay(app, open)))
    })
}

fn refusal_modal(app: AppState) -> Modal {
    let (title, reason, buttons) = app
        .refusal
        .with_untracked(|sheet| {
            sheet.as_ref().map(|sheet| {
                (
                    format!("Refused · {}", sheet.title),
                    sheet.refusal.reason.clone(),
                    sheet.buttons(),
                )
            })
        })
        .unwrap_or_default();
    let gap = if app.form == Form::Terminal {
        0.0
    } else {
        12.0
    };
    let none = buttons.is_empty();
    let steps: Vec<AnyElement> = buttons
        .into_iter()
        .enumerate()
        .map(|(index, step)| next_step(app, index, step))
        .collect();
    let body = view()
        .gap(px(gap))
        .child(plain(app, reason))
        .when(none, |body| {
            body.child(
                plain(app, "The engine named no step past this.").text_color(color(Token::Ink3)),
            )
        })
        .children(steps)
        .into_element();
    Modal {
        test_id: String::from("refused"),
        title,
        sub: Some(REFUSED_SUB.to_owned()),
        body,
        foot: None,
        done: Some("Close".to_owned()),
        confirm: None,
    }
}

/// One next step: its button, the CLI line it runs and, when forced, what it skips.
fn next_step(app: AppState, index: usize, step: NextButton) -> AnyElement {
    let skips = step
        .skips
        .map(|skips| plain(app, format!("Skips {skips}.")).text_color(color(Token::Ink2)));
    view()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(button_with(
            app,
            step.label,
            if step.primary {
                ButtonKind::Primary
            } else {
                ButtonKind::Ghost
            },
            ButtonOptions {
                wide: app.form == Form::Phone,
                danger: step.skips.is_some(),
                ..ButtonOptions::default()
            },
            format!("btn-refusal-{index}"),
            move || app.run_next(index),
        ))
        .children(skips)
        .child(mono(app, step.command).text_color(color(Token::Ink3)))
        .into_element()
}

/// What shows or hides the desktop side pane where a page's head or the top bar shows it:
/// "Side pane" with its chord, outlined while the pane shows. None off the desktop.
pub fn pane_trigger(app: AppState, test_id: &'static str) -> Option<AnyElement> {
    use crate::model::dock;
    dock::supported(app.form).then(|| {
        let open = computed(move || app.pane_open());
        dynamic(move || {
            let kind = if open.get() {
                ButtonKind::Ghost
            } else {
                ButtonKind::Quiet
            };
            untracked(|| {
                button_with(
                    app,
                    dock::PANE,
                    kind,
                    ButtonOptions {
                        icon: Some(Icon::Split),
                        key_hint: Some(dock::KEY),
                        ..ButtonOptions::default()
                    },
                    test_id,
                    move || app.toggle_pane(),
                )
            })
        })
        .into_element()
    })
}
