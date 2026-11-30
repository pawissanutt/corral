//! ACP settings inside the session Details panel: clean display names paired with subtle
//! monospace raw IDs, full-width non-overflowing dropdown triggers, and quiet lock notices only
//! when options cannot be changed.
//! test ids `details-acp-options`, `acp-option-<i>`, `acp-option-<i>-<j>`.

use nsh_base::{menu, menu_item};
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::session::{AcpOption, AcpOptions};
use crate::model::text::span;
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::menu_trigger;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::notice::notice;
use crate::ui::kit::overlay::counted;
use crate::ui::kit::text::{dim, h3, mono};
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color};

use super::super::super::run;
use super::super::cards;
use super::super::header::popup;
use super::inset;

const PHONE_TARGET: f32 = 44.0;

/// The unfolded body of the ACP Details section.
pub(super) fn body(app: AppState, settings: &AcpOptions) -> AnyElement {
    let form = app.form;
    let terminal = form == Form::Terminal;
    let status = (settings.locked || settings.options.is_empty())
        .then(|| notice(app, Hue::Held, &vec![span(settings.status.clone())], None));
    let rows = (!settings.options.is_empty()).then(|| {
        view()
            .gap(px(if terminal { 0.0 } else { 10.0 }))
            .children(
                settings
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, option)| field(app, i, option))
                    .collect::<Vec<_>>(),
            )
            .into_element()
    });
    let requested = (!settings.requested.is_empty()).then(|| {
        view()
            .gap(px(if terminal { 0.0 } else { 2.0 }))
            .children(
                settings
                    .requested
                    .iter()
                    .map(|line| cards::quiet(form, line.clone()).into_element())
                    .collect::<Vec<_>>(),
            )
            .into_element()
    });
    let receipts = (!settings.receipts.is_empty()).then(|| {
        view()
            .gap(px(if terminal { 0.0 } else { 3.0 }))
            .child(h3(
                app,
                "Permission receipts",
                Some(settings.receipts.len().to_string()),
            ))
            .children(
                settings
                    .receipts
                    .iter()
                    .map(|receipt| cards::quiet(form, receipt.clone()).into_element())
                    .collect::<Vec<_>>(),
            )
            .into_element()
    });
    inset(
        app,
        view()
            .test_id("details-acp-options")
            .gap(px(if terminal { 0.0 } else { 8.0 }))
            .pb(px(if terminal { 0.0 } else { 8.0 }))
            .children(status)
            .children(rows)
            .children(requested)
            .children(receipts),
    )
}

fn field(app: AppState, i: usize, option: &AcpOption) -> AnyElement {
    let form = app.form;
    let editable = option.values.iter().any(|value| value.action.is_some());
    if form == Form::Terminal {
        return terminal_field(app, i, option, editable);
    }
    let head = field_head(app, option);
    let face = select_face(app, i, option, editable);
    if !editable {
        return view()
            .min_w(px(0.0))
            .gap(px(4.0))
            .child(head)
            .child(face)
            .into_element();
    }
    let mut picker = menu()
        .popup_style(popup(form))
        .on_open_change(counted(app))
        .trigger(face);
    for (j, value) in option.values.iter().enumerate() {
        let current = value.current;
        if value.action.is_none() && !current {
            continue;
        }
        let action = value.action.clone();
        let show_id = !value.raw_id.is_empty() && value.raw_id != value.label;
        let spoken = if show_id {
            format!("{} ({})", value.label, value.raw_id)
        } else {
            value.label.clone()
        };
        let check = text(if current { "✓" } else { " " })
            .flex_shrink_0()
            .w(px(14.0))
            .font_family(FONT_TEXT)
            .text_size(px(12.0))
            .font_weight(FontWeight::BOLD)
            .text_color(color(Token::Ink));
        let top = view()
            .flex_row()
            .items_baseline()
            .gap(px(8.0))
            .min_w(px(0.0))
            .child(
                text(value.label.clone())
                    .number_of_lines(1u32)
                    .truncate()
                    .flex_1()
                    .min_w(px(0.0))
                    .font_family(FONT_TEXT)
                    .text_size(px(if form == Form::Phone { 14.5 } else { 12.5 }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(Token::Ink)),
            )
            .children(show_id.then(|| {
                text(value.raw_id.clone())
                    .number_of_lines(1u32)
                    .truncate()
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .font_family(FONT_MONO)
                    .text_size(px(10.5))
                    .text_color(color(Token::Ink4))
            }));
        let body = view()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(2.0))
            .child(top)
            .children(
                value
                    .description
                    .clone()
                    .map(|desc| dim(app, desc).number_of_lines(2u32)),
            );
        picker = picker.child(
            menu_item()
                .checked(Some(current))
                .accessibility_label(spoken)
                .on_select(move || {
                    if let Some(action) = &action {
                        run(app, action.clone());
                    }
                })
                .cursor_pointer()
                .hover(|s| s.bg(color(Token::Hover)))
                .focus(|s| s.bg(color(Token::Hover)))
                .child(
                    view()
                        .test_id(&format!("acp-option-{i}-{j}"))
                        .flex_row()
                        .items_start()
                        .gap(px(6.0))
                        .min_w(px(0.0))
                        .when(form == Form::Phone, |row| {
                            row.min_h(px(PHONE_TARGET)).py(px(8.0)).px(px(14.0))
                        })
                        .when(form == Form::Desktop, |row| {
                            row.py(px(6.0)).px(px(10.0)).rounded(px(5.0))
                        })
                        .when(current, |row| row.bg(color(Token::Sel)))
                        .child(check)
                        .child(body),
                ),
        );
    }
    view()
        .min_w(px(0.0))
        .gap(px(4.0))
        .child(head)
        .child(view().min_w(px(0.0)).w_full().child(picker))
        .into_element()
}

fn field_head(app: AppState, option: &AcpOption) -> AnyElement {
    let phone = app.form == Form::Phone;
    let show_key = !option.raw_id.is_empty() && option.raw_id != option.label;
    let key_badge = show_key.then(|| {
        view()
            .flex_shrink_0()
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(color(Token::BgSunk))
            .border_1()
            .border_color(color(Token::Rule))
            .child(
                text(option.raw_id.clone())
                    .number_of_lines(1u32)
                    .font_family(FONT_MONO)
                    .text_size(px(if phone { 11.5 } else { 10.5 }))
                    .text_color(color(Token::Ink4)),
            )
    });
    let diff = option.startup_diff.as_ref().map(|diff| {
        text(diff.clone())
            .number_of_lines(1u32)
            .truncate()
            .flex_shrink(1.0)
            .min_w(px(0.0))
            .font_family(FONT_MONO)
            .text_size(px(if phone { 11.5 } else { 10.5 }))
            .text_color(hue_ink(Hue::Held))
    });
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .child(
            text(option.label.clone())
                .number_of_lines(1u32)
                .truncate()
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .font_family(FONT_TEXT)
                .text_size(px(if phone { 13.0 } else { 11.5 }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(Token::Ink2)),
        )
        .children(key_badge)
        .child(view().flex_1().min_w(px(0.0)))
        .children(diff)
        .into_element()
}

fn select_face(app: AppState, i: usize, option: &AcpOption, editable: bool) -> AnyElement {
    let phone = app.form == Form::Phone;
    let show_id = !option.current_id.is_empty() && option.current_id != option.current;
    let spoken = if show_id {
        format!(
            "Change {}: {} ({})",
            option.label, option.current, option.current_id
        )
    } else {
        format!("Change {}: {}", option.label, option.current)
    };
    let text_col = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(1.0))
        .child(
            text(option.current.clone())
                .number_of_lines(1u32)
                .truncate()
                .min_w(px(0.0))
                .font_family(FONT_TEXT)
                .text_size(px(if phone { 14.5 } else { 12.5 }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(Token::Ink)),
        )
        .children(show_id.then(|| {
            text(option.current_id.clone())
                .number_of_lines(1u32)
                .truncate()
                .min_w(px(0.0))
                .font_family(FONT_MONO)
                .text_size(px(if phone { 12.0 } else { 11.0 }))
                .text_color(color(Token::Ink4))
        }));
    let chevron = view()
        .flex_shrink_0()
        .rotate(deg(90.0))
        .accessibility_elements_hidden(true)
        .child(icon(
            Icon::Chevron,
            if phone { 14.0 } else { 12.0 },
            color(Token::Ink3),
        ));
    let mut row = view()
        .test_id(&format!("acp-option-{i}"))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .min_w(px(0.0))
        .overflow_hidden()
        .px(px(if phone { 12.0 } else { 10.0 }))
        .py(px(if phone { 8.0 } else { 6.0 }))
        .when(phone, |r| r.min_h(px(PHONE_TARGET)).rounded(px(9.0)))
        .when(!phone, |r| r.min_h(px(36.0)).rounded(px(7.0)))
        .bg(color(Token::BgSunk))
        .border_1()
        .border_color(color(Token::Rule2))
        .child(text_col);
    if editable {
        row = row
            .role(AccessibilityRole::Button)
            .label(spoken)
            .accessible(true)
            .cursor_pointer()
            .hover(|s| s.bg(color(Token::Hover)))
            .active(|s| s.bg(color(Token::Sel)))
            .focus_visible(|s| {
                s.outline(px(2.0))
                    .outline_color(color(Token::Focus))
                    .outline_offset(px(2.0))
            })
            .child(chevron);
    } else {
        row = row.opacity(0.6);
    }
    row.into_element()
}

fn terminal_field(app: AppState, i: usize, option: &AcpOption, editable: bool) -> AnyElement {
    let summary = if option.current_id != option.current && !option.current_id.is_empty() {
        format!(
            "{}: {} ({})",
            option.label, option.current, option.current_id
        )
    } else {
        format!("{}: {}", option.label, option.current)
    };
    if !editable {
        return view()
            .child(cards::quiet(Form::Terminal, summary))
            .children(
                option
                    .startup_diff
                    .as_ref()
                    .map(|diff| mono(app, diff.clone())),
            )
            .into_element();
    }
    let mut picker = menu()
        .popup_style(popup(Form::Terminal))
        .on_open_change(counted(app))
        .trigger(menu_trigger(
            app,
            summary,
            format!("Change {}", option.label),
            &format!("acp-option-{i}"),
        ));
    for (j, value) in option.values.iter().enumerate() {
        let current = value.current;
        if value.action.is_none() && !current {
            continue;
        }
        let action = value.action.clone();
        let line = if value.raw_id != value.label && !value.raw_id.is_empty() {
            format!("{} ({})", value.label, value.raw_id)
        } else {
            value.label.clone()
        };
        let label = if current {
            format!("{line} (current)")
        } else {
            line
        };
        picker = picker.child(
            menu_item()
                .checked(Some(current))
                .accessibility_label(label.clone())
                .on_select(move || {
                    if let Some(action) = &action {
                        run(app, action.clone());
                    }
                })
                .child(
                    view()
                        .test_id(&format!("acp-option-{i}-{j}"))
                        .child(cards::words(Form::Terminal, label, color(Token::Ink)))
                        .children(
                            value
                                .description
                                .clone()
                                .map(|desc| cards::quiet(Form::Terminal, desc)),
                        ),
                ),
        );
    }
    view()
        .min_w(px(0.0))
        .child(picker)
        .children(
            option
                .startup_diff
                .as_ref()
                .map(|diff| cards::quiet(Form::Terminal, diff.clone())),
        )
        .into_element()
}
