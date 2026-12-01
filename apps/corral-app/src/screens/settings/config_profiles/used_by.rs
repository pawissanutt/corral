//! Used by, always under the profile's head: a chip per setting that uses the profile (startup
//! roles, the workspace default, projects, routing rules, capability sets' children and
//! reviewers, profiles extending it, automations), inherited uses marked, each opening its
//! setting; or that nothing uses it yet.

use nsh_core::prelude::*;

use super::super::parts::cell;
use crate::model::Form;
use crate::model::settings::{document, profiles, used_by as uses};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::term;
use crate::ui::tokens::Token;

pub(super) fn used_by(app: AppState, name: &str) -> AnyElement {
    let form = app.form;
    let read = name.to_owned();
    let found = computed(move || {
        let view = app.settings.with(|state| state.config.view());
        document::parse(&view)
            .map(|doc| app.feed.with(|feed| uses::used_by(&doc, feed, &read)))
            .unwrap_or_default()
    });
    let chips = dynamic(move || {
        let found = found.get();
        untracked(move || {
            if found.is_empty() {
                return cell(app, profiles::UNUSED, Token::Ink3, false).into_element();
            }
            let chips = found.into_iter().enumerate().map(|(at, usage)| {
                let key = usage.key;
                button_with(
                    app,
                    profiles::use_words(&usage.label, usage.inherited),
                    ButtonKind::Ghost,
                    ButtonOptions {
                        compact: true,
                        ..ButtonOptions::default()
                    },
                    format!("btn-config-profile-use-{at}"),
                    move || {
                        let key = key.clone();
                        app.act(app.settings, move |state, _| state.show_config(&key));
                    },
                )
            });
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .min_w(px(0.0))
                .gap_x(match form {
                    Form::Terminal => term::cells(2.0),
                    _ => px(6.0),
                })
                .gap_y(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
                .children(chips.collect::<Vec<_>>())
                .into_element()
        })
    })
    .into_element();
    view()
        .test_id("config-profile-used-by")
        .role(AccessibilityRole::Group)
        .label(profiles::USED_BY)
        .min_w(px(0.0))
        .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
        .child(cell(app, profiles::USED_BY, Token::Ink2, true))
        .child(chips)
        .into_element()
}
