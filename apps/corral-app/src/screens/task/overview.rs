//! The task page's Overview: Planning metadata, Description (the body's Markdown), Children (a plan's), Depends
//! on, then Pipeline, Checks (each round's gate and review), Runs (each opening its session,
//! the live reviewer's included) and Artifacts (the finder, narrowed to the task). On a wide
//! desktop what is read (Description, Checks with the reviewer's notes, Children, Depends on)
//! stands beside a rail of what is placed (Pipeline, Runs, Artifacts); elsewhere one column.

use corral_types::Status;
use nsh_core::prelude::*;

use crate::model::cite;
use crate::model::review::{ReadyLink, Rounds};
use crate::model::tasks::{self, meta, page};
use crate::model::work::Press;
use crate::model::{Form, Hue, Id};
use crate::screens::cites::rows;
use crate::screens::markdown::{markdown, provide_embedded_styles};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::more::press;
use crate::ui::kit::status::pipeline_rows;
use crate::ui::kit::text::dim;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, MEASURE_PROSE, Token, color};

use super::candidate::brief::chain;
use super::parts::{block, linked, plain_row, quiet, run};

/// The least width of a desktop page whose blocks stand in two columns.
const TWO_COLUMNS: f32 = 900.0;
/// How much faster the main column grows than the rail, and the rail's least and most width:
/// the rail grows with the page but the longest text (the description, the reviewer's notes)
/// keeps the larger share.
const MAIN_SHARE: f32 = 1.6;
const RAIL_MIN: f32 = 340.0;
const RAIL_MAX: f32 = 520.0;

/// The Overview of task `id`. When the task is a multi-task Plan (has children), its progress
/// strip and child tasks lead above the folded plan specification so status is scannable at once.
pub(crate) fn overview(app: AppState, id: Id) -> AnyElement {
    let form = app.form;
    let width = signal(0.0_f32);
    let wide = computed(move || form == Form::Desktop && width.get() >= TWO_COLUMNS);
    let plan_id = id.clone();
    let is_plan = computed(move || {
        app.feed
            .with(|feed| !page::children(feed, plan_id.as_str()).is_empty())
    });
    let metadata = metadata(app, id.clone(), is_plan);
    let body = dynamic(move || {
        let wide = wide.get();
        let plan = is_plan.get();
        let id = id.clone();
        untracked(move || {
            let description = description(app, id.clone(), plan);
            let children = children(app, id.clone());
            let depends = depends(app, id.clone());
            let checks = checks(app, id.clone());
            let runs = runs(app, id.clone());
            let artifacts = artifacts(app, id.clone());
            if wide {
                let left = if plan {
                    view()
                        .child(children)
                        .child(description)
                        .child(checks)
                        .child(depends)
                } else {
                    view()
                        .child(description)
                        .child(checks)
                        .child(children)
                        .child(depends)
                };
                return view()
                    .flex_row()
                    .gap(px(28.0))
                    .child(left.flex_1().flex_grow(MAIN_SHARE).min_w(px(0.0)))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(RAIL_MIN))
                            .max_w(px(RAIL_MAX))
                            .child(pipeline(app, id))
                            .child(runs)
                            .child(artifacts),
                    )
                    .into_element();
            }
            if plan {
                view()
                    .child(children)
                    .child(description)
                    .child(depends)
                    .child(pipeline(app, id))
                    .child(checks)
                    .child(runs)
                    .child(artifacts)
                    .into_element()
            } else {
                view()
                    .child(description)
                    .child(children)
                    .child(depends)
                    .child(pipeline(app, id))
                    .child(checks)
                    .child(runs)
                    .child(artifacts)
                    .into_element()
            }
        })
    });
    let page = view()
        .test_id("task-overview")
        .on_layout(move |frame: &Bounds<Points>| width.set(frame.size.width.0))
        .child(metadata)
        .child(body);
    match form {
        Form::Terminal => page.child(term::blank()).into_element(),
        Form::Desktop => page.py(px(16.0)).into_element(),
        Form::Phone => page.px(px(18.0)).py(px(14.0)).into_element(),
    }
}

/// Foldable disclosure block for long plan specifications and metadata on multi-task Plan pages.
fn plan_fold(
    app: AppState,
    title: &'static str,
    summary: String,
    content: impl Fn() -> AnyElement + 'static,
) -> AnyElement {
    let form = app.form;
    let open = signal(false);
    let head = view()
        .role(AccessibilityRole::Button)
        .label(format!("{title}, {summary}"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(open.get()),
            ..AccessibilityState::default()
        })
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .on_press(move || open.update(|v| *v = !*v))
        .when(form != Form::Terminal, |row| {
            row.min_h(px(34.0))
                .px(px(12.0))
                .hover(|s| s.bg(color(Token::Hover)))
        })
        .child(
            text(move || if open.get() { "▾" } else { "▸" })
                .flex_shrink_0()
                .text_color(color(Token::Ink3)),
        )
        .child(
            text(title)
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(Token::Ink))
                .when(form != Form::Terminal, |t| {
                    t.font_family(FONT_TEXT).text_size(px(12.5))
                }),
        )
        .child(
            dim(app, summary)
                .number_of_lines(1u32)
                .truncate()
                .flex_1()
                .min_w(px(0.0))
                .when(form != Form::Terminal, |s| s.text_right()),
        );
    let body = dynamic(move || {
        open.get().then(|| {
            let inner = untracked(&content);
            match form {
                Form::Terminal => inner,
                _ => view()
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_t(px(1.0))
                    .border_color(color(Token::Rule))
                    .child(inner)
                    .into_element(),
            }
        })
    });
    let frame = view().child(head).child(body);
    match form {
        Form::Terminal => frame.child(term::blank()).into_element(),
        _ => view()
            .pb(px(14.0))
            .child(
                frame
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(color(Token::Rule))
                    .bg(color(Token::Surface))
                    .overflow_hidden(),
            )
            .into_element(),
    }
}

/// Keep the estimates and full set of labels readable even when the page's heading truncates.
fn metadata(app: AppState, id: Id, is_plan: Memo<bool>) -> AnyElement {
    let line = computed(move || app.feed.with(|feed| tasks::line(feed, id.as_str())));
    dynamic(move || {
        let line = line.get()?;
        let plan = is_plan.get();
        let estimates = format!(
            "Size {} · Difficulty {}",
            meta::size_word(line.size.as_deref()),
            meta::difficulty_word(line.difficulty)
        );
        let tags = line.tags.clone();
        let build = move || {
            let labels = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(if app.form == Form::Terminal {
                    term::cells(1.0)
                } else {
                    px(6.0)
                })
                .child(dim(app, "Tags"))
                .when(tags.is_empty(), |row| row.child(dim(app, meta::UNTAGGED)))
                .children(tags.iter().cloned().map(|tag| chip(app, tag, Hue::Neutral)));
            view()
                .test_id("task-metadata")
                .child(dim(app, estimates.clone()))
                .child(labels)
                .into_element()
        };
        Some(if plan {
            let summary = format!(
                "Size {} · {}",
                meta::size_word(line.size.as_deref()),
                meta::difficulty_word(line.difficulty)
            );
            plan_fold(app, "Planning", summary, build)
        } else {
            block(app, "Planning", None, build())
        })
    })
}

/// The body's Markdown, exactly as the engine stores it, kept to a readable line on desktop.
fn description(app: AppState, id: Id, folded_by_default: bool) -> AnyElement {
    let origin = {
        let id = id.clone();
        computed(move || {
            app.feed
                .with(|feed| crate::model::files::mention::task_origin(feed, id.as_str()))
        })
    };
    let body = computed(move || {
        app.feed
            .with(|feed| tasks::facts(feed, id.as_str()).and_then(|facts| facts.body))
    });
    provide_embedded_styles(app);
    dynamic(move || {
        let Some(body) = body.get() else {
            if folded_by_default {
                return view().into_element();
            }
            return block(
                app,
                page::DESCRIPTION,
                None,
                quiet(app, page::NO_DESCRIPTION),
            );
        };
        let cites = cite::cites(&body);
        let preview = body
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .to_owned();
        let build_prose = move || {
            let content = view()
                .when(app.form == Form::Desktop, |prose| {
                    prose.max_w(px(MEASURE_PROSE))
                })
                .child(crate::screens::mentions::with_origin(origin, {
                    let body = body.clone();
                    move || markdown(app, &body, false)
                }))
                .into_element();
            let cited = (!cites.is_empty()).then(|| {
                view()
                    .test_id("task-cited")
                    .child(block(
                        app,
                        cite::CITED,
                        Some(cites.len().to_string()),
                        rows(app, cites.clone()),
                    ))
                    .into_element()
            });
            view().child(content).children(cited).into_element()
        };
        if folded_by_default {
            return plan_fold(app, "Plan specification", preview, build_prose);
        }
        block(app, page::DESCRIPTION, None, build_prose())
    })
}

/// Segmented status strip over a multi-task Plan's child tasks (`2 done · 1 review · 1 running`).
fn plan_progress(app: AppState, list: &[page::Linked]) -> AnyElement {
    let total = list.len();
    let mut done = 0usize;
    let mut review = 0usize;
    let mut running = 0usize;
    let mut blocked = 0usize;
    for child in list {
        match child.status {
            Some(Status::Done) => done += 1,
            Some(Status::Review) => review += 1,
            Some(Status::Running) => running += 1,
            Some(Status::Blocked) => blocked += 1,
            _ => {}
        }
    }
    let waiting = total.saturating_sub(done + review + running + blocked);
    let mut parts = Vec::new();
    if done > 0 {
        parts.push(format!("{done} done"));
    }
    if blocked > 0 {
        parts.push(format!("{blocked} blocked"));
    }
    if review > 0 {
        parts.push(format!("{review} in review"));
    }
    if running > 0 {
        parts.push(format!("{running} running"));
    }
    if waiting > 0 {
        parts.push(format!("{waiting} waiting"));
    }
    let pct = (done * 100).checked_div(total).unwrap_or(0);
    let line = dim(app, format!("{} · {pct}% landed", parts.join(" · ")));
    if app.form == Form::Terminal || total == 0 {
        return line.into_element();
    }
    let seg = |count: usize, fill: AdaptiveColor| {
        (count > 0).then(|| {
            view()
                .h_full()
                .w(relative(count as f32 / total as f32))
                .bg(fill)
        })
    };
    let bar = view()
        .flex_row()
        .h(px(6.0))
        .w_full()
        .gap(px(2.0))
        .rounded(px(99.0))
        .bg(color(Token::BgSunk))
        .overflow_hidden()
        .children(seg(done, hue_ink(Hue::Ok)))
        .children(seg(blocked + review, hue_ink(Hue::You)))
        .children(seg(running, hue_ink(Hue::Worker)))
        .children(seg(waiting, color(Token::Rule2)));
    view()
        .test_id("plan-progress")
        .gap(px(6.0))
        .pb(px(10.0))
        .child(line)
        .child(bar)
        .into_element()
}

/// A plan's children with segmented progress; nothing for a task without any.
fn children(app: AppState, id: Id) -> AnyElement {
    let list = computed(move || app.feed.with(|feed| page::children(feed, id.as_str())));
    dynamic(move || {
        let list = list.get();
        (!list.is_empty()).then(|| {
            let progress = plan_progress(app, &list);
            let rows: Vec<AnyElement> = list.iter().map(|child| linked(app, child)).collect();
            let list_box = match app.form {
                Form::Terminal => view().children(rows).into_element(),
                _ => view()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(color(Token::Rule))
                    .bg(color(Token::Surface))
                    .overflow_hidden()
                    .px(px(6.0))
                    .py(px(4.0))
                    .children(rows)
                    .into_element(),
            };
            block(
                app,
                page::CHILDREN,
                Some(list.len().to_string()),
                view().child(progress).child(list_box).into_element(),
            )
        })
    })
}

/// What the task depends on; nothing for a task that depends on none.
fn depends(app: AppState, id: Id) -> AnyElement {
    let list = computed(move || app.feed.with(|feed| page::depends(feed, id.as_str())));
    dynamic(move || {
        let list = list.get();
        (!list.is_empty()).then(|| {
            let rows: Vec<AnyElement> = list.iter().map(|task| linked(app, task)).collect();
            block(
                app,
                page::DEPENDS,
                None,
                view().children(rows).into_element(),
            )
        })
    })
}

/// Run, gate, review and land, spelled out.
pub(crate) fn pipeline(app: AppState, id: Id) -> AnyElement {
    let steps = computed(move || {
        app.feed
            .with(|feed| tasks::line(feed, id.as_str()).map(|line| line.pipeline))
    });
    dynamic(move || {
        steps.get().map(|steps| {
            block(
                app,
                page::PIPELINE,
                None,
                view()
                    .test_id("pipeline")
                    .child(pipeline_rows(app, &steps))
                    .into_element(),
            )
        })
    })
}

/// The current gate and review, then the remaining recorded attempts grouped by round.
fn checks(app: AppState, id: Id) -> AnyElement {
    let model = computed(move || {
        app.feed.with(|feed| {
            tasks::task_at(feed, id.as_str())
                .map(|task| crate::model::review::checks(feed, &task))
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        let (links, rounds): (Vec<ReadyLink>, Option<Rounds>) = model.get();
        let note = rounds.as_ref().and_then(|rounds| rounds.count.clone());
        let history = rounds
            .filter(|rounds| !rounds.rounds.is_empty())
            .map(|rounds| {
                let gap = px(if app.form == Form::Terminal { 0.0 } else { 8.0 });
                view()
                    .pt(gap)
                    .child(quiet(app, rounds.heading))
                    .children(
                        rounds
                            .rounds
                            .into_iter()
                            .map(|round| {
                                view()
                                    .pt(gap)
                                    .child(quiet(app, round.title))
                                    .child(chain(app, &round.links))
                                    .into_element()
                            })
                            .collect::<Vec<_>>(),
                    )
                    .into_element()
            });
        let content = if links.is_empty() && history.is_none() {
            quiet(app, page::NO_CHECKS)
        } else {
            view()
                .child(chain(app, &links))
                .children(history)
                .into_element()
        };
        block(app, page::CHECKS, note, content)
    })
}

/// The task's runs, each opening its session.
fn runs(app: AppState, id: Id) -> AnyElement {
    let list = computed(move || app.feed.with(|feed| page::runs(feed, id.as_str())));
    dynamic(move || {
        let list = list.get();
        let content = if list.is_empty() {
            quiet(app, page::NO_RUNS)
        } else {
            let rows: Vec<AnyElement> = list.iter().map(|line| run(app, line)).collect();
            view().children(rows).into_element()
        };
        block(app, page::RUNS, None, content)
    })
}

/// The task's References, Reports and Proof, each a short list left out when empty, then the
/// finder narrowed to the task.
fn artifacts(app: AppState, id: Id) -> AnyElement {
    let list = {
        let id = id.clone();
        computed(move || app.feed.with(|feed| page::artifacts(feed, id.as_str())))
    };
    dynamic(move || {
        let list = list.get();
        let id = id.clone();
        let find = button(
            app,
            page::FIND,
            ButtonKind::Ghost,
            "btn-find-artifacts",
            move || {
                press(app, Press::FindArtifacts(id.clone()));
            },
        );
        let find = view()
            .flex_row()
            .pt(px(if app.form == Form::Terminal { 0.0 } else { 8.0 }))
            .child(find)
            .into_element();
        if list.is_empty() {
            let content = view()
                .child(quiet(app, page::NO_ARTIFACTS))
                .child(find)
                .into_element();
            return block(app, page::ARTIFACTS, None, content);
        }
        let last = list.len() - 1;
        let mut find = Some(find);
        let blocks: Vec<AnyElement> = list
            .iter()
            .enumerate()
            .map(|(at, group)| {
                let lines = group.lines.iter().map(|line| {
                    plain_row(app, line.kind.clone(), line.title.clone(), line.at.clone())
                });
                let content = view()
                    .children(lines)
                    .children(group.more.clone().map(|more| quiet(app, more)))
                    .children(if at == last { find.take() } else { None })
                    .into_element();
                block(app, group.heading, None, content)
            })
            .collect();
        view().children(blocks).into_element()
    })
}
