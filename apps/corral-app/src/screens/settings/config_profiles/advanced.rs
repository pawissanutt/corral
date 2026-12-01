//! A profile's advanced fields (extends, mode, fallback, service tier, arguments), folded
//! under Advanced (`btn-config-profile-advanced`), which counts the ones the profile sets and
//! the ones it inherits from the profile it extends.

use nsh_core::prelude::*;

use super::super::config_fields::on_jump;
use super::{Cx, detail};
use crate::model::Form;
use crate::model::settings::document::Path;
use crate::model::settings::form::Field;
use crate::model::settings::profiles;
use crate::model::settings::resolved::resolve;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::term;

/// The fields, folded: open while a refusal names one of them or the last edit added to one,
/// and whenever a refusal or a jump comes to name one.
pub(super) fn advanced(app: AppState, cx: &Cx, name: &str, fields: Vec<Field>) -> AnyElement {
    let form = app.form;
    if fields.is_empty() {
        return view().into_element();
    }
    let paths: Vec<Path> = fields.iter().map(|shape| shape.path.clone()).collect();
    let under =
        move |path: &Path, paths: &[Path]| paths.iter().any(|held| path.0.starts_with(&held.0));
    let named = paths.clone();
    let refused = computed(move || {
        app.settings.with(|state| {
            state
                .config
                .reasons
                .iter()
                .any(|reason| reason.at.as_ref().is_some_and(|at| under(at, &named)))
        })
    });
    let started = app.settings.with_untracked(|state| {
        let added = state.config.added.as_ref();
        added.is_some_and(|added| under(added, &paths))
    });
    let open = signal(started || refused.get_untracked());
    effect(move || {
        if refused.get() {
            open.set(true);
        }
    });
    let jumps = paths.clone();
    let handle = element_ref();
    on_jump(
        app,
        move |path| under(path, &jumps),
        move || open.set(true),
        handle,
    );
    let read = name.to_owned();
    let counts = computed(move || {
        app.settings.with(|state| {
            app.feed
                .with(|feed| profiles::advanced_counts(&resolve(&state.config, feed, &read)))
        })
    });
    let toggle = dynamic(move || {
        let (shown, (set, inherited)) = (open.get(), counts.get());
        untracked(move || {
            button_with(
                app,
                profiles::advanced(shown, set, inherited),
                ButtonKind::Quiet,
                ButtonOptions {
                    focus: Some(handle),
                    ..ButtonOptions::default()
                },
                "btn-config-profile-advanced",
                move || {
                    open.update(|open| *open = !*open);
                    after_answer(move || handle.focus());
                },
            )
        })
    })
    .into_element();
    let (cx, name) = (cx.clone(), name.to_owned());
    let gap = match form {
        Form::Terminal => term::rows(1.0),
        _ => px(14.0),
    };
    let shown = dynamic(move || {
        open.get().then(|| {
            untracked(|| {
                view()
                    .min_w(px(0.0))
                    .gap(gap)
                    .children(
                        fields
                            .iter()
                            .map(|shape| detail::one(app, &cx, shape, &name))
                            .collect::<Vec<_>>(),
                    )
                    .into_element()
            })
        })
    })
    .into_element();
    view()
        .min_w(px(0.0))
        .gap(px(if form == Form::Terminal { 0.0 } else { 10.0 }))
        .child(view().flex_row().child(toggle))
        .child(shown)
        .into_element()
}
