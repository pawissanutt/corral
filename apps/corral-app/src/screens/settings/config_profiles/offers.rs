//! A model or effort with the values other profiles of the same harness set, one press each,
//! and Use harness default.

use nsh_core::prelude::*;

use super::super::config_fields::{edit, field, row};
use super::super::parts::cell;
use super::Cx;
use crate::model::Form;
use crate::model::settings::document::Path;
use crate::model::settings::editor::Edit;
use crate::model::settings::form::Field;
use crate::model::settings::profiles;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::tokens::Token;

/// A model or effort: the shape's free-text field with its note, what it inherits unset and the
/// refusal's reasons; under it the values other profiles of this harness set, one press each,
/// and Use harness default, which unsets it. The offers ignore this profile's own value, so
/// picking or typing one never redraws them and the keyboard stays where it was.
pub(super) fn chosen_field(
    app: AppState,
    cx: &Cx,
    shape: &Field,
    name: &str,
    key: &'static str,
) -> AnyElement {
    let live = cx.live;
    let shown = Field {
        note: Some(profiles::field_note(key)),
        ..shape.clone()
    };
    let (names, profile, path) = (cx.names.clone(), name.to_owned(), shape.path.clone());
    let offered =
        computed(move || live.with(|live| profiles::offers(&live.draft, &names, &profile, key)));
    let offers = dynamic(move || {
        let values = offered.get();
        let path = path.clone();
        untracked(move || offer_row(app, &path, key, values))
    })
    .into_element();
    view()
        .min_w(px(0.0))
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(field(app, &shown, live))
        .child(row(app, "", offers))
        .into_element()
}

/// The offered values under their caption, then Use harness default.
fn offer_row(app: AppState, path: &Path, key: &'static str, values: Vec<String>) -> AnyElement {
    let form = app.form;
    let mut parts: Vec<AnyElement> = Vec::new();
    if !values.is_empty() {
        parts.push(cell(app, profiles::offers_caption(key), Token::Ink3, false).into_element());
    }
    for value in values {
        let picked = path.clone();
        let id = format!("seg-config-{path}-{value}");
        parts.push(button(
            app,
            value.clone(),
            ButtonKind::Ghost,
            id,
            move || edit(app, Edit::Text(picked.clone(), value.clone())),
        ));
    }
    let unset = path.clone();
    parts.push(button(
        app,
        profiles::HARNESS_DEFAULT,
        ButtonKind::Quiet,
        format!("btn-config-{path}-unset"),
        move || edit(app, Edit::Text(unset.clone(), String::new())),
    ));
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .min_w(px(0.0))
        .gap(px(match form {
            Form::Terminal => 8.0,
            _ => 6.0,
        }))
        .role(AccessibilityRole::Group)
        .label(profiles::offers_caption(key))
        .children(parts)
        .into_element()
}
