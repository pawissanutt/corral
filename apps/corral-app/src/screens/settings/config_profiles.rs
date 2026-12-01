//! Agents › Profiles: a searchable list of the draft's profiles with the one chosen. From 640
//! pt (84 Cells) of room the list stands beside the profile; narrower, on the phone and the
//! desktop the list shows first and a profile opens in its place with a way back, and in a
//! terminal the list stands above the profile.
//!
//! The list (`list.rs`) offers New, New from preset (`presets.rs`) and the search. The profile
//! (`detail.rs`) shows its head with Resolved, Rename, Duplicate and More (Remove, which asks
//! first, `removal.rs`), what uses it (`used_by.rs`, always shown), what its capability set
//! gives a Pi profile or that it has none (`capabilities.rs`), then its basic fields with the
//! rest folded under Advanced (`advanced.rs`), or, while Resolved is pressed, every field's
//! effective value and where it comes from (`resolved.rs`). New, Duplicate and Rename ask for
//! the name in one panel (`naming.rs`), refusing any key the draft's `[profiles]` already holds
//! and warning when the name overrides one of corral's built-in profiles; Rename rewrites every
//! setting that names the profile in the same draft change. Model and effort offer the values
//! other profiles of the same harness set (`offers.rs`).
//!
//! IDs: `seg-config-profiles-<name>` for a row, `field-config-profiles-search`,
//! `btn-config-new-profiles`, `btn-config-profile-presets` and its rows
//! `btn-config-profile-preset-<slug>`, `config-profile-name` with `field-config-new-profiles`,
//! `btn-config-add-profiles` (New, Duplicate) or `btn-config-rename-profiles` (Rename) and
//! `btn-config-name-cancel`; `config-profile`, `config-profile-kind`,
//! `btn-config-profile-resolved` (pressed while the table shows, `config-profile-resolved`),
//! `btn-config-profile-rename`, `btn-config-duplicate-profiles`, `btn-config-profile-more`,
//! `btn-config-profile-remove`, `config-profile-remove` with `btn-config-profile-ref-<n>`,
//! `btn-config-remove-profiles` and `btn-config-remove-cancel`; `config-profile-used-by` with
//! `btn-config-profile-use-<n>`; `config-profile-capabilities` with `btn-config-profile-set`
//! or `btn-config-profile-choose-set`; `btn-config-profile-back`,
//! `btn-config-profile-advanced`, and `seg-config-<key>-<value>`, `btn-config-<key>-unset` for
//! a model's or effort's offers.

use nsh_core::prelude::*;

use super::parts::{cell, space};
use crate::model::Form;
use crate::model::settings::form::{Entries, Field, Group, Live};
use crate::model::settings::kinds::Catalog;
use crate::model::settings::profiles::{self, Naming, Taken};
use crate::state::AppState;
use crate::ui::term;
use crate::ui::tokens::{Token, color};

mod advanced;
mod capabilities;
mod detail;
mod list;
mod naming;
mod offers;
mod presets;
mod removal;
mod resolved;
mod used_by;

/// Room from which the list stands beside the profile: points, and Cells in a terminal.
const BESIDE: f32 = 640.0;
const BESIDE_CELLS: f32 = 84.0;
/// The list's width beside the profile.
const LIST: f32 = 250.0;
const LIST_CELLS: f32 = 30.0;
/// The widest the profile's fields read at on the desktop.
const DETAIL: f32 = 600.0;
const MENU_MIN: f32 = 180.0;
const TARGET: f32 = 44.0;

/// What every part of the screen reads: the shape's profiles, the one chosen and its fields,
/// the draft's values, the names a new profile may land on, and the open name panel.
#[derive(Clone)]
struct Cx {
    names: Vec<String>,
    chosen: Option<String>,
    fields: Vec<Field>,
    live: Memo<Live>,
    taken: Memo<Taken>,
    kinds: Memo<Catalog>,
    naming: Signal<Option<Naming>>,
    typed: Signal<String>,
}

/// How the list and the profile share the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    Beside,
    /// A narrow terminal: the list, then the profile under it.
    Stacked,
    /// The list, or the chosen profile in its place.
    Alone,
}

/// The Profiles part: the name panel when open, then the list and the chosen profile as the
/// room allows.
pub(super) fn profiles(
    app: AppState,
    listed: &Entries,
    group: Option<&Group>,
    live: Memo<Live>,
) -> AnyElement {
    let form = app.form;
    let cx = Cx {
        names: listed.names.clone(),
        chosen: listed.chosen.clone(),
        fields: group.map(|group| group.fields.clone()).unwrap_or_default(),
        live,
        taken: computed(move || {
            let draft = app.settings.with(|state| state.config.view());
            app.feed.with(|feed| Taken::read(&draft, feed))
        }),
        kinds: computed(move || {
            let draft = app.settings.with(|state| state.config.view());
            app.feed.with(|feed| Catalog::read(&draft, feed))
        }),
        naming: signal(None),
        typed: signal(String::new()),
    };
    let room = signal(None::<f32>);
    let layout = computed(move || {
        let beside = match (form, room.get()) {
            (Form::Phone, _) => false,
            (Form::Desktop, width) => width.is_none_or(|width| width >= BESIDE),
            (Form::Terminal, Some(width)) => width >= term::cells(BESIDE_CELLS).0,
            (Form::Terminal, None) => term::page_columns(app) >= BESIDE_CELLS,
        };
        match (beside, form) {
            (true, _) => Layout::Beside,
            (false, Form::Terminal) => Layout::Stacked,
            (false, _) => Layout::Alone,
        }
    });
    // Back and Escape read whether the list shows with the profile; written on a change only.
    effect(move || {
        let beside = layout.get() != Layout::Alone;
        let held = app
            .settings
            .with_untracked(|state| state.config.profile_beside);
        untracked(move || {
            if held != beside {
                app.act(app.settings, move |state, _| {
                    state.config.profile_beside = beside;
                    Vec::new()
                });
            }
        });
    });
    let focused = computed(move || app.settings.with(|state| state.config.profile_focus));
    let shown = {
        let cx = cx.clone();
        dynamic(move || {
            let (layout, focused) = (layout.get(), focused.get());
            let cx = cx.clone();
            untracked(move || match (layout, cx.chosen.clone()) {
                (Layout::Beside, _) => split(app, &cx),
                (Layout::Stacked, _) => stacked(app, &cx),
                (Layout::Alone, Some(name)) if focused => detail::detail(app, &cx, name, false),
                (Layout::Alone, _) => list::list(app, &cx),
            })
        })
        .into_element()
    };
    view()
        .min_w(px(0.0))
        .on_layout(move |frame: &Bounds<Points>| {
            let width = Some(frame.size.width.0);
            if room.get_untracked() != width {
                room.set(width);
            }
        })
        .child(cell(app, profiles::NOTE, Token::Ink3, false))
        .child(space(app, 10.0))
        .child(naming::naming(app, &cx))
        .child(shown)
        .into_element()
}

/// The list beside the chosen profile, a rule between them.
fn split(app: AppState, cx: &Cx) -> AnyElement {
    let form = app.form;
    let side = match form {
        Form::Terminal => view().w(term::cells(LIST_CELLS)),
        _ => view().w(px(LIST)),
    }
    .flex_shrink_0()
    .min_w(px(0.0))
    .child(list::list(app, cx));
    let rule = match form {
        Form::Terminal => term::vrule(),
        _ => view()
            .w(px(1.0))
            .self_stretch()
            .flex_shrink_0()
            .bg(color(Token::Rule))
            .into_element(),
    };
    view()
        .flex_row()
        .items_start()
        .min_w(px(0.0))
        .gap(match form {
            Form::Terminal => term::cells(1.0),
            _ => px(18.0),
        })
        .child(side)
        .child(rule)
        .child(view().flex_1().min_w(px(0.0)).child(chosen(app, cx)))
        .into_element()
}

/// A narrow terminal's list over the chosen profile, a rule between them.
fn stacked(app: AppState, cx: &Cx) -> AnyElement {
    view()
        .min_w(px(0.0))
        .child(list::list(app, cx))
        .child(term::hrule())
        .child(chosen(app, cx))
        .into_element()
}

fn chosen(app: AppState, cx: &Cx) -> AnyElement {
    match cx.chosen.clone() {
        Some(name) => detail::detail(app, cx, name, true),
        None => view().into_element(),
    }
}

/// A panel set off from the form: outlined on a screen; a terminal's blank rows set it off.
fn boxed(app: AppState, panel: View) -> AnyElement {
    let panel = panel.min_w(px(0.0));
    match app.form {
        Form::Terminal => panel,
        _ => panel
            .p(px(12.0))
            .border_1()
            .border_color(color(Token::Rule2))
            .rounded(px(8.0)),
    }
    .into_element()
}
