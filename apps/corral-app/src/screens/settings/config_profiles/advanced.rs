//! A profile's arguments, folded under Advanced (`btn-config-profile-advanced`).

use nsh_core::prelude::*;

use super::super::config_fields::{field, on_jump};
use crate::model::Form;
use crate::model::settings::form::{Field, Live};
use crate::model::settings::profiles;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};

/// The arguments, folded under Advanced: open while a refusal names them or the last edit added
/// one of their lines, and whenever a refusal comes to name them.
pub(super) fn advanced(app: AppState, args: Field, live: Memo<Live>) -> AnyElement {
    let form = app.form;
    let path = args.path.clone();
    let named = path.clone();
    let refused = computed(move || {
        app.settings
            .with(|state| state.config.reasons_at(&named).next().is_some())
    });
    let started = app.settings.with_untracked(|state| {
        let added = state.config.added.as_ref();
        added.is_some_and(|added| added.0.starts_with(&path.0))
    });
    let open = signal(started || refused.get_untracked());
    effect(move || {
        if refused.get() {
            open.set(true);
        }
    });
    let jump_path = path.clone();
    let handle = element_ref();
    on_jump(
        app,
        move |path| *path == jump_path,
        move || open.set(true),
        handle,
    );
    let count = computed(move || live.with(|live| live.draft.lines(&path).len()));
    let toggle = dynamic(move || {
        let (shown, count) = (open.get(), count.get());
        untracked(move || {
            button_with(
                app,
                profiles::advanced(shown, count),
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
    let fields =
        dynamic(move || open.get().then(|| untracked(|| field(app, &args, live)))).into_element();
    view()
        .min_w(px(0.0))
        .gap(px(if form == Form::Terminal { 0.0 } else { 10.0 }))
        .child(view().flex_row().child(toggle))
        .child(fields)
        .into_element()
}
