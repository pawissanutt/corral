//! The name a new, duplicated or renamed profile takes: the field, why the name cannot be used
//! or the built-in profile it overrides, and the button that makes it, which says so (for a
//! rename, how many settings it updates). Enter makes it too.

use nsh_core::element::color as for_appearance;
use nsh_core::prelude::*;

use super::super::parts::{button_row, cell, space};
use super::{Cx, TARGET, boxed};
use crate::model::Form;
use crate::model::settings::editor::{Edit, Part};
use crate::model::settings::profiles::{self, Check, Naming, Taken};
use crate::model::settings::{document, used_by};
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button, button_with};
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color};

/// The name panel while New, Duplicate or Rename has opened it.
pub(super) fn naming(app: AppState, cx: &Cx) -> AnyElement {
    let (naming, typed, taken) = (cx.naming, cx.typed, cx.taken);
    dynamic(move || {
        let making = naming.get()?;
        Some(untracked(move || panel(app, making, taken, naming, typed)))
    })
    .into_element()
}

/// What the typed name lands on, and for a rename how many settings it rewrites: a name the
/// new-profile checks let through is still refused when the engine could not read it.
fn checked(app: AppState, making: &Naming, taken: &Taken, typed: &str) -> (Check, usize) {
    let check = taken.check(typed);
    let Naming::Rename(from) = making else {
        return (check, 0);
    };
    let view = app.settings.with(|state| state.config.view());
    let Ok(doc) = document::parse(&view) else {
        return (check, 0);
    };
    let named = app.feed.with(|feed| used_by::used_by(&doc, feed, from));
    let writes = named.iter().filter(|usage| !usage.inherited).count();
    if check.ready() && used_by::rename(&doc, from, typed.trim()).is_none() {
        return (Check::Refused(profiles::RENAME_CHARS.into()), writes);
    }
    (check, writes)
}

fn panel(
    app: AppState,
    making: Naming,
    taken: Memo<Taken>,
    naming: Signal<Option<Naming>>,
    typed: Signal<String>,
) -> AnyElement {
    let form = app.form;
    let check = {
        let making = making.clone();
        computed(move || {
            typed.with(|typed| taken.with(|taken| checked(app, &making, taken, typed)))
        })
    };
    let create = {
        let making = making.clone();
        move || {
            let name = typed.get_untracked().trim().to_owned();
            if !check.with_untracked(|(check, _)| check.ready()) {
                return;
            }
            naming.set(None);
            typed.set(String::new());
            let change = match &making {
                Naming::New => Edit::AddEntry(Part::Profiles, name),
                Naming::Duplicate(from) => Edit::DuplicateProfile {
                    from: from.clone(),
                    name,
                },
                Naming::Rename(from) => {
                    app.rename_profile(from.clone(), name);
                    return;
                }
            };
            app.act(app.settings, move |state, _| {
                // A search the new name does not match would hide what was just made.
                state.config.profile_query.clear();
                state.edit_config(change)
            });
        }
    };
    let id = match making {
        Naming::Rename(_) => "btn-config-rename-profiles",
        Naming::New | Naming::Duplicate(_) => "btn-config-add-profiles",
    };
    let confirm = {
        let (create, making) = (create.clone(), making.clone());
        dynamic(move || {
            let (check, writes) = check.get();
            let (create, action) = (create.clone(), making.action(&check, writes));
            untracked(move || {
                button_with(
                    app,
                    action,
                    ButtonKind::Primary,
                    ButtonOptions {
                        disabled: !check.ready(),
                        ..ButtonOptions::default()
                    },
                    id,
                    create,
                )
            })
        })
        .into_element()
    };
    let cancel = button(
        app,
        profiles::CANCEL,
        ButtonKind::Quiet,
        "btn-config-name-cancel",
        move || {
            naming.set(None);
            typed.set(String::new());
        },
    );
    let warning = dynamic(move || {
        let (words, token) = match check.get().0 {
            Check::Refused(words) => (words, Token::Fail),
            Check::Overrides(words) => (words, Token::Held),
            Check::Empty | Check::Free => return None,
        };
        Some(untracked(move || {
            cell(app, words, token, false).into_element()
        }))
    })
    .into_element();
    let panel = view()
        .test_id("config-profile-name")
        .role(AccessibilityRole::Group)
        .label(making.title())
        .gap(px(if form == Form::Terminal { 0.0 } else { 8.0 }))
        .child(cell(app, making.title(), Token::Ink, true))
        .child(name_field(app, typed, create))
        .child(warning)
        .child(button_row(app, vec![confirm, cancel]));
    view()
        .min_w(px(0.0))
        .child(boxed(app, panel))
        .child(space(app, 12.0))
        .into_element()
}

/// The name's field, taking the keyboard focus as the panel opens; Enter submits.
fn name_field(app: AppState, typed: Signal<String>, submit: impl Fn() + 'static) -> AnyElement {
    let form = app.form;
    let handle = element_ref();
    after_answer(move || handle.focus());
    let field = copyable_input(app, Some(handle), move || typed.get())
        .test_id("field-config-new-profiles")
        .label(profiles::NAME_LABEL)
        .placeholder(profiles::NAME_LABEL)
        .on_change(move |text: &str| typed.set(text.to_owned()))
        .on_submit(move |_: &str| submit())
        .auto_correct(false)
        .auto_capitalize(AutoCapitalize::None)
        .min_w(px(0.0))
        .text_color(color(Token::Ink))
        .placeholder_color(move || for_appearance(color(Token::Ink4)))
        .caret_color(move || for_appearance(color(Token::Ink)))
        .selection_color(move || for_appearance(color(Token::Sel)))
        .bg(AdaptiveColor::TRANSPARENT)
        .border_1()
        .border_color(color(Token::Rule2))
        .focus(|s| s.border_color(color(Token::Focus)));
    match form {
        Form::Terminal => field.h(term::rows(1.0)).px(term::cells(1.0)).into_element(),
        Form::Desktop => field
            .font_family(FONT_TEXT)
            .text_size(px(13.0))
            .h(px(30.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .into_element(),
        Form::Phone => field
            .font_family(FONT_TEXT)
            .text_size(px(16.0))
            .min_h(px(TARGET))
            .px(px(12.0))
            .rounded(px(10.0))
            .into_element(),
    }
}
