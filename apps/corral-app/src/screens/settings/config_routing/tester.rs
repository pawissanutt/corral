//! Agents › Task routing's tester, above the rules: a sample task (title, kind, size,
//! difficulty, project, tags, the task's saved profile and a dispatch choice) routed against
//! the draft by corrald (`config.route_preview`; the sample preview answers with its mirror).
//! Every step of the engine's order shows ✓ matched, ✗ not matched, – skipped or never reached
//! with corrald's reason, then the profile picked (opening in Profiles), the rule that matched
//! (opening its row), the routing label, or why dispatch would be refused. It asks on Test and
//! after a pause in typing or editing the draft; a reply to an older request is dropped. An
//! answer for an earlier draft or task, or after a failed retest, is marked out of date
//! (`route-stale`): its rules are named by number alone and no rule is marked or opened. The
//! inputs sit beside the steps on a wide desktop, above them when narrower and on the phone; a
//! terminal gives each input and each step one line. A daemon without
//! `config.route_preview.v1` gets a word in the tester's place and the rules stay as they are.
//! IDs: `config-route-tester`, `field-route-<title|kind|size|difficulty|project|tags|saved|dispatch>`
//! (size and difficulty options `field-route-<input>-<n>`, project and profile menu rows
//! `seg-route-<input>-<n>`, 0 being none), `btn-route-test`, `route-step-<n>`, `route-result`,
//! `btn-route-profile`, `btn-route-rule`.

use std::time::Duration;

use corral_protocol::config::{ConfigRouteOutcome, ConfigRouteStep};
use nsh_base::{menu, menu_item};
use nsh_core::prelude::*;

use super::super::config_fields::entry;
use super::super::parts::{button_row, cell};
use super::{beside, gap};
use crate::model::Form;
use crate::model::settings::document::Path;
use crate::model::settings::editor::Part;
use crate::model::settings::route_preview::{self, Input, Names, Status, Verdict};
use crate::model::settings::routing::Routing;
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button, menu_trigger_reactive, seg_named};
use crate::ui::kit::overlay::counted;
use crate::ui::kit::text::h3_flush;
use crate::ui::term;
use crate::ui::tokens::{Token, color};

/// The tester, or why this daemon cannot run it.
pub(super) fn tester(app: AppState, read: Memo<Routing>) -> AnyElement {
    app.settle_route_preview();
    follow(app);
    let unavailable = computed(move || app.feed.with(route_preview::unavailable));
    let body = dynamic(move || {
        let why = unavailable.get();
        untracked(move || match why {
            Some(why) => cell(app, why, Token::Ink3, false).into_element(),
            None => form(app, read),
        })
    })
    .into_element();
    view()
        .test_id("config-route-tester")
        .min_w(px(0.0))
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(h3_flush(
            app,
            "Try a task",
            Some("runs against the draft".into()),
        ))
        .child(cell(app, route_preview::NOTE, Token::Ink3, false))
        .child(body)
        .into_element()
}

/// Asks again once the inputs, the draft or the daemon's ability rest for a pause; a change
/// meanwhile starts the pause over.
fn follow(app: AppState) {
    let asked = computed(move || {
        app.settings
            .with(|state| route_preview::request(&state.config, &state.route_tester.inputs))
    });
    let able = computed(move || {
        app.feed
            .with(|feed| route_preview::unavailable(feed).is_none())
    });
    let timer = stored(None::<Spawned<()>>);
    effect(move || {
        asked.with(|_| ());
        if !able.get() {
            return;
        }
        if let Some(old) = timer.replace(None) {
            old.cancel();
        }
        let task = set_timeout(Duration::from_millis(route_preview::PAUSE_MS), move || {
            app.test_route(false);
        });
        let _ = timer.replace(Some(task));
    });
}

/// The inputs and the answer: beside each other where there is room, else stacked.
fn form(app: AppState, read: Memo<Routing>) -> AnyElement {
    let names = computed(move || {
        app.settings.with(|state| {
            app.feed.with(|feed| {
                route_preview::names(
                    &state.config.view(),
                    feed.settings
                        .as_ref()
                        .and_then(|settings| settings.built_in_defaults.as_ref()),
                )
            })
        })
    });
    let inputs = inputs(app, names);
    let answer = answer(app, read, names);
    match app.form {
        Form::Desktop => view()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(16.0))
            .min_w(px(0.0))
            .p(px(12.0))
            .border_1()
            .border_color(color(Token::Rule))
            .rounded(px(8.0))
            .child(view().w(px(320.0)).min_w(px(0.0)).child(inputs))
            .child(view().flex_1().min_w(px(280.0)).child(answer))
            .into_element(),
        Form::Phone => view()
            .min_w(px(0.0))
            .gap(px(14.0))
            .p(px(12.0))
            .border_1()
            .border_color(color(Token::Rule))
            .rounded(px(10.0))
            .child(inputs)
            .child(answer)
            .into_element(),
        Form::Terminal => view()
            .min_w(px(0.0))
            .child(inputs)
            .child(term::blank())
            .child(answer)
            .into_element(),
    }
}

/// An input under its caption; beside it in a terminal.
fn labelled(app: AppState, input: Input, control: AnyElement) -> AnyElement {
    let label = cell(app, input.label(), Token::Ink2, false);
    match app.form {
        Form::Terminal => view()
            .flex_row()
            .items_start()
            .min_w(px(0.0))
            .child(view().w(term::cells(24.0)).flex_shrink_0().child(label))
            .child(view().flex_1().min_w(px(0.0)).child(control))
            .into_element(),
        Form::Desktop | Form::Phone => view()
            .min_w(px(0.0))
            .gap(px(if app.form == Form::Phone { 6.0 } else { 3.0 }))
            .child(label)
            .child(control)
            .into_element(),
    }
}

fn inputs(app: AppState, names: Memo<Names>) -> AnyElement {
    let controls = Input::ALL.map(|input| {
        let control = match input {
            Input::Title | Input::Kind | Input::Tags => typed(app, input),
            Input::Size | Input::Difficulty => offered(app, input),
            Input::Project => named(app, input, names, |names| names.projects.clone()),
            Input::Saved | Input::Dispatch => {
                named(app, input, names, |names| names.profiles.clone())
            }
        };
        labelled(app, input, control)
    });
    let test = button(
        app,
        "Test",
        ButtonKind::Primary,
        "btn-route-test",
        move || {
            app.test_route(true);
        },
    );
    view()
        .min_w(px(0.0))
        .gap(gap(app.form, 8.0))
        .children(controls)
        .child(button_row(app, vec![test]))
        .into_element()
}

fn typed(app: AppState, input: Input) -> AnyElement {
    entry(
        app,
        format!("field-route-{}", input.slug()),
        input.label(),
        move || {
            app.settings
                .with(|state| state.route_tester.inputs.get(input).to_owned())
        },
        move |value| app.route_input(input, value),
    )
}

/// A fixed set of words, unset first.
fn offered(app: AppState, input: Input) -> AnyElement {
    let words = input.offered();
    let options: Vec<(usize, &'static str)> = std::iter::once((0, "unset"))
        .chain(words.iter().enumerate().map(|(at, word)| (at + 1, *word)))
        .collect();
    seg_named(
        app,
        input.label(),
        &options,
        move || {
            app.settings.with(|state| {
                let value = state.route_tester.inputs.get(input);
                words
                    .iter()
                    .position(|word| *word == value)
                    .map_or(0, |at| at + 1)
            })
        },
        move |at| {
            let value = at
                .checked_sub(1)
                .and_then(|at| words.get(at))
                .map_or_else(String::new, |word| (*word).to_owned());
            app.route_input(input, value);
        },
        &format!("field-route-{}", input.slug()),
    )
}

/// A project or profile the draft names, none first.
fn named(
    app: AppState,
    input: Input,
    names: Memo<Names>,
    list: impl Fn(&Names) -> Vec<String> + 'static,
) -> AnyElement {
    let shown = move || {
        app.settings.with(|state| {
            let value = state.route_tester.inputs.get(input);
            if value.is_empty() {
                "none".to_owned()
            } else {
                value.to_owned()
            }
        })
    };
    let choices = computed(move || names.with(&list));
    dynamic(move || {
        let choices = choices.get();
        untracked(move || {
            let mut picker = menu()
                .popup_style(|s| {
                    s.bg(color(Token::Surface))
                        .border_1()
                        .border_color(color(Token::Rule2))
                })
                .on_open_change(counted(app))
                .trigger(menu_trigger_reactive(
                    app,
                    move || shown().into(),
                    move || format!("{}: {}", input.label(), shown()).into(),
                    &format!("field-route-{}", input.slug()),
                ))
                .child(item(app, "none".into(), input, 0, String::new()));
            for (at, name) in choices.into_iter().enumerate() {
                picker = picker.child(item(app, name.clone(), input, at + 1, name));
            }
            picker.into_element()
        })
    })
    .into_element()
}

fn item(app: AppState, words: String, input: Input, at: usize, value: String) -> AnyElement {
    menu_item()
        .accessibility_label(words.clone())
        .on_select(move || app.route_input(input, value.clone()))
        .cursor_pointer()
        .hover(|s| s.bg(color(Token::Hover)))
        .focus(|s| s.bg(color(Token::Hover)))
        .child(
            view()
                .test_id(&format!("seg-route-{}-{at}", input.slug()))
                .child(cell(app, words, Token::Ink, false)),
        )
        .into_element()
}

/// The steps and what they end in, with where the asking stands.
fn answer(app: AppState, read: Memo<Routing>, names: Memo<Names>) -> AnyElement {
    let shown = computed(move || {
        app.settings.with(|state| {
            let tester = &state.route_tester;
            let current = route_preview::request(&state.config, &tester.inputs);
            (
                tester.answer().cloned(),
                tester.status(),
                tester.stale(&current),
            )
        })
    });
    dynamic(move || {
        let (answer, status, stale) = shown.get();
        untracked(move || {
            let status = match status {
                Status::Idle => None,
                Status::Testing => Some(cell(app, "Testing…", Token::Ink3, false)),
                Status::Problem(why) => Some(cell(app, why, Token::Held, false)),
            };
            let Some(answer) = answer else {
                return view().min_w(px(0.0)).children(status).into_element();
            };
            // A stale answer's rule indices name the rules of the draft it was computed for: its
            // steps say "Rule n" alone and nothing opens a rule until a fresh answer lands.
            let routing = (!stale).then(|| read.get());
            let note = stale.then(|| {
                view()
                    .test_id("route-stale")
                    .min_w(px(0.0))
                    .child(cell(app, route_preview::STALE, Token::Held, false))
                    .into_element()
            });
            let steps = answer
                .steps
                .iter()
                .enumerate()
                .map(|(at, step)| step_line(app, at, step, routing.as_ref()));
            let mut verdict = route_preview::verdict(&answer);
            if stale && let Verdict::Picks { rule, .. } = &mut verdict {
                *rule = None;
            }
            view()
                .min_w(px(0.0))
                .gap(px(if app.form == Form::Terminal { 0.0 } else { 4.0 }))
                .children(status)
                .children(note)
                .children(steps)
                .child(result(app, &verdict, names))
                .into_element()
        })
    })
    .into_element()
}

fn step_line(
    app: AppState,
    at: usize,
    step: &ConfigRouteStep,
    routing: Option<&Routing>,
) -> AnyElement {
    let (mark, outcome) = route_preview::mark(step.outcome);
    let (mark_ink, name_ink) = match step.outcome {
        ConfigRouteOutcome::Matched => (Token::Ok, Token::Ink),
        ConfigRouteOutcome::NotMatched => (Token::Fail, Token::Ink),
        ConfigRouteOutcome::Skipped => (Token::Ink4, Token::Ink3),
        ConfigRouteOutcome::NeverReached => (Token::Held, Token::Ink4),
    };
    let name = cell(
        app,
        route_preview::step_name(step.step, routing),
        name_ink,
        true,
    );
    let name = if step.outcome == ConfigRouteOutcome::NeverReached {
        name.line_through()
    } else {
        name
    };
    let reason = if step.outcome == ConfigRouteOutcome::NeverReached {
        format!("never reached · {}", step.reason)
    } else {
        step.reason.clone()
    };
    let words = view()
        .flex_row()
        .flex_wrap()
        .flex_1()
        .min_w(px(0.0))
        .gap(beside(app.form, 8.0))
        .child(name)
        .child(cell(app, reason, Token::Ink3, false));
    view()
        .test_id(&format!("route-step-{at}"))
        // One sentence for assistive technology, the mark said as its outcome.
        .accessible(true)
        .label(format!(
            "{}: {outcome}. {}",
            route_preview::step_name(step.step, routing),
            step.reason
        ))
        .flex_row()
        .items_start()
        .gap(beside(app.form, 8.0))
        .min_w(px(0.0))
        .child(cell(app, mark, mark_ink, true))
        .child(words)
        .into_element()
}

/// The profile picked, with ways to it and to the rule that matched, and the routing label;
/// or why dispatch would be refused.
fn result(app: AppState, verdict: &Verdict, names: Memo<Names>) -> AnyElement {
    let mut parts: Vec<AnyElement> = Vec::new();
    let label = match verdict {
        Verdict::Picks {
            profile,
            why,
            rule,
            label,
        } => {
            parts.push(cell(app, "Picks", Token::Ink3, false).into_element());
            if names.with_untracked(|names| names.drafted(profile)) {
                let name = profile.clone();
                parts.push(button(
                    app,
                    profile.clone(),
                    ButtonKind::Quiet,
                    "btn-route-profile",
                    move || {
                        let name = name.clone();
                        app.act(app.settings, move |state, _| {
                            state.choose_entry(Part::Profiles, name)
                        });
                    },
                ));
            } else {
                parts.push(cell(app, profile.clone(), Token::Ok, true).into_element());
            }
            parts.push(cell(app, format!("from {why}"), Token::Ink3, false).into_element());
            if let Some(index) = *rule {
                parts.push(button(
                    app,
                    format!("Show rule {}", index + 1),
                    ButtonKind::Quiet,
                    "btn-route-rule",
                    move || {
                        app.act(app.settings, move |state, _| {
                            state.show_config(&Path::rule(index, "profile"))
                        });
                    },
                ));
            }
            label.clone()
        }
        Verdict::Refused { why, label } => {
            parts.push(cell(app, why.clone(), Token::Fail, true).into_element());
            label.clone()
        }
    };
    if let Some(label) = label {
        parts.push(cell(app, format!("Routing label: {label}"), Token::Ink3, false).into_element());
    }
    view()
        .test_id("route-result")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(beside(app.form, 8.0))
        .min_w(px(0.0))
        .pt(px(if app.form == Form::Terminal { 0.0 } else { 6.0 }))
        .children(parts)
        .into_element()
}
