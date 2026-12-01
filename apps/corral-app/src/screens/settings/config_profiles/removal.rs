//! Remove's warning: what removing changes and every use Used by lists, each a button to its
//! setting (inherited ones marked); then Remove (Remove anyway while a setting still names the
//! profile) and Cancel, the keyboard on Cancel. The settings are left for the owner: the app
//! never picks another profile, and Rename is the way to keep them working.

use nsh_core::prelude::*;

use super::super::config_fields::edit;
use super::super::parts::{button_row, cell, space};
use super::boxed;
use crate::model::Form;
use crate::model::settings::editor::{Edit, Part};
use crate::model::settings::profiles;
use crate::model::settings::{document, used_by};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button, button_with};
use crate::ui::tokens::Token;

pub(super) fn removal(app: AppState, name: String, removing: Signal<bool>) -> AnyElement {
    let form = app.form;
    let read = name.clone();
    let uses = computed(move || {
        let view = app.settings.with(|state| state.config.view());
        document::parse(&view)
            .map(|doc| app.feed.with(|feed| used_by::used_by(&doc, feed, &read)))
            .unwrap_or_default()
    });
    let body = dynamic(move || {
        let uses = uses.get();
        let name = name.clone();
        untracked(move || {
            let named = uses.iter().filter(|usage| !usage.inherited).count();
            let mut lines =
                vec![cell(app, profiles::removal(&name, named), Token::Ink, false).into_element()];
            for (at, usage) in uses.iter().enumerate() {
                let key = usage.key.clone();
                lines.push(
                    view()
                        .flex_row()
                        .child(button(
                            app,
                            profiles::use_words(&usage.label, usage.inherited),
                            ButtonKind::Quiet,
                            format!("btn-config-profile-ref-{at}"),
                            move || {
                                let key = key.clone();
                                app.act(app.settings, move |state, _| state.show_config(&key));
                            },
                        ))
                        .into_element(),
                );
            }
            let safe = element_ref();
            after_answer(move || safe.focus());
            let gone = name.clone();
            let remove = button_with(
                app,
                if named == 0 {
                    profiles::REMOVE
                } else {
                    profiles::REMOVE_ANYWAY
                },
                ButtonKind::Ghost,
                ButtonOptions {
                    danger: true,
                    ..ButtonOptions::default()
                },
                "btn-config-remove-profiles",
                move || {
                    edit(app, Edit::RemoveEntry(Part::Profiles, gone.clone()));
                },
            );
            let cancel = button_with(
                app,
                profiles::CANCEL,
                ButtonKind::Quiet,
                ButtonOptions {
                    focus: Some(safe),
                    ..ButtonOptions::default()
                },
                "btn-config-remove-cancel",
                move || removing.set(false),
            );
            lines.push(button_row(app, vec![remove, cancel]));
            view()
                .min_w(px(0.0))
                .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
                .children(lines)
                .into_element()
        })
    })
    .into_element();
    let panel = view()
        .test_id("config-profile-remove")
        .role(AccessibilityRole::Group)
        .label(profiles::REMOVE)
        .child(body);
    view()
        .min_w(px(0.0))
        .child(space(app, 8.0))
        .child(boxed(app, panel))
        .into_element()
}
