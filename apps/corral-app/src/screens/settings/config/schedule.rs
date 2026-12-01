//! The automation schedule over the rules (`model::settings::schedule`): a week of predicted
//! slots of the saved rules, or the same slots as a day-grouped agenda (the default when
//! narrow), in local time or UTC; a selected slot's details; the rules with no clock time; and
//! a rule card's preview of its draft's next slots. Nothing here edits or saves the config.
use jiff::tz::TimeZone;
use nsh_core::prelude::*;

use crate::model::settings::document;
use crate::model::settings::schedule::{
    self, Action, DAY_SHOWN, Detail, Entry, Layout, NOTHING, OBSERVED, PREDICTION, Pick, Preview,
    State, Week, Zone,
};
use crate::model::{Form, Id, Live as Record};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button, seg_named};
use crate::ui::kit::rows::list_row_wrap;
use crate::ui::kit::text::h3;
use crate::ui::term;
use crate::ui::tokens::Token;

/// Below this width (points) the agenda is the default and the week's days wrap.
const NARROW: f32 = 720.0;
/// The same in a terminal's page Cells.
const NARROW_CELLS: f32 = 100.0;

fn cell(app: AppState, words: impl Into<SharedString>, ink: Token, strong: bool) -> AnyElement {
    super::super::parts::cell(app, words, ink, strong).into_element()
}

/// A line of words a test can read by `id`.
fn line(
    app: AppState,
    id: &str,
    words: impl Into<SharedString>,
    ink: Token,
    strong: bool,
) -> AnyElement {
    super::super::parts::cell(app, words, ink, strong)
        .test_id(id)
        .into_element()
}

/// What the schedule reads, each held apart so a draft keystroke or the feed's clock tick works
/// nothing out again unless the saved set, the minute or the zone changed.
#[derive(Clone, Copy)]
pub struct Inputs {
    saved: Memo<Option<String>>,
    now: Memo<u64>,
    local: Memo<TimeZone>,
}

pub fn inputs(app: AppState) -> Inputs {
    Inputs {
        saved: computed(move || app.settings.with(|state| state.config.saved_view())),
        now: computed(move || app.feed.with(|feed| feed.now / 60 * 60)),
        local: computed(move || {
            app.feed
                .with(|feed| feed.time_zone.clone())
                .unwrap_or(TimeZone::UTC)
        }),
    }
}

/// The saved rules as the schedule reads them, or why there are none to read.
fn saved(inputs: Inputs) -> Result<toml_edit::DocumentMut, &'static str> {
    inputs.saved.with(|text| {
        let text = text
            .as_deref()
            .ok_or("The saved configuration is not loaded yet.")?;
        document::parse(text).map_err(|_| "The saved configuration is not valid TOML.")
    })
}

pub fn timetable(app: AppState, state: Signal<State>, inputs: Inputs) -> AnyElement {
    let room = signal(None::<f32>);
    let narrow = computed(move || match app.form {
        Form::Terminal => term::page_columns(app) < NARROW_CELLS,
        Form::Desktop => room.get().is_some_and(|width| width < NARROW),
        Form::Phone => true,
    });
    let week = computed(move || {
        let shown = state.with(|state| (state.week, state.zone));
        let doc = saved(inputs)?;
        let now = inputs.now.get();
        let local = inputs.local.get();
        let rules = schedule::rules(&doc);
        let state = State {
            week: shown.0,
            zone: shown.1,
            ..State::default()
        };
        Ok::<_, &'static str>(schedule::week(&rules, &state, &local, now))
    });
    let layout = computed(move || state.with(|state| state.layout(narrow.get())));
    let details = details(app, state, inputs);
    let body = dynamic(move || {
        let week = week.get();
        let layout = layout.get();
        let narrow = narrow.get();
        untracked(move || match week {
            Err(why) => cell(app, why, Token::Ink3, false),
            Ok(week) => match layout {
                Layout::Week => columns(app, state, &week, narrow),
                Layout::Agenda => agenda(app, state, details, &week),
            },
        })
    });
    // The week's columns are too narrow to hold the details: they open under the week.
    let under = dynamic(move || {
        let week = layout.get() == Layout::Week;
        untracked(move || {
            if week {
                shown_at(app, state, details, None)
            } else {
                view().into_element()
            }
        })
    });
    let quiet = dynamic(move || {
        let week = week.get();
        untracked(move || {
            let Ok(week) = week else {
                return view().into_element();
            };
            if week.quiet.is_empty() {
                return view().into_element();
            }
            view()
                .test_id("schedule-quiet")
                .gap(px(2.0))
                .child(cell(app, "Not on the clock", Token::Ink2, true))
                .children(week.quiet.into_iter().map(|quiet| {
                    view()
                        .test_id(&format!("schedule-quiet-{}", quiet.rule))
                        .child(cell(
                            app,
                            format!("{}: {}", quiet.rule, quiet.words),
                            Token::Ink2,
                            false,
                        ))
                        .into_element()
                }))
                .into_element()
        })
    });
    view()
        .test_id("schedule")
        .min_w(px(0.0))
        .gap(px(8.0))
        .on_layout(move |frame: &Bounds<Points>| {
            let width = Some(frame.size.width.0);
            if room.get_untracked() != width {
                room.set(width);
            }
        })
        .child(h3(app, "Schedule", None))
        .child(cell(app, PREDICTION, Token::Ink3, false))
        .child(controls(app, state, week, layout))
        .child(body)
        .child(under)
        .child(quiet)
        .into_element()
}

fn controls(
    app: AppState,
    state: Signal<State>,
    week: Memo<Result<Week, &'static str>>,
    layout: Memo<Layout>,
) -> AnyElement {
    let act = move |action: Action| state.update(|state| state.act(action));
    let step = [
        ("Previous week", "btn-schedule-earlier", Action::Earlier),
        ("Today", "btn-schedule-today", Action::Today),
        ("Next week", "btn-schedule-later", Action::Later),
    ]
    .into_iter()
    .map(|(label, id, action)| {
        button(app, label, ButtonKind::Ghost, id, move || {
            act(action.clone())
        })
    });
    let range = dynamic(move || {
        let words = week.with(|week| {
            week.as_ref()
                .map(|week| (week.range.clone(), week.zone.clone()))
                .unwrap_or_default()
        });
        untracked(move || {
            view()
                .min_w(px(0.0))
                .child(line(app, "schedule-range", words.0, Token::Ink, true))
                .child(line(
                    app,
                    "schedule-zone",
                    format!("Times in {}", words.1),
                    Token::Ink2,
                    false,
                ))
                .into_element()
        })
    });
    view()
        .min_w(px(0.0))
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .items_center()
                .children(step),
        )
        .child(range)
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(seg_named(
                    app,
                    "Time zone",
                    &[(Zone::Local, "Local time"), (Zone::Utc, "UTC")],
                    move || state.with(|state| state.zone),
                    move |zone| act(Action::Zone(zone)),
                    "seg-schedule-zone",
                ))
                .child(seg_named(
                    app,
                    "View",
                    &[(Layout::Week, "Week"), (Layout::Agenda, "Agenda")],
                    move || layout.get(),
                    move |layout| act(Action::Layout(layout)),
                    "seg-schedule-view",
                )),
        )
        .into_element()
}

/// A slot as a selectable row: its time over its rule, both wrapping, so a dense entry stays
/// inside its day column and its whole row is the target.
fn slot(app: AppState, state: Signal<State>, entry: &Entry) -> AnyElement {
    let pick = entry.pick();
    let mine = pick.clone();
    let (when, what) = entry.lines();
    list_row_wrap(
        app,
        entry.label(),
        entry.id(),
        move || state.with(|state| state.picked.as_ref() == Some(&mine)),
        move || state.update(|state| state.act(Action::Pick(pick.clone()))),
        vec![
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(cell(app, when, Token::Ink, true))
                .child(cell(app, what, Token::Ink2, false))
                .into_element(),
        ],
    )
}

/// The week as seven day columns, side by side when there is room, wrapping when narrow.
fn columns(app: AppState, state: Signal<State>, week: &Week, narrow: bool) -> AnyElement {
    let days = week.days.iter().map(|day| {
        let mut parts = vec![cell(
            app,
            if day.today {
                format!("{} · Today", day.title)
            } else {
                day.title.clone()
            },
            if day.today { Token::Ink } else { Token::Ink2 },
            true,
        )];
        parts.extend(
            day.entries
                .iter()
                .take(DAY_SHOWN)
                .map(|entry| slot(app, state, entry)),
        );
        let rest = day.entries.len().saturating_sub(DAY_SHOWN);
        if rest > 0 {
            parts.push(cell(
                app,
                format!("+{rest} more in Agenda"),
                Token::Ink3,
                false,
            ));
        }
        view()
            .test_id(&format!("schedule-day-{}", day.date))
            .min_w(px(if narrow { 140.0 } else { 0.0 }))
            .flex_1()
            .gap(px(4.0))
            .children(parts)
            .into_element()
    });
    view()
        .test_id("schedule-week")
        .min_w(px(0.0))
        .flex_row()
        .when(narrow, |v| v.flex_wrap())
        .gap(px(6.0))
        .items_start()
        .children(days)
        .into_element()
}

/// The same days as a chronological list, only the days with slots. A selected slot's details
/// open right under it.
fn agenda(
    app: AppState,
    state: Signal<State>,
    details: Memo<Option<Detail>>,
    week: &Week,
) -> AnyElement {
    let mut parts = Vec::new();
    if week.is_empty() {
        parts.push(cell(app, NOTHING, Token::Ink3, false));
    }
    for day in week.days.iter().filter(|day| !day.entries.is_empty()) {
        let title = if day.today {
            format!("{} · Today", day.title)
        } else {
            day.title.clone()
        };
        parts.push(
            view()
                .test_id(&format!("schedule-agenda-{}", day.date))
                .gap(px(4.0))
                .child(cell(app, title, Token::Ink, true))
                .children(day.entries.iter().flat_map(|entry| {
                    [
                        slot(app, state, entry),
                        shown_at(app, state, details, Some(entry.pick())),
                    ]
                }))
                .into_element(),
        );
    }
    view()
        .test_id("schedule-agenda")
        .min_w(px(0.0))
        .gap(px(8.0))
        .children(parts)
        .into_element()
}

/// The selected slot's details, if the saved rule still has that slot.
fn details(app: AppState, state: Signal<State>, inputs: Inputs) -> Memo<Option<Detail>> {
    let picked = computed(move || state.with(|state| state.picked.clone()));
    let health = computed(move || {
        let rule = picked.get()?.rule;
        app.feed.with(|feed| {
            feed.settings
                .as_ref()?
                .automations
                .iter()
                .find(|health| health.rule == rule)
                .cloned()
        })
    });
    computed(move || {
        let pick = picked.get()?;
        let zone = state.with(|state| state.zone(&inputs.local.get()));
        let doc = saved(inputs).ok()?;
        let rules = schedule::rules(&doc);
        let health = health.get();
        schedule::detail(
            &doc,
            &rules,
            &pick,
            &zone,
            inputs.now.get(),
            health.as_ref(),
        )
    })
}

/// The details where `at` is the selected slot (`None`: wherever one is selected), scrolled
/// into view when they open, so the press that selected the slot visibly opens them.
fn shown_at(
    app: AppState,
    state: Signal<State>,
    details: Memo<Option<Detail>>,
    at: Option<Pick>,
) -> AnyElement {
    let here = computed(move || {
        let picked = state.with(|state| state.picked.clone());
        at.is_none() || (picked.is_some() && picked == at)
    });
    dynamic(move || {
        let shown = here.get().then(|| details.get()).flatten();
        untracked(move || match shown {
            Some(detail) => revealed(panel(app, state, detail)),
            None => view().into_element(),
        })
    })
    .into_element()
}

/// `element` brought into the nearest scrolling view's viewport once it is laid out.
fn revealed(element: AnyElement) -> AnyElement {
    let handle = element_ref();
    effect(move || {
        after_answer(move || {
            handle.reveal(RevealOptions::default().vertical(ScrollAlignment::Nearest));
        });
    });
    view()
        .element_ref(&handle)
        .min_w(px(0.0))
        .child(element)
        .into_element()
}

fn panel(app: AppState, state: Signal<State>, detail: Detail) -> AnyElement {
    const LINE: &str = "schedule-detail-line";
    let fact = |label: &str, words: String| {
        line(app, LINE, format!("{label}: {words}"), Token::Ink2, false)
    };
    let mut parts = vec![
        h3(app, detail.rule.clone(), None),
        line(app, LINE, detail.at, Token::Ink, true),
        line(
            app,
            LINE,
            "Scheduled: a prediction, not a delivery or completion record.",
            Token::Ink3,
            false,
        ),
        fact("Agent", detail.agent),
        fact("Instructions", detail.instructions),
        fact("Recurrence", detail.recurrence),
        line(app, LINE, "Next scheduled slots:", Token::Ink2, false),
    ];
    parts.extend(
        detail
            .next
            .into_iter()
            .map(|next| line(app, LINE, format!("• {next}"), Token::Ink2, false)),
    );
    parts.extend(
        detail
            .observed
            .into_iter()
            .map(|words| line(app, LINE, words, Token::Ink2, false)),
    );
    parts.push(cell(app, OBSERVED, Token::Ink3, false));
    if let Some(error) = detail.error {
        parts.push(cell(app, error, Token::Fail, false));
    }
    let mut buttons = Vec::new();
    if let Some(chat) = detail.chat {
        let session = Id::new(&chat);
        buttons.push(button(
            app,
            format!("Open session {chat}"),
            ButtonKind::Ghost,
            "btn-schedule-session",
            move || app.open_live(Record::Session(session.clone())),
        ));
    }
    buttons.push(button(
        app,
        "Close",
        ButtonKind::Ghost,
        "btn-schedule-close",
        move || state.update(|state| state.act(Action::Close)),
    ));
    parts.push(
        view()
            .flex_row()
            .flex_wrap()
            .gap(px(6.0))
            .children(buttons)
            .into_element(),
    );
    view()
        .test_id("schedule-detail")
        .min_w(px(0.0))
        .gap(px(4.0))
        .children(parts)
        .into_element()
}

/// A time rule's next slots as its draft stands, labelled as a draft until it is saved.
pub fn preview(app: AppState, state: Signal<State>, inputs: Inputs, id: String) -> AnyElement {
    let test_id = format!("config-automation-preview-{id}");
    let line_id = format!("{test_id}-line");
    // Only this rule's timing keys: an edit elsewhere in the draft works nothing out below.
    let rule = id.clone();
    let draft = computed(move || {
        app.settings.with(|settings| {
            document::parse(&settings.config.view())
                .ok()
                .map(|doc| schedule::rule_source(&doc, &rule))
        })
    });
    let rule = id.clone();
    let kept = computed(move || {
        saved(inputs)
            .ok()
            .map(|doc| schedule::rule_source(&doc, &rule))
    });
    let shown = computed(move || {
        let zone = state.with(|state| state.zone(&inputs.local.get()));
        let draft = document::parse(&draft.get()?).ok()?;
        let saved = kept.get().and_then(|text| document::parse(&text).ok());
        let now = inputs.now.get();
        Some(schedule::preview(saved.as_ref(), &draft, &id, &zone, now))
    });
    dynamic(move || {
        let shown = shown.get();
        untracked(|| {
            let mut lines = Vec::new();
            match &shown {
                None | Some(Preview::None) => {}
                Some(Preview::Unsupported(why)) => {
                    lines.push(line(
                        app,
                        &line_id,
                        format!("No preview: {why}"),
                        Token::Fail,
                        false,
                    ));
                }
                Some(preview @ Preview::Dates { dates, draft, .. }) => {
                    let ink = if *draft { Token::Ink } else { Token::Ink2 };
                    lines.push(line(app, &line_id, preview.title(), ink, *draft));
                    lines.extend(
                        dates.iter().map(|date| {
                            line(app, &line_id, format!("• {date}"), Token::Ink2, false)
                        }),
                    );
                }
            }
            view().test_id(&test_id).children(lines).into_element()
        })
    })
    .into_element()
}
