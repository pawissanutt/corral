//! One capability set's skill catalog and one complete SKILL.md, with the daemon's exact save
//! target. corrald lists the catalog against a saved config with the set's skill folders
//! (`skills::context`); which skills are on is read from the configuration draft, and a switch
//! is a draft edit Save sends (`btn-pi-skill-switch-<n>` on a row, `btn-pi-skill-toggle` in a
//! skill). A set no saved config can list for says why and lists the skills its draft turns
//! off, each with Turn on (`btn-pi-skill-enable-<n>`, `pi-skills-unlisted`). Saving a SKILL.md
//! writes that file at once under its own revision. A refusal or live check about the set's
//! `skills.disabled` shows under the panel.
use corral_protocol::config::{PiSkillRow, PiSkillSource};
use nsh_core::prelude::*;

use super::super::config_fields::edit as edit_config;
use super::super::parts::{cell, mono_cell};
use crate::model::{
    Form,
    settings::{
        configs, document,
        editor::{Edit, caps},
        skills::{self, Context, Editor},
    },
};
use crate::screens::markdown::markdown_without_images;
use crate::state::{
    AppState,
    skills::{context, edit, get, list, save},
};
use crate::ui::{
    composer::copyable_input,
    kit::button::{ButtonKind, ButtonOptions, button, button_with},
    term,
    tokens::{FONT_MONO, Token, color},
};

/// The skills the draft turns off in `set`.
fn disabled(app: AppState, set: &str) -> Vec<String> {
    app.settings.with(|state| {
        document::parse(&state.config.view())
            .map(|doc| configs::disabled_skills(&doc, set))
            .unwrap_or_default()
    })
}

/// The set's skills, or why they are not listed; mounted again for another set.
pub(super) fn panel(app: AppState, set: String) -> AnyElement {
    let ctx = computed(move || context(app));
    let reason = computed(move || app.feed.with(skills::unavailable));
    let store = computed(move || app.feed.with(|feed| feed.store.is_some()));
    let marked = configs::path(&set, &[caps::SKILLS, "disabled"]);
    let marks = computed(move || {
        app.settings.with(|state| {
            state
                .config
                .reasons_at(&marked)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    });
    let body = dynamic(move || {
        let ctx = ctx.get();
        let reason = reason.get();
        let store = store.get();
        let set = set.clone();
        untracked(|| match (ctx, reason) {
            (_, Some(reason)) => cell(app, reason, Token::Ink3, false).into_element(),
            (None, _) if !store => {
                cell(app, "Waiting for the workspace…", Token::Ink3, false).into_element()
            }
            (None, _) => unlisted(app, set),
            (Some(ctx), None) => workspace(app, ctx, set),
        })
    });
    view()
        .min_w(px(0.0))
        .child(body)
        .child(dynamic(move || {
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
        }))
        .into_element()
}

/// A set whose skills no saved config can list yet: why, and the skills its draft turns off,
/// each turned on again with a press.
fn unlisted(app: AppState, set: String) -> AnyElement {
    let shown = set.clone();
    let off = computed(move || disabled(app, &shown));
    dynamic(move || {
        let off = off.get();
        let set = set.clone();
        untracked(move || {
            let mut parts = vec![
                cell(app, configs::UNLISTED, Token::Ink3, false)
                    .test_id("pi-skills-unlisted")
                    .into_element(),
            ];
            for (index, name) in off.into_iter().enumerate() {
                let change = Edit::Caps(caps::Change::Skill {
                    set: set.clone(),
                    name: name.clone(),
                    enabled: true,
                });
                parts.push(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(cell(app, format!("{name} · Disabled"), Token::Ink, false))
                        .child(button(
                            app,
                            "Turn on",
                            ButtonKind::Ghost,
                            format!("btn-pi-skill-enable-{index}"),
                            move || edit_config(app, change.clone()),
                        ))
                        .into_element(),
                );
            }
            view()
                .test_id("pi-skills")
                .min_w(px(0.0))
                .gap(px(8.0))
                .children(parts)
                .into_element()
        })
    })
    .into_element()
}

fn workspace(app: AppState, ctx: Context, set: String) -> AnyElement {
    let open = ctx.clone();
    let wanted = computed(move || {
        app.settings.with(|s| {
            s.skills
                .get(&open)
                .is_none_or(|e| e.catalog.is_none() && e.pending.is_none() && e.problem.is_none())
        })
    });
    let open = ctx.clone();
    effect(move || {
        if wanted.get() {
            untracked(|| list(app, &open));
        }
    });
    let shape_ctx = ctx.clone();
    let shape_set = set.clone();
    // The catalog and the open skill as the draft has them on or off.
    let shape = computed(move || {
        let off = disabled(app, &shape_set);
        app.settings.with(|s| {
            let e = s.skills.get(&shape_ctx)?;
            let catalog = e.catalog.clone().map(|mut catalog| {
                catalog.skills = std::mem::take(&mut catalog.skills)
                    .into_iter()
                    .map(|row| skills::in_draft(row, &off))
                    .collect();
                catalog
            });
            Some((
                catalog,
                e.row().cloned().map(|row| skills::in_draft(row, &off)),
                e.saved.is_some(),
                e.pending.is_some(),
                e.problem.clone(),
                e.review,
            ))
        })
    });
    dynamic(move || {
        let data = shape.get();
        let ctx = ctx.clone();
        let set = set.clone();
        untracked(|| {
            let mut parts = vec![
                cell(
                    app,
                    match &ctx.1 {
                        Some(project) => format!("Project scope: {project}"),
                        None => "Workspace scope · select a project to include its skills".into(),
                    },
                    Token::Ink3,
                    false,
                )
                .into_element(),
            ];
            if ctx.2 != set {
                parts.push(
                    cell(
                        app,
                        format!(
                            "Listed from the saved set {}, which has the same skill folders; switches change this set in the draft.",
                            ctx.2
                        ),
                        Token::Ink3,
                        false,
                    )
                    .into_element(),
                );
            }
            if app.automation_preview() {
                parts.push(
                    cell(
                        app,
                        "Preview only · no files are written",
                        Token::Ink3,
                        false,
                    )
                    .into_element(),
                );
            }
            if let Some((catalog, row, loaded, waiting, problem, review)) = data {
                if let Some(problem) = problem {
                    parts.push(
                        cell(app, problem, Token::Held, false)
                            .test_id("pi-skills-problem")
                            .into_element(),
                    );
                }
                if waiting {
                    parts.push(
                        cell(app, "Waiting for skill response…", Token::Ink3, false).into_element(),
                    );
                }
                if let Some(row) = row {
                    parts.push(detail(app, &ctx, &set, row, loaded, waiting, review));
                } else {
                    let reload = ctx.clone();
                    parts.push(inline(control(
                        app,
                        "Reload catalog",
                        "btn-pi-skills-reload",
                        waiting,
                        false,
                        move || list(app, &reload),
                    )));
                    if let Some(catalog) = catalog {
                        if catalog.skills.is_empty() {
                            parts.push(
                                cell(
                                    app,
                                    "No skills were found in this scope.",
                                    Token::Ink3,
                                    false,
                                )
                                .into_element(),
                            );
                        }
                        for (index, row) in catalog.skills.into_iter().enumerate() {
                            parts.push(catalog_row(app, &ctx, &set, index, row, waiting));
                        }
                    }
                }
            }
            view()
                .test_id("pi-skills")
                .min_w(px(0.0))
                .gap(px(8.0))
                .children(parts)
                .into_element()
        })
    })
    .into_element()
}

/// One catalog skill, as Extensions lists its entries: the name to press, then where it comes
/// from and whether it is on, and its switch.
fn catalog_row(
    app: AppState,
    ctx: &Context,
    set: &str,
    index: usize,
    row: PiSkillRow,
    waiting: bool,
) -> AnyElement {
    let pick_ctx = ctx.clone();
    let facts = format!("{} · {}", skills::source(row.source), skills::status(&row));
    let switch = skills::switch(set, &row).map(|change| {
        button(
            app,
            if row.enabled { "Turn off" } else { "Turn on" },
            ButtonKind::Quiet,
            format!("btn-pi-skill-switch-{index}"),
            move || edit_config(app, change.clone()),
        )
    });
    let name = row.name.clone();
    let id = row.id;
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .child(button_with(
            app,
            name,
            ButtonKind::Ghost,
            ButtonOptions {
                disabled: waiting,
                ..Default::default()
            },
            format!("btn-pi-skill-{index}"),
            move || get(app, &pick_ctx, &id),
        ))
        .child(cell(app, facts, Token::Ink3, false))
        .children(switch)
        .into_element()
}

/// A button at its own width rather than stretched across the column.
fn inline(button: AnyElement) -> AnyElement {
    view()
        .flex_row()
        .min_w(px(0.0))
        .child(button)
        .into_element()
}

fn control(
    app: AppState,
    label: &'static str,
    id: &'static str,
    disabled: bool,
    primary: bool,
    run: impl Fn() + 'static,
) -> AnyElement {
    button_with(
        app,
        label,
        if primary {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        },
        ButtonOptions {
            disabled,
            ..Default::default()
        },
        id,
        run,
    )
}

fn detail(
    app: AppState,
    ctx: &Context,
    set: &str,
    row: PiSkillRow,
    loaded: bool,
    waiting: bool,
    review: bool,
) -> AnyElement {
    let editable = skills::editable(&row);
    let target = if editable {
        "Save destination"
    } else {
        "Read-only source"
    };
    let note = match row.source {
        PiSkillSource::User if editable => {
            "Saving Markdown changes this shared user file, not just this workspace."
        }
        PiSkillSource::Project if editable => {
            "Save edits this project file. The session's worktree and ignore rules decide which project files it loads."
        }
        _ => "Markdown cannot be edited here.",
    };
    let dirty_ctx = ctx.clone();
    let dirty = computed(move || {
        app.settings
            .with(|s| s.skills.get(&dirty_ctx).is_some_and(Editor::dirty))
    });
    let controls_ctx = ctx.clone();
    let reread_id = row.id.clone();
    let actions = dynamic(move || {
        let dirty = dirty.get();
        let ctx = controls_ctx.clone();
        let id = reread_id.clone();
        untracked(|| {
            let back = ctx.clone();
            let reload = ctx.clone();
            let mut actions = vec![
                control(
                    app,
                    "Back to skills",
                    "btn-pi-skill-back",
                    waiting || dirty,
                    false,
                    move || edit(app, &back, Editor::close),
                ),
                control(
                    app,
                    "Read again",
                    "btn-pi-skill-read",
                    waiting || dirty,
                    false,
                    move || get(app, &reload, &id),
                ),
            ];
            if loaded && editable {
                let target = ctx.clone();
                actions.push(control(
                    app,
                    "Save Markdown",
                    "btn-pi-skill-save",
                    waiting || !dirty,
                    true,
                    move || save(app, &target),
                ));
                actions.push(control(
                    app,
                    "Discard draft",
                    "btn-pi-skill-discard",
                    waiting || !dirty,
                    false,
                    move || edit(app, &ctx, Editor::discard),
                ));
            }
            let mut panel = view().gap(px(4.0));
            if dirty {
                panel = panel.child(cell(
                    app,
                    "Unsaved Markdown · Save Markdown writes this file now; the configuration's Save does not",
                    Token::Held,
                    false,
                ));
            }
            panel
                .child(view().flex_row().flex_wrap().gap(px(6.0)).children(actions))
                .into_element()
        })
    });
    let mut parts = vec![
        cell(app, row.name.clone(), Token::Ink, true).into_element(),
        cell(
            app,
            format!("{} · {}", skills::source(row.source), skills::status(&row)),
            Token::Ink3,
            false,
        )
        .into_element(),
        cell(app, target, Token::Ink, true).into_element(),
        mono_cell(app, row.path.clone(), Token::Ink)
            .test_id("pi-skill-path")
            .into_element(),
        cell(app, note, Token::Ink3, false).into_element(),
    ];
    if let Some(change) = skills::switch(set, &row) {
        parts.push(
            cell(
                app,
                "This capability set only · affects new Pi sessions of the profiles that use it, not running ones. The switch joins the draft; Save sends it.",
                Token::Ink3,
                false,
            )
            .into_element(),
        );
        parts.push(
            mono_cell(
                app,
                format!("Config policy: configs.{set}.skills"),
                Token::Ink3,
            )
            .test_id("pi-skill-policy-path")
            .into_element(),
        );
        parts.push(inline(control(
            app,
            if row.enabled {
                "Disable in this set"
            } else {
                "Enable in this set"
            },
            "btn-pi-skill-toggle",
            false,
            false,
            move || edit_config(app, change.clone()),
        )));
    }
    parts.push(actions.into_element());
    if loaded {
        let toggle = ctx.clone();
        parts.push(inline(button(
            app,
            if review {
                "Show Markdown source"
            } else {
                "Preview Markdown"
            },
            ButtonKind::Ghost,
            "btn-pi-skill-preview",
            move || edit(app, &toggle, |e| e.review = !e.review),
        )));
        let target = ctx.clone();
        let value = move || {
            app.settings.with(|s| {
                s.skills
                    .get(&target)
                    .map(|e| e.draft.clone())
                    .unwrap_or_default()
            })
        };
        let target = ctx.clone();
        if review {
            parts.push(
                dynamic(move || {
                    let markdown = value();
                    untracked(|| markdown_without_images(app, &markdown))
                })
                .into_element(),
            );
        } else {
            let field = copyable_input(app, None, value)
                .test_id("field-pi-skill-markdown")
                .label("SKILL.md Markdown source")
                .readonly(!editable || waiting)
                .multiline(true)
                .submit_behavior(SubmitBehavior::Newline)
                .auto_correct(false)
                .auto_capitalize(AutoCapitalize::None)
                .on_change(move |text: &str| {
                    edit(app, &target, |editor| {
                        if editor.pending.is_none() && editor.row().is_some_and(skills::editable) {
                            editor.draft = text.to_owned();
                        }
                    })
                })
                .w_full()
                .min_w(px(0.0))
                .text_color(color(Token::Ink))
                .border_1()
                .border_color(color(Token::Rule2));
            let field = if app.form == Form::Terminal {
                field.min_h(term::rows(18.0)).px(term::cells(1.0))
            } else {
                field.font_family(FONT_MONO).min_h(px(360.0)).p(px(10.0))
            };
            parts.push(field.into_element());
        }
    }
    view()
        .min_w(px(0.0))
        .test_id("pi-skill-detail")
        .gap(px(8.0))
        .children(parts)
        .into_element()
}
