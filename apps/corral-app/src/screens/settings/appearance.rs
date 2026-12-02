//! Settings › Appearance (`model::appearance`, `state::appearance`): the theme, the palette of
//! each appearance slot, Quiet or Colorful Markdown, review cues and personal phrases, with a
//! review drawn beside the controls (under them when narrow) in what they choose. Every change
//! shows across the app at once; Apply stores it on this device, Cancel puts back what showed
//! before, Reset proposes the defaults. Needs no connection.

use std::rc::Rc;

use nsh_base::{toggle, toggle_group};
use nsh_core::LiveRegion;
use nsh_core::prelude::*;

use super::general::row;
use super::parts::{button_row, cell};
use crate::model::appearance::{
    self, CUES, DENSITIES, DENSITY_NOTE, LIGHT_SHELL_NOTE, LIGHT_SHELLS, MARKDOWN, NO_PHRASES,
    PREVIEW_NOTE, SLOTS, SLOTS_NOTE, UNAPPLIED,
};
use crate::model::palette;
use crate::model::settings::connect;
use crate::model::theme_catalog::Appearance;
use crate::model::{Form, Hue};
use crate::screens::markdown::artifact_markdown;
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button, button_with, seg, seg_named};
use crate::ui::kit::chip::chip;
use crate::ui::kit::entry;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::refocus;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, RADIUS_MD, RADIUS_PHONE, RADIUS_SM, TYPE_META, Token, color};

/// From this width (points) the preview sits beside the controls.
const BESIDE: f32 = 880.0;
/// The same in a terminal's page Cells.
const BESIDE_CELLS: f32 = 120.0;
const RESET: &str = "btn-appearance-reset";

/// The section's page, in every data state.
pub fn page(app: AppState) -> AnyElement {
    super::parts::frame(app, "Appearance", 12.0, vec![editor(app)])
}

fn editor(app: AppState) -> AnyElement {
    let shown = app.appearance.shown;
    untracked(|| shown.update(|count| *count += 1));
    cleanup(move || {
        // At the app's own teardown the count is already gone.
        if let Some(count) = untracked(|| shown.try_get()) {
            shown.try_set(count.saturating_sub(1));
        }
    });
    refocus::scope(app.appearance.refocus, move || built(app))
}

/// Asks for the control `test_id` names to take the focus once it is built again (a palette or
/// Markdown change builds the shell again; Apply and Cancel take themselves away).
fn focus_next(app: AppState, test_id: String) {
    app.appearance.refocus.set(Some(test_id));
}

fn built(app: AppState) -> AnyElement {
    let room = signal(None::<f32>);
    let beside = computed(move || match app.form {
        Form::Terminal => term::page_columns(app) >= BESIDE_CELLS,
        Form::Desktop => room.get().is_some_and(|width| width >= BESIDE),
        Form::Phone => false,
    });
    let gap = gap(app.form);
    // Styled rather than built again when the width crosses BESIDE, so controls keep their
    // focus and the field its words.
    let half = move || beside.get();
    let body = view()
        .min_w(px(0.0))
        .gap(gap)
        .style_when(half, |s| s.flex_row().items_start())
        .child(
            view()
                .min_w(px(0.0))
                .style_when(half, |s| s.flex_1())
                .child(controls(app)),
        )
        .child(
            view()
                .min_w(px(0.0))
                .style_when(half, |s| s.flex_1())
                .child(preview(app)),
        );
    view()
        .min_w(px(0.0))
        .gap(gap)
        .test_id("appearance-editor")
        .on_layout(move |frame: &Bounds<Points>| {
            let width = Some(frame.size.width.0);
            if room.get_untracked() != width {
                room.set(width);
            }
        })
        .child(body)
        .child(actions(app))
        .into_element()
}

fn gap(form: Form) -> Points {
    if form == Form::Terminal {
        term::rows(1.0)
    } else {
        px(14.0)
    }
}

fn controls(app: AppState) -> AnyElement {
    let form = app.form;
    view()
        .min_w(px(0.0))
        .gap(gap(form))
        .child(row(
            app,
            "Theme",
            seg(
                app,
                &connect::THEMES,
                move || app.theme.get(),
                move |choice| app.set_theme(choice),
                "seg-theme",
            ),
            None,
        ))
        .child(row(
            app,
            "Light palette",
            slot(app, "Light palette", Appearance::Light, "seg-palette-light"),
            None,
        ))
        .child(row(
            app,
            "Dark palette",
            slot(app, "Dark palette", Appearance::Dark, "seg-palette-dark"),
            Some(if form == Form::Terminal {
                connect::PALETTE_TERMINAL
            } else {
                connect::PALETTE_NOTE
            }),
        ))
        .child(row(
            app,
            "Preview in",
            seg_named(
                app,
                "Preview in",
                &SLOTS,
                move || app.appearance.viewing.get(),
                move |slot| {
                    if let Some(at) = SLOTS.iter().position(|(item, _)| *item == slot) {
                        focus_next(app, format!("seg-preview-slot-{at}"));
                    }
                    app.view_slot(slot)
                },
                "seg-preview-slot",
            ),
            Some(SLOTS_NOTE),
        ))
        .when(form != Form::Terminal, |list| {
            list.child(row(
                app,
                "Light sidebar",
                seg_named(
                    app,
                    "Light sidebar",
                    &LIGHT_SHELLS,
                    move || app.palettes.with(|palettes| palettes.light_shell),
                    move |tone| {
                        if let Some(at) = LIGHT_SHELLS.iter().position(|(item, _)| *item == tone) {
                            focus_next(app, format!("seg-light-shell-{at}"));
                        }
                        app.edit_light_shell(tone)
                    },
                    "seg-light-shell",
                ),
                Some(LIGHT_SHELL_NOTE),
            ))
        })
        .when(form == Form::Desktop, |list| {
            list.child(row(
                app,
                "Density",
                seg_named(
                    app,
                    "Density",
                    &DENSITIES,
                    move || app.density.get(),
                    move |density| app.edit_density(density),
                    "seg-density",
                ),
                Some(DENSITY_NOTE),
            ))
        })
        .child(row(
            app,
            "Markdown",
            seg_named(
                app,
                "Markdown",
                &MARKDOWN,
                move || app.reading.with(|choice| choice.markdown),
                move |style| {
                    if let Some(at) = MARKDOWN.iter().position(|(item, _)| *item == style) {
                        focus_next(app, format!("seg-markdown-{at}"));
                    }
                    app.edit_markdown(style)
                },
                "seg-markdown",
            ),
            None,
        ))
        .child(row(
            app,
            "Review cues",
            seg_named(
                app,
                "Review cues",
                &CUES,
                move || app.reading.with(|choice| choice.cues),
                move |on| app.edit_cues(on),
                "seg-cues",
            ),
            None,
        ))
        .child(row(app, "Personal phrases", phrases(app), None))
        .into_element()
}

/// The preset an appearance slot draws, the original theme first. Desktop and phone show each
/// preset with four colour swatch dots; terminal keeps the text segmented control. An unknown or
/// wrong-appearance stored ID shows the preset drawn in its place.
fn slot(app: AppState, label: &'static str, appearance: Appearance, test_id: &str) -> AnyElement {
    let prefix = test_id.to_owned();
    let choices = palette::choices(appearance);
    if app.form == Form::Terminal {
        return seg_named(
            app,
            label,
            &choices,
            move || {
                app.palettes.with(|palettes| {
                    palette::drawn(palettes.slot(appearance), appearance).map(|(id, _)| id)
                })
            },
            move |id| {
                let at = palette::choices(appearance)
                    .iter()
                    .position(|(choice, _)| *choice == id);
                if let Some(at) = at {
                    focus_next(app, format!("{prefix}-{at}"));
                }
                app.edit_palette(appearance, id)
            },
            test_id,
        );
    }
    palette_picker(app, label, appearance, &choices, &prefix)
}

fn palette_picker(
    app: AppState,
    label: &'static str,
    appearance: Appearance,
    choices: &[(Option<&'static str>, &'static str)],
    prefix: &str,
) -> AnyElement {
    let form = app.form;
    let current = computed(move || {
        app.palettes.with(|palettes| {
            palette::drawn(palettes.slot(appearance), appearance).map(|(id, _)| id)
        })
    });
    let prefix_pick = prefix.to_owned();
    let pick: Rc<dyn Fn(Option<&'static str>, usize)> = Rc::new(move |id, at| {
        focus_next(app, format!("{prefix_pick}-{at}"));
        app.edit_palette(appearance, id);
    });
    let group = toggle_group()
        .flex_row()
        .items_center()
        .flex_wrap()
        .border_1()
        .border_color(color(Token::Rule))
        .bg(color(Token::BgSunk));
    let group = match form {
        Form::Phone => group
            .flex_shrink_0()
            .gap(px(4.0))
            .gap_y(px(12.0))
            .p(px(3.0))
            .rounded(px(RADIUS_PHONE)),
        Form::Desktop | Form::Terminal => group
            .self_start()
            .gap(px(4.0))
            .p(px(3.0))
            .rounded(px(RADIUS_MD)),
    };
    let group = group.children(choices.iter().enumerate().map(|(at, &(id, name))| {
        let pick = Rc::clone(&pick);
        let on = move || current.get() == id;
        swatch_option(
            form,
            appearance,
            id,
            name,
            format!("{prefix}-{at}"),
            on,
            move || pick(id, at),
        )
    }));
    view()
        .min_w(px(0.0))
        .role(AccessibilityRole::Group)
        .label(label)
        .child(group)
        .into_element()
}

fn swatch_option(
    form: Form,
    appearance: Appearance,
    id: Option<&'static str>,
    name: &'static str,
    test_id: String,
    on: impl Fn() -> bool + Copy + 'static,
    pick: impl Fn() + 'static,
) -> AnyElement {
    let (height, size, radius, pad, dot) = if form == Form::Phone {
        (32.0, 12.5, 7.0, 8.0, 8.0)
    } else {
        (26.0, TYPE_META, RADIUS_SM, 8.0, 7.0)
    };
    let swatches = palette::swatch(id, appearance);
    let dots = view()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .accessibility_elements_hidden(true)
        .children(swatches.into_iter().map(|hex| {
            view()
                .size(px(dot))
                .rounded_full()
                .bg(rgb(hex))
                .border_1()
                .border_color(color(Token::Rule2).opacity(0.6))
                .into_element()
        }));
    let words = text(name)
        .number_of_lines(1u32)
        .font_family(FONT_TEXT)
        .text_size(px(size))
        .text_color(move || {
            if on() {
                color(Token::Ink)
            } else {
                color(Token::Ink3)
            }
        })
        .style_when(on, |s| s.font_weight(FontWeight::BOLD));
    let handle = element_ref();
    refocus::watch(&test_id, handle);
    toggle()
        .element_ref(&handle)
        .pressed(on)
        .on_change(move |_: &bool| pick())
        .h(px(height))
        .px(px(pad))
        .rounded(px(radius))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(form == Form::Phone, |t| {
            let slop = px((44.0 - height) / 2.0);
            t.hit_slop(EdgeInsets {
                top: slop,
                right: px(0.0),
                bottom: slop,
                left: px(0.0),
            })
        })
        .border_1()
        .bg(move || {
            if on() {
                color(Token::Surface)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .border_color(move || {
            if on() {
                color(Token::AccentInk)
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .hover(|s| s.bg(color(Token::Hover)))
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_color(color(Token::Focus))
                .outline_offset(px(2.0))
        })
        .child(
            view()
                .test_id(&test_id)
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(dots)
                .child(words),
        )
        .into_element()
}

/// The marked phrases, each with its Remove, and the field that adds one.
fn phrases(app: AppState) -> AnyElement {
    let form = app.form;
    let editor = app.appearance;
    let list = dynamic(move || {
        let phrases = app.reading.with(|choice| choice.phrases.clone());
        untracked(move || {
            if phrases.is_empty() {
                return cell(app, NO_PHRASES, Token::Ink3, false).into_element();
            }
            let rows: Vec<AnyElement> = phrases
                .into_iter()
                .enumerate()
                .map(|(at, phrase)| {
                    let remove = button_with(
                        app,
                        "Remove",
                        ButtonKind::Quiet,
                        ButtonOptions {
                            compact: true,
                            ..ButtonOptions::default()
                        },
                        format!("btn-phrase-remove-{at}"),
                        move || {
                            // The next phrase's Remove takes this one's place, else Add.
                            let left = app.reading.with_untracked(|r| r.phrases.len());
                            focus_next(
                                app,
                                if at + 1 < left {
                                    format!("btn-phrase-remove-{at}")
                                } else {
                                    "btn-phrase-add".to_owned()
                                },
                            );
                            app.edit_remove_phrase(at)
                        },
                    );
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .test_id(&format!("phrase-{at}"))
                        .role(AccessibilityRole::Group)
                        .label(phrase.clone())
                        .child(view().flex_1().min_w(px(0.0)).child(cell(
                            app,
                            phrase,
                            Token::Ink,
                            false,
                        )))
                        .child(remove)
                        .into_element()
                })
                .collect();
            view()
                .min_w(px(0.0))
                .gap(px(if form == Form::Terminal { 0.0 } else { 4.0 }))
                .role(AccessibilityRole::List)
                .label("Personal phrases")
                .children(rows)
                .into_element()
        })
    });
    let field = copyable_input(app, None, move || editor.entry.get())
        .test_id("field-phrase")
        .label("Add a personal phrase")
        .placeholder("Word or phrase to mark")
        // A phrase is matched literally, as typed.
        .auto_capitalize(AutoCapitalize::None)
        .auto_correct(false)
        .submit_behavior(SubmitBehavior::Submit)
        .on_change(move |value: &str| {
            editor.entry.set(value.to_owned());
            editor.problem.set(None);
        })
        .on_submit(move |_: &str| app.edit_add_phrase())
        .flex_1();
    let adder = view()
        .flex_row()
        .items_center()
        .gap(px(if form == Form::Terminal { 8.0 } else { 6.0 }))
        .child(entry::look(field, form, false))
        .child(button(
            app,
            "Add",
            ButtonKind::Ghost,
            "btn-phrase-add",
            move || app.edit_add_phrase(),
        ));
    let problem = dynamic(move || {
        editor.problem.get().map(|line| {
            view()
                .test_id("phrase-problem")
                .accessibility_live_region(|| LiveRegion::Polite)
                .child(cell(app, line, Token::Ink, false).text_color(hue_ink(Hue::Held)))
        })
    });
    view()
        .min_w(px(0.0))
        .gap(px(6.0))
        .child(list)
        .child(adder)
        .child(problem)
        .into_element()
}

/// Apply and Cancel while a change is unapplied, and Reset at all times.
fn actions(app: AppState) -> AnyElement {
    dynamic(move || {
        let editing = app.appearance.editing();
        untracked(move || {
            let mut buttons = Vec::new();
            if editing {
                buttons.push(button(
                    app,
                    "Apply",
                    ButtonKind::Primary,
                    "btn-appearance-apply",
                    move || {
                        focus_next(app, RESET.to_owned());
                        app.apply_appearance()
                    },
                ));
                buttons.push(button(
                    app,
                    "Cancel",
                    ButtonKind::Ghost,
                    "btn-appearance-cancel",
                    move || {
                        focus_next(app, RESET.to_owned());
                        app.cancel_appearance()
                    },
                ));
            }
            buttons.push(button(
                app,
                "Reset to defaults",
                ButtonKind::Quiet,
                RESET,
                move || {
                    focus_next(app, RESET.to_owned());
                    app.reset_appearance()
                },
            ));
            view()
                .min_w(px(0.0))
                .gap(px(6.0))
                .child(button_row(app, buttons))
                .children(editing.then(|| {
                    view()
                        .test_id("appearance-unapplied")
                        .accessibility_live_region(|| LiveRegion::Polite)
                        .child(cell(app, UNAPPLIED, Token::Ink3, false))
                        .into_element()
                }))
                .into_element()
        })
    })
    .into_element()
}

/// A review in the chosen look, then controls, status chips, a selected row and a focused control.
fn preview(app: AppState) -> AnyElement {
    let form = app.form;
    let pad = |v: View| match form {
        Form::Terminal => v.px(term::cells(1.0)),
        _ => v.px(px(10.0)).py(px(6.0)).rounded(px(RADIUS_SM)),
    };
    let controls_strip = (form != Form::Terminal).then(|| {
        view()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(button(
                app,
                "Approve",
                ButtonKind::Primary,
                "preview-primary",
                || {},
            ))
            .child(button(
                app,
                "Review",
                ButtonKind::Ghost,
                "preview-ghost",
                || {},
            ))
            .child(chip(app, "Blocked", Hue::You))
            .child(chip(app, "Working", Hue::Worker))
            .child(chip(app, "Passed", Hue::Ok))
            .into_element()
    });
    let selected = pad(view())
        .bg(color(Token::Sel))
        .test_id("preview-selected")
        .child(cell(
            app,
            "Selected row · Keep drafts across reconnects",
            Token::Ink,
            false,
        ));
    let focused = match form {
        Form::Terminal => view()
            .flex_row()
            .child(text("› ").text_color(color(Token::Focus)))
            .child(cell(app, "Focused control", Token::Ink, false))
            .into_element(),
        _ => view()
            .flex_row()
            .child(
                pad(view())
                    .border_1()
                    .border_color(color(Token::Rule2))
                    .outline(px(2.0))
                    .outline_color(color(Token::Focus))
                    .outline_offset(px(2.0))
                    .child(cell(app, "Focused control", Token::Ink, false)),
            )
            .into_element(),
    };
    let sheet = view()
        .min_w(px(0.0))
        .gap(px(10.0))
        .when(form == Form::Terminal, |v| v.px(term::cells(1.0)))
        .when(form != Form::Terminal, |v| {
            v.p(px(14.0))
                .rounded(px(RADIUS_MD))
                .border_1()
                .border_color(color(Token::Rule))
                .bg(color(Token::Bg))
        })
        .child(artifact_markdown(app, appearance::SAMPLE_REVIEW))
        .children(controls_strip)
        .child(selected)
        .child(view().test_id("preview-focused").child(focused));
    let sheet = if form == Form::Terminal {
        term::framed(sheet)
            .child(term::top_title(text("Preview")))
            .into_element()
    } else {
        sheet.into_element()
    };
    view()
        .min_w(px(0.0))
        .gap(px(6.0))
        .test_id("appearance-preview")
        .role(AccessibilityRole::Group)
        .label("Preview")
        .children(
            (form != Form::Terminal)
                .then(|| cell(app, "Preview", Token::Ink2, true).into_element()),
        )
        .child(sheet)
        .child(cell(app, PREVIEW_NOTE, Token::Ink3, false))
        .into_element()
}
