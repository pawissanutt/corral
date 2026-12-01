//! What the profile can use. A Pi profile with a capability set: the set (a button to it), its
//! MCP servers, skills, hosted tools, web and children or that it has no `task` tool. A Pi
//! profile without one: a warning saying what it loses, with Choose a set, which focuses the
//! config field. Any other runtime: that capability sets do not apply to it.

use nsh_core::prelude::*;

use super::super::parts::{button_row, cell};
use super::Cx;
use crate::model::Form;
use crate::model::settings::document::{self, Path};
use crate::model::settings::kinds::Kind;
use crate::model::settings::profiles;
use crate::model::settings::resolved::{self, Capabilities};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::term;
use crate::ui::tokens::{Token, color};

/// What the line says, read from the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    NotPi(Option<Kind>),
    NoSet,
    Set(Capabilities),
}

/// `shows_resolved` is the Resolved toggle, which Choose a set turns off so the field shows.
pub(super) fn capabilities(
    app: AppState,
    cx: &Cx,
    name: &str,
    shows_resolved: Signal<bool>,
) -> AnyElement {
    let form = app.form;
    let kinds = cx.kinds;
    let read = name.to_owned();
    let shown = computed(move || {
        let kind = kinds.with(|kinds| kinds.profile(&read));
        if kind != Some(Kind::Pi) {
            return Shown::NotPi(kind);
        }
        let view = app.settings.with(|state| state.config.view());
        let caps = document::parse(&view)
            .map(|doc| resolved::capabilities(&doc, &read))
            .unwrap_or_default();
        if caps.config.is_none() {
            Shown::NoSet
        } else {
            Shown::Set(caps)
        }
    });
    let name = name.to_owned();
    let body = dynamic(move || {
        let shown = shown.get();
        let name = name.clone();
        untracked(move || match shown {
            Shown::NotPi(kind) => line(
                app,
                cell(app, profiles::not_pi(kind), Token::Ink3, false).into_element(),
            ),
            Shown::NoSet => no_set(app, &name, shows_resolved),
            Shown::Set(caps) => set(app, caps),
        })
    })
    .into_element();
    view()
        .test_id("config-profile-capabilities")
        .min_w(px(0.0))
        .when(form != Form::Terminal, |line| line.gap(px(4.0)))
        .child(body)
        .into_element()
}

/// The caption, then what follows it on one wrapping line.
fn line(app: AppState, rest: AnyElement) -> AnyElement {
    let form = app.form;
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .min_w(px(0.0))
        .gap(match form {
            Form::Terminal => term::cells(1.0),
            _ => px(8.0),
        })
        .child(cell(app, profiles::CAPABILITIES, Token::Ink2, true))
        .child(rest)
        .into_element()
}

fn set(app: AppState, caps: Capabilities) -> AnyElement {
    let words = profiles::capability_words(&caps);
    let config = caps.config.unwrap_or_default();
    let key = Path::of(&["configs", &config]);
    let chip = button_with(
        app,
        config,
        ButtonKind::Ghost,
        ButtonOptions {
            compact: true,
            ..ButtonOptions::default()
        },
        "btn-config-profile-set",
        move || {
            let key = key.clone();
            app.act(app.settings, move |state, _| state.show_config(&key));
        },
    );
    view()
        .min_w(px(0.0))
        .child(line(app, chip))
        .child(cell(app, words, Token::Ink2, false))
        .into_element()
}

fn no_set(app: AppState, name: &str, shows_resolved: Signal<bool>) -> AnyElement {
    let form = app.form;
    let key = Path::entry("profiles", name, "config");
    let choose = button_with(
        app,
        profiles::CHOOSE_SET,
        ButtonKind::Ghost,
        ButtonOptions::default(),
        "btn-config-profile-choose-set",
        move || {
            shows_resolved.set(false);
            let key = key.clone();
            app.act(app.settings, move |state, _| state.show_config(&key));
        },
    );
    let note = view()
        .role(AccessibilityRole::Group)
        .label(profiles::CAPABILITIES)
        .min_w(px(0.0))
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(cell(
            app,
            format!("! {}", profiles::NO_SET),
            Token::Held,
            false,
        ))
        .child(button_row(app, vec![choose]));
    match form {
        Form::Terminal => note.into_element(),
        _ => note
            .p(px(10.0))
            .border_1()
            .border_color(color(Token::Held))
            .rounded(px(8.0))
            .into_element(),
    }
}
