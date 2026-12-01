//! The chosen profile: the way back when it stands alone, its head (name, Resolved, Rename,
//! Duplicate, More), its kind, the refusal's reasons about it, the Remove warning while open,
//! what uses it, its capabilities, then its basic fields with Advanced folded under them, or
//! the Resolved table in their place.

use nsh_base::{menu, menu_item};
use nsh_core::prelude::*;

use super::super::config_fields::field;
use super::super::parts::{button_row, cell, space};
use super::{Cx, DETAIL, MENU_MIN, TARGET};
use super::{advanced, capabilities, offers, removal, resolved, used_by};
use crate::model::Form;
use crate::model::settings::document::Path;
use crate::model::settings::form::{Field, Kind};
use crate::model::settings::profiles::{self, Naming, key_of};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button, menu_trigger};
use crate::ui::kit::filters::{self, Size};
use crate::ui::kit::overlay::counted;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color};

pub(super) fn detail(app: AppState, cx: &Cx, name: String, wide: bool) -> AnyElement {
    let form = app.form;
    let removing = signal(false);
    let shows_resolved = signal(false);
    let mut parts = Vec::new();
    if !wide {
        parts.push(button_row(
            app,
            vec![button(
                app,
                format!("‹ {}", profiles::BACK),
                ButtonKind::Quiet,
                "btn-config-profile-back",
                move || {
                    app.act(app.settings, |state, _| {
                        state.config.profile_focus = false;
                        Vec::new()
                    });
                },
            )],
        ));
        parts.push(space(app, 6.0));
    }
    parts.push(head(app, cx, &name, removing, shows_resolved));
    let kinds = cx.kinds;
    let read = name.clone();
    let runs = computed(move || kinds.with(|kinds| profiles::kind_words(kinds.profile(&read))));
    parts.push(
        dynamic(move || {
            let words = runs.get();
            untracked(move || {
                cell(app, words, Token::Ink2, false)
                    .test_id("config-profile-kind")
                    .into_element()
            })
        })
        .into_element(),
    );
    parts.push(entry_reasons(app, &name));
    let gone = name.clone();
    let warning = dynamic(move || {
        let name = removing.get().then(|| gone.clone())?;
        Some(untracked(move || removal::removal(app, name, removing)))
    });
    parts.push(warning.into_element());
    parts.push(space(app, 8.0));
    parts.push(used_by::used_by(app, &name));
    parts.push(space(app, 6.0));
    parts.push(capabilities::capabilities(app, cx, &name, shows_resolved));
    parts.push(space(app, 10.0));
    let body = {
        let (cx, name) = (cx.clone(), name.clone());
        dynamic(move || {
            let table = shows_resolved.get();
            let (cx, name) = (cx.clone(), name.clone());
            untracked(move || {
                if table {
                    resolved::table(app, &name)
                } else {
                    fields(app, &cx, &name)
                }
            })
        })
        .into_element()
    };
    parts.push(body);
    parts.push(super::super::config::acp::probe(app, &name));
    view()
        .test_id("config-profile")
        .min_w(px(0.0))
        .when(form == Form::Desktop, |detail| detail.max_w(px(DETAIL)))
        .children(parts)
        .into_element()
}

/// The basic fields in their order, then Advanced folding the rest; a key the shape does not
/// list (one the profile's kind does not take and the draft does not set) is left out.
fn fields(app: AppState, cx: &Cx, name: &str) -> AnyElement {
    let form = app.form;
    let pick = |keys: &[&str]| -> Vec<Field> {
        keys.iter()
            .filter_map(|key| {
                cx.fields
                    .iter()
                    .find(|shape| key_of(shape) == Some(*key))
                    .cloned()
            })
            .collect()
    };
    let basic: Vec<AnyElement> = pick(&profiles::BASIC)
        .iter()
        .map(|shape| one(app, cx, shape, name))
        .collect();
    let gap = match form {
        Form::Terminal => term::rows(1.0),
        _ => px(14.0),
    };
    view()
        .min_w(px(0.0))
        .gap(gap)
        .children(basic)
        .child(advanced::advanced(app, cx, name, pick(&profiles::ADVANCED)))
        .into_element()
}

/// One field: model and effort with their offers (legacy fields only), a fallback the kind does
/// not take as something to clear, any other through the shared renderer.
pub(super) fn one(app: AppState, cx: &Cx, shape: &Field, name: &str) -> AnyElement {
    match key_of(shape) {
        Some(key @ ("model" | "effort")) if shape.note.is_none() => offers::chosen_field(
            app,
            cx,
            shape,
            name,
            if key == "model" { "model" } else { "effort" },
        ),
        Some("fallback") if shape.kind == Kind::Text => {
            super::super::config::acp::clear_fallback(app, shape, cx.live)
        }
        _ => field(app, shape, cx.live),
    }
}

/// The profile's name, then Resolved, Rename, Duplicate and its More menu.
fn head(
    app: AppState,
    cx: &Cx,
    name: &str,
    removing: Signal<bool>,
    shows_resolved: Signal<bool>,
) -> AnyElement {
    let form = app.form;
    let (naming, typed, taken) = (cx.naming, cx.typed, cx.taken);
    let title = cell(app, name.to_owned(), Token::Ink, true)
        .role(AccessibilityRole::Header)
        .when(form != Form::Terminal, |title| title.text_size(px(15.0)));
    let resolved = filters::option(
        app,
        Size::Small,
        profiles::RESOLVED.into(),
        None,
        move || shows_resolved.get(),
        "btn-config-profile-resolved".into(),
        move || shows_resolved.update(|on| *on = !*on),
    );
    let renamed = name.to_owned();
    let rename = button(
        app,
        profiles::RENAME,
        ButtonKind::Ghost,
        "btn-config-profile-rename",
        move || {
            let making = Naming::Rename(renamed.clone());
            typed.set(taken.with_untracked(|taken| making.initial(taken)));
            naming.set(Some(making));
        },
    );
    let copied = name.to_owned();
    let duplicate = button(
        app,
        profiles::DUPLICATE,
        ButtonKind::Ghost,
        "btn-config-duplicate-profiles",
        move || {
            let making = Naming::Duplicate(copied.clone());
            typed.set(taken.with_untracked(|taken| making.initial(taken)));
            naming.set(Some(making));
        },
    );
    let actions = button_row(
        app,
        vec![resolved, rename, duplicate, more(app, name, removing)],
    );
    // A terminal's narrow column puts the actions under the name.
    if form == Form::Terminal {
        return view()
            .min_w(px(0.0))
            .child(title)
            .child(actions)
            .into_element();
    }
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .child(view().flex_1().min_w(px(120.0)).child(title))
        .child(actions)
        .into_element()
}

/// The profile's quiet More menu: Remove, which asks first.
fn more(app: AppState, name: &str, removing: Signal<bool>) -> AnyElement {
    let form = app.form;
    let phone = form == Form::Phone;
    let words = text(profiles::REMOVE_MENU)
        .number_of_lines(1u32)
        .text_color(color(Token::Fail))
        .when(form != Form::Terminal, |words| {
            words
                .font_family(FONT_TEXT)
                .text_size(px(if phone { 16.0 } else { 12.5 }))
        });
    let content = match form {
        Form::Terminal => view().h(term::rows(1.0)).px(term::cells(1.0)),
        _ => view()
            .min_h(px(if phone { TARGET + 4.0 } else { 28.0 }))
            .px(px(if phone { 18.0 } else { 12.0 })),
    }
    .flex_row()
    .items_center()
    .child(words);
    menu()
        .popup_style(move |s| {
            let s = s
                .bg(color(Token::Surface))
                .border_1()
                .border_color(color(Token::Rule2));
            match form {
                Form::Desktop => s
                    .min_w(px(MENU_MIN))
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .shadow_lg()
                    .shadow_color(color(Token::Shell)),
                Form::Phone => s.rounded_t(px(14.0)).pt(px(8.0)).pb(px(24.0)),
                Form::Terminal => s.min_w(term::cells(20.0)),
            }
        })
        .backdrop_style(|s| s.bg(color(Token::Shell).opacity(0.5)))
        .on_open_change(counted(app))
        .trigger(menu_trigger(
            app,
            profiles::MORE,
            format!("More for {name}"),
            "btn-config-profile-more",
        ))
        .child(
            menu_item()
                .accessibility_label(profiles::REMOVE_MENU)
                .on_select(move || removing.set(true))
                .cursor_pointer()
                .hover(|s| s.bg(color(Token::Hover)))
                .focus(|s| s.bg(color(Token::Hover)))
                .child(content.test_id("btn-config-profile-remove")),
        )
        .into_element()
}

/// The refusal's reasons about the profile itself.
fn entry_reasons(app: AppState, name: &str) -> AnyElement {
    let anchor = Path::of(&["profiles", name]);
    let reasons = computed(move || {
        app.settings.with(|state| {
            state
                .config
                .reasons_at(&anchor)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    });
    dynamic(move || {
        let reasons = reasons.get();
        untracked(move || {
            view()
                .min_w(px(0.0))
                .children(
                    reasons
                        .into_iter()
                        .map(|reason| cell(app, reason, Token::Fail, false).into_element()),
                )
                .into_element()
        })
    })
    .into_element()
}
