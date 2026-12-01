//! One capability set's hosted tools: each tool's route and model, read from the configuration
//! draft and written to it (`configs.<set>.hosted_tools.<tool>`) once the shown route and model
//! are a valid selector, so the save bar counts the change and Save sends it. A route's models
//! are listed under a saved config (`configs::models_listing`); without one the model is typed.
//! IDs: `btn-pi-hosted-tools-<tool>-route`, `seg-pi-hosted-tools-<tool>-<route>`,
//! `field-pi-hosted-tools-<tool>-model` and the model picker's (`pi_hosted_tool_models.rs`).

use nsh_core::prelude::*;

use super::pi_hosted_tool_models as models;
use super::{AppState, Token, cell, panel as boxed};
use crate::model::settings::{
    configs, document,
    pi_hosted_tools::{Editor, NOTE, Tool, table},
};
use crate::screens::settings::config_fields::edit;
use crate::ui::kit::text::h3_flush;
use crate::ui::kit::{button::menu_trigger, overlay::counted};
use nsh_base::{menu, menu_item};

/// The routes the draft holds for `set` and the saved config to list models under.
fn drafted(app: AppState, set: &str) -> (Option<String>, Option<String>, Option<String>) {
    app.settings.with(|state| {
        let listing = configs::models_listing(&state.config, set);
        let Ok(doc) = document::parse(&state.config.view()) else {
            return (listing, None, None);
        };
        (
            listing,
            configs::hosted_route(&doc, set, Tool::Search.key()),
            configs::hosted_route(&doc, set, Tool::Image.key()),
        )
    })
}

/// The hosted tools of the set `set`; mounted again for another set.
pub(in crate::screens::settings::config) fn panel(app: AppState, set: String) -> AnyElement {
    let heading = table(&set);
    let editor = signal(Editor::for_config(String::new()));
    let followed = set.clone();
    let draft = computed(move || drafted(app, &followed));
    // What the editor showed after it last followed the draft: a change since is the owner's.
    let shown = signal(editor.with_untracked(|editor| editor.draft.clone()));
    effect(move || {
        let (listing, web_search, image_gen) = draft.get();
        untracked(|| {
            editor.update(|editor| editor.follow_draft(listing, web_search, image_gen));
            shown.set(editor.with(|editor| editor.draft.clone()));
        });
    });
    let pushed = set.clone();
    effect(move || {
        let now = editor.with(|editor| editor.draft.clone());
        if untracked(|| shown.get()) == now {
            return;
        }
        untracked(|| {
            shown.set(now);
            for tool in [Tool::Search, Tool::Image] {
                if let Some(change) = editor.with(|editor| editor.edit(&pushed, tool)) {
                    edit(app, change);
                }
            }
        });
    });
    models::settle(app, editor);
    // A refusal's or the live check's words about either route.
    let keys = [Tool::Search, Tool::Image].map(|tool| {
        configs::path(
            &set,
            &[
                crate::model::settings::editor::caps::HOSTED_TOOLS,
                tool.key(),
            ],
        )
    });
    let marks = computed(move || {
        app.settings.with(|state| {
            keys.iter()
                .flat_map(|key| state.config.reasons_at(key).map(str::to_owned))
                .collect::<Vec<_>>()
        })
    });
    boxed(
        app,
        vec![
            h3_flush(app, "Hosted tools", Some(heading)),
            cell(app, NOTE, Token::Ink3, false).into_element(),
            view()
                .min_w(px(0.0))
                .child(tool_row(app, editor, Tool::Search))
                .child(tool_row(app, editor, Tool::Image))
                .into_element(),
            dynamic(move || {
                let marks = marks.get();
                untracked(move || {
                    view()
                        .children(
                            marks
                                .into_iter()
                                .map(|line| cell(app, line, Token::Fail, false).into_element()),
                        )
                        .into_element()
                })
            })
            .into_element(),
        ],
    )
}

fn tool_row(app: AppState, editor: Signal<Editor>, tool: Tool) -> AnyElement {
    let index = tool as usize;
    let selected = computed(move || editor.with(|state| state.draft[index].route));
    models::follow(app, editor, tool, selected);
    let control = dynamic(move || {
        let route = tool.routes()[selected.get()];
        untracked(|| {
            let mut picker = menu()
                .popup_style(|s| {
                    s.bg(crate::ui::tokens::color(Token::Surface))
                        .border_1()
                        .border_color(crate::ui::tokens::color(Token::Rule2))
                })
                .on_open_change(counted(app))
                .trigger(menu_trigger(
                    app,
                    route.1,
                    format!("{} route: {}", tool.label(), route.1),
                    &format!("btn-pi-hosted-tools-{}-route", tool.id()),
                ));
            for (choice, route) in tool.routes().iter().enumerate() {
                let suffix = if route.0.is_empty() {
                    "default"
                } else {
                    route.0
                };
                picker = picker.child(
                    menu_item()
                        .accessibility_label(route.1)
                        .on_select(move || {
                            editor.update(|state| {
                                let draft = &mut state.draft[index];
                                if draft.route != choice {
                                    draft.route = choice;
                                    draft.model.clear();
                                }
                            })
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(crate::ui::tokens::color(Token::Hover)))
                        .focus(|s| s.bg(crate::ui::tokens::color(Token::Hover)))
                        .child(
                            view()
                                .test_id(&format!("seg-pi-hosted-tools-{}-{suffix}", tool.id()))
                                .child(cell(app, route.1, Token::Ink, false)),
                        ),
                );
            }
            picker.into_element()
        })
    });
    let model = dynamic(move || {
        let route = tool.routes()[selected.get()];
        if !route.needs_model() {
            return view().into_element();
        }
        untracked(|| {
            view()
                .child(models::model(app, editor, tool, route))
                .child(cell(app, route.guidance(tool), Token::Ink3, false))
                .child(dynamic(move || {
                    match editor.with(|state| state.draft[index].value(tool).err()) {
                        Some(error) => cell(app, error, Token::Held, false).into_element(),
                        None => view().into_element(),
                    }
                }))
                .into_element()
        })
    });
    view()
        .min_w(px(0.0))
        .child(cell(app, tool.label(), Token::Ink, false))
        .child(control)
        .child(model)
        .into_element()
}
