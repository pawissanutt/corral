//! The dashboard's right half: what Corral is doing. Working as lanes over today, then tasks by
//! status, the projects (or the scoped project's facts), today's cost, the latest events, what
//! just finished and the burn-up. Every panel links to the page holding its detail; a project
//! row scopes every page. Each panel follows its own facts.

use corral_protocol::detail::DetailRef;
use nsh_core::prelude::*;

use crate::model::home::{self, Lane};
use crate::model::hue::Hue;
use crate::model::projects::Scope;
use crate::model::status::status_look;
use crate::model::timeline::{BurnupScope, Kind};
use crate::model::{Destination, Form};
use crate::state::AppState;
use crate::ui::kit::hint::tip;
use crate::ui::kit::marks::{hue_fill, hue_ink};
use crate::ui::kit::status::look_mark;
use crate::ui::term;
use crate::ui::tokens::{Token, color};

use super::parts::{Link, bar, empty, figure, line, panel, words};

/// How many events the Latest events panel lists.
const LATEST: usize = 6;

fn go(app: AppState, words: impl Into<String>, to: Destination) -> Link {
    Link {
        words: words.into(),
        test_id: format!("link-{}", to.slug()),
        press: Box::new(move || app.go(to)),
    }
}

/// Keeps a detail the dashboard reads requested while it shows: again when the request changes
/// (a new day, the clock arriving).
fn keep(app: AppState, request: Memo<Option<DetailRef>>) {
    effect(move || {
        if app.daemon()
            && let Some(request) = request.get()
        {
            untracked(|| app.load(request));
        }
    });
}

/// A panel drawn again whenever what it shows changes.
fn following<T: Clone + PartialEq + 'static>(
    shown: Memo<T>,
    draw: impl Fn(T) -> AnyElement + 'static,
) -> AnyElement {
    dynamic(move || {
        let value = shown.get();
        untracked(|| draw(value))
    })
    .into_element()
}

/// Working as lanes over today: each working thing's runs, checks and waits on one track.
pub(super) fn working(app: AppState, scope: Memo<Scope>) -> AnyElement {
    let request = computed(move || app.feed.with(home::lanes_request));
    keep(app, request);
    let shown = computed(move || {
        let scope = scope.get();
        app.feed.with(|feed| home::lanes(feed, &scope))
    });
    following(shown, move |(lanes, from)| {
        let count = lanes.len();
        let body = if lanes.is_empty() {
            empty(app, "Nothing is working.")
        } else {
            let key = home::legend(&lanes);
            view()
                .children(
                    lanes
                        .into_iter()
                        .map(|lane| lane_row(app, lane))
                        .collect::<Vec<_>>(),
                )
                .when(app.form != Form::Terminal && !key.is_empty(), |body| {
                    body.child(legend(app.form, &key))
                })
                .into_element()
        };
        panel(
            app,
            "panel-working",
            format!("{} {count}", home::WORKING),
            from.map(|from| format!("today, {from} to now")),
            Some(go(app, "Timeline", Destination::Timeline)),
            body,
        )
    })
}

fn lane_row(app: AppState, lane: Lane) -> AnyElement {
    let form = app.form;
    let live = lane.live.clone();
    let spoken = format!(
        "{} {}, {}, {}; today: {}",
        lane.id,
        lane.title,
        lane.word,
        lane.now,
        lane.track.words()
    );
    let names = view()
        .flex_1()
        .min_w(px(0.0))
        .child(words(form, lane.title, 12.5, Token::Ink).font_weight(FontWeight::SEMIBOLD))
        .when(form != Form::Terminal && !lane.now.is_empty(), |names| {
            names.child(words(form, lane.now.clone(), 11.5, Token::Ink3))
        });
    line(
        app,
        crate::model::list::row_id(&lane.live),
        spoken,
        vec![
            look_mark(app, lane.look, lane.word),
            figure(form, lane.id.to_string(), 12.0, Token::Ink2).into_element(),
            names.into_element(),
            track(form, &lane.track),
            // A fixed column, so every lane's track starts and ends at the same place.
            figure(form, lane.age, 11.5, Token::Ink3)
                .when(form != Form::Terminal, |age| {
                    age.min_w(px(40.0)).text_right()
                })
                .into_element(),
        ],
        move || app.open_live(live.clone()),
    )
}

/// A graphical track's width and height, and the inset of its band.
const TRACK_WIDTH: f32 = 184.0;
const TRACK_HEIGHT: f32 = 18.0;
const BAND_INSET: f32 = 4.0;

/// A lane's track over the plotted part of today, from its start to now. Each phase has its own
/// shape as well as its hue: a run fills the band, a review is a narrower bar, an idle stretch a
/// thin line, a wait an outlined box (dashed while awaiting acceptance), and an instant a mark
/// taller than the band. A span too short to show its length is a mark of its own phase at its
/// start, never a longer bar. A track without spans says why in words.
fn track(form: Form, track: &home::Track) -> AnyElement {
    if form == Form::Terminal {
        return cell_track(track);
    }
    let base = view()
        .relative()
        .flex_shrink_0()
        .w(px(TRACK_WIDTH))
        .h(px(TRACK_HEIGHT))
        .role(AccessibilityRole::Image)
        .label(track.words());
    let drawn = match track.note() {
        Some(note) => base
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .when(matches!(track, home::Track::Recorded(_)), |noted| {
                noted
                    .border_1()
                    .border_dashed()
                    .border_color(color(Token::Rule2))
            })
            .child(words(form, note, 10.5, Token::Ink3)),
        None => base
            .child(
                view()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .top(px(BAND_INSET))
                    .bottom(px(BAND_INSET))
                    .rounded(px(2.0))
                    .bg(color(Token::BgSunk))
                    .border_1()
                    .border_color(color(Token::Rule)),
            )
            // Instants first, so a brief span at the same minute stays drawn over its mark.
            .children(
                track
                    .segments()
                    .iter()
                    .filter(|segment| segment.instant())
                    .chain(track.segments().iter().filter(|segment| !segment.instant()))
                    .map(span)
                    .collect::<Vec<_>>(),
            ),
    };
    tip(form, drawn, track.words().into()).into_element()
}

/// One span in its phase's shape.
fn span(segment: &home::Segment) -> AnyElement {
    let ink = hue_ink(segment.hue());
    let (inset, fill, outline) = phase_shape(segment.kind);
    if segment.instant() || segment.brief() {
        let mark = view().absolute();
        let mark = if segment.instant() {
            // Taller than the band.
            mark.top(px(1.0)).bottom(px(1.0)).w(px(2.0)).bg(ink)
        } else {
            // A brief span keeps its phase's height; a wait, too narrow for its outline to
            // tell solid from dashed, is a small box when blocked and a pair of bars when
            // awaiting acceptance.
            let mark = mark.top(px(inset)).bottom(px(inset));
            match segment.kind {
                Kind::Ask => mark
                    .w(px(6.0))
                    .bg(hue_fill(segment.hue()))
                    .border_1()
                    .border_color(ink),
                Kind::Held => mark.w(px(5.0)).border_l_1().border_r_1().border_color(ink),
                _ => mark.w(px(2.0)).bg(match fill {
                    Fill::Quiet => color(Token::Ink3),
                    Fill::Ink | Fill::Ground => ink,
                }),
            }
        };
        // Past the middle the mark ends at its instant, so one at now stays inside the track.
        return if segment.from > 0.5 {
            mark.right(relative(1.0 - segment.from))
        } else {
            mark.left(relative(segment.from))
        }
        .into_element();
    }
    view()
        .absolute()
        .top(px(inset))
        .bottom(px(inset))
        .left(relative(segment.from))
        .w(relative(segment.to - segment.from))
        .rounded(px(1.0))
        .bg(match fill {
            Fill::Ink => ink,
            Fill::Quiet => color(Token::Ink3),
            Fill::Ground => hue_fill(segment.hue()),
        })
        .when(outline != Outline::None, |bar| {
            bar.border_1().border_color(ink)
        })
        .when(outline == Outline::Dashed, |bar| bar.border_dashed())
        .into_element()
}

enum Fill {
    Ink,
    Quiet,
    Ground,
}

#[derive(PartialEq)]
enum Outline {
    None,
    Solid,
    Dashed,
}

/// A lasting phase's inset from the track's top and bottom, its fill and its outline.
fn phase_shape(kind: Kind) -> (f32, Fill, Outline) {
    match kind {
        Kind::Review => (BAND_INSET + 1.5, Fill::Ink, Outline::None),
        Kind::Idle => (BAND_INSET + 2.5, Fill::Quiet, Outline::None),
        Kind::Ask => (BAND_INSET - 1.0, Fill::Ground, Outline::Solid),
        Kind::Held => (BAND_INSET - 1.0, Fill::Ground, Outline::Dashed),
        Kind::Run | Kind::Gate | Kind::Land | Kind::Drop | Kind::Reopen => {
            (BAND_INSET, Fill::Ink, Outline::None)
        }
    }
}

/// Working's key: each mark the lanes draw, in its shape, with its name.
fn legend(form: Form, key: &home::Key) -> AnyElement {
    let swatch = |segment: home::Segment, words_said: String| {
        view()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(
                view()
                    .relative()
                    .flex_shrink_0()
                    .w(px(16.0))
                    .h(px(TRACK_HEIGHT))
                    .child(span(&segment)),
            )
            .child(words(form, words_said, 11.0, Token::Ink3))
            .into_element()
    };
    let whole = |kind: Kind| home::Segment {
        from: 0.0,
        to: 1.0,
        kind,
        label: String::new(),
    };
    let mark = |kind: Kind| home::Segment {
        from: 0.5,
        to: 0.5,
        ..whole(kind)
    };
    let mut keys: Vec<AnyElement> = key
        .bars
        .iter()
        .map(|kind| swatch(whole(*kind), kind.label().to_owned()))
        .chain(
            key.brief
                .iter()
                .map(|kind| swatch(mark(*kind), format!("brief {}", kind.label()))),
        )
        .collect();
    // Every instant has one shape, so the key names exactly the instants drawn.
    if let Some(first) = key.instants.first() {
        let names: Vec<&str> = key.instants.iter().map(|kind| kind.label()).collect();
        keys.push(swatch(mark(*first), names.join(" or ")));
    }
    view()
        .test_id("working-key")
        .flex_row()
        .flex_wrap()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(6.0))
        .border_t_1()
        .border_color(color(Token::Rule))
        .accessibility_elements_hidden(true)
        .children(keys)
        .into_element()
}

/// How many Cells a terminal's track spans.
const TRACK_CELLS: usize = 16;

/// A lane's track in a terminal: one Cell per sixteenth of the plotted day in the glyph and hue
/// of the span covering it (the last one wins), `·` where nothing ran; a track without spans says
/// why in words.
fn cell_track(track: &home::Track) -> AnyElement {
    if let Some(note) = track.note() {
        return text(note)
            .number_of_lines(1u32)
            .truncate()
            .flex_shrink_0()
            .w(term::cells(TRACK_CELLS as f32))
            .text_color(color(Token::Ink3))
            .accessibility_elements_hidden(true)
            .into_element();
    }
    let mut cells: Vec<Option<Kind>> = vec![None; TRACK_CELLS];
    for segment in track.segments() {
        let first = ((segment.from * TRACK_CELLS as f32).floor() as usize).min(TRACK_CELLS - 1);
        // A span shorter than a Cell takes only the Cell it starts in, never two joined ones.
        let last = if (segment.to - segment.from) * (TRACK_CELLS as f32) < 1.0 {
            first + 1
        } else {
            ((segment.to * TRACK_CELLS as f32).ceil() as usize).max(first + 1)
        };
        for cell in cells.iter_mut().take(last.min(TRACK_CELLS)).skip(first) {
            *cell = Some(segment.kind);
        }
    }
    let mut runs: Vec<(Option<Kind>, usize)> = Vec::new();
    for cell in cells {
        match runs.last_mut() {
            Some((kind, count)) if *kind == cell => *count += 1,
            _ => runs.push((cell, 1)),
        }
    }
    view()
        .flex_row()
        .flex_shrink_0()
        .accessibility_elements_hidden(true)
        .children(runs.into_iter().map(|(kind, count)| {
            let (glyph, ink) = match kind {
                Some(kind) => (cell_glyph(kind), hue_ink(kind.hue())),
                None => ("·", color(Token::Ink4)),
            };
            text(glyph.repeat(count))
                .number_of_lines(1u32)
                .flex_shrink_0()
                .text_color(ink)
                .into_element()
        }))
        .into_element()
}

/// A phase's glyph in a terminal Cell, so phases differ without colour.
fn cell_glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Run | Kind::Reopen => "━",
        Kind::Review => "═",
        Kind::Idle => "┄",
        Kind::Ask => "▒",
        Kind::Held => "░",
        Kind::Gate | Kind::Land | Kind::Drop => "┃",
    }
}

/// The open tasks in scope by status, each opening Tasks.
pub(super) fn by_status(app: AppState, scope: Memo<Scope>) -> AnyElement {
    let form = app.form;
    let shown = computed(move || {
        let scope = scope.get();
        app.feed.with(|feed| home::by_status(feed, &scope))
    });
    following(shown, move |shown| {
        let (open, bars) = match shown {
            Ok(shown) => shown,
            Err(unknown) => {
                return panel(
                    app,
                    "panel-status",
                    "Tasks by status".into(),
                    None,
                    None,
                    empty(app, unknown),
                );
            }
        };
        let summary_bar = (form != Form::Terminal && open > 0).then(|| {
            let total = open.max(1) as f32;
            let segments: Vec<AnyElement> = bars
                .iter()
                .filter(|status| status.count > 0)
                .map(|status| {
                    let look = status_look(status.status);
                    let pct = ((status.count as f32 / total) * 100.0).round() as u32;
                    let pill = view()
                        .h_full()
                        .flex_grow((status.count as f32 / total).max(0.02))
                        .rounded(px(2.0))
                        .bg(hue_ink(look.hue));
                    tip(
                        form,
                        pill,
                        format!("{} {} ({pct}%)", status.count, status.word).into(),
                    )
                    .into_element()
                })
                .collect();
            view()
                .px(px(12.0))
                .pt(px(10.0))
                .pb(px(6.0))
                .child(
                    view()
                        .flex_row()
                        .w_full()
                        .h(px(10.0))
                        .gap(px(2.0))
                        .rounded(px(3.0))
                        .bg(color(Token::BgSunk))
                        .p(px(1.0))
                        .children(segments),
                )
                .into_element()
        });
        let width = match form {
            Form::Terminal => term::cells(12.0),
            Form::Desktop | Form::Phone => px(90.0),
        };
        let rows: Vec<AnyElement> = bars
            .into_iter()
            .map(|status| {
                let look = status_look(status.status);
                line(
                    app,
                    format!("status-{}", status.status.as_str()),
                    format!("{} {}", status.count, status.word),
                    vec![
                        look_mark(app, look, status.word),
                        words(form, status.word, 12.5, Token::Ink2)
                            .flex_1()
                            .into_element(),
                        bar(form, status.fraction, look.hue, width),
                        figure(form, status.count.to_string(), 12.0, Token::Ink)
                            .min_w(px(18.0))
                            .text_right()
                            .into_element(),
                    ],
                    move || app.go(Destination::Tasks),
                )
            })
            .collect();
        panel(
            app,
            "panel-status",
            "Tasks by status".into(),
            None,
            Some(go(app, format!("{open} open"), Destination::Tasks)),
            view().children(summary_bar).children(rows).into_element(),
        )
    })
}

/// Every project with what waits and works in it (a press scopes every page to it), or the
/// scoped project's facts.
pub(super) fn projects(app: AppState, scope: Memo<Scope>) -> AnyElement {
    let form = app.form;
    let shown = computed(move || {
        let scope = scope.get();
        app.feed.with(|feed| match scope.project() {
            Some(id) => (Some(id.clone()), Vec::new(), home::project_facts(feed, id)),
            None => (None, home::projects(feed), Vec::new()),
        })
    });
    following(shown, move |(scoped, lines, facts)| {
        if scoped.is_some() {
            let rows: Vec<AnyElement> = facts
                .into_iter()
                .map(|(label, value)| {
                    view()
                        .flex_row()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .when(form != Form::Terminal, |row| row.px(px(12.0)).py(px(3.0)))
                        .child(
                            words(form, label, 12.5, Token::Ink3)
                                .w(px(96.0))
                                .flex_shrink_0(),
                        )
                        .child(words(form, value, 12.5, Token::Ink).flex_1())
                        .into_element()
                })
                .collect();
            return panel(
                app,
                "panel-project",
                "Project".into(),
                None,
                Some(go(app, "Settings", Destination::Settings)),
                view().pb(px(6.0)).children(rows).into_element(),
            );
        }
        let rows: Vec<AnyElement> = if lines.is_empty() {
            vec![empty(app, "corrald lists no project.")]
        } else {
            lines
                .into_iter()
                .map(|project| {
                    let id = project.id.clone();
                    let count = |n: usize| {
                        if n == 0 {
                            "·".to_owned()
                        } else {
                            n.to_string()
                        }
                    };
                    line(
                        app,
                        format!("project-{}", project.id),
                        format!(
                            "{}: {} need you, {} working, {} open; scope every page to it",
                            project.id, project.you, project.working, project.open
                        ),
                        vec![
                            words(form, project.id.to_string(), 12.5, Token::Ink)
                                .flex_1()
                                .into_element(),
                            figure(
                                form,
                                count(project.you),
                                12.0,
                                if project.you > 0 {
                                    Token::You
                                } else {
                                    Token::Ink3
                                },
                            )
                            .into_element(),
                            figure(form, count(project.working), 12.0, Token::Ink2).into_element(),
                            figure(form, project.open.to_string(), 12.0, Token::Ink2)
                                .into_element(),
                        ],
                        move || app.set_scope(Scope::Project(id.clone())),
                    )
                })
                .collect()
        };
        panel(
            app,
            "panel-projects",
            "Projects".into(),
            Some("you · work · open".into()),
            None,
            view().children(rows).into_element(),
        )
    })
}

/// Today's cost by profile, as the agent hosts reported it.
pub(super) fn cost(app: AppState) -> AnyElement {
    let form = app.form;
    let request = computed(move || app.feed.with(home::cost_request));
    keep(app, request);
    let shown = computed(move || app.feed.with(home::cost));
    following(shown, move |cost| {
        let width = match form {
            Form::Terminal => term::cells(10.0),
            Form::Desktop | Form::Phone => px(80.0),
        };
        let body = match cost.empty {
            Some(said) if cost.rows.is_empty() => empty(app, said),
            _ => view()
                .children(
                    cost.rows
                        .into_iter()
                        .map(|row| {
                            line(
                                app,
                                format!("cost-{}", row.key),
                                format!("{} {}", row.key, row.cost),
                                vec![
                                    words(form, row.key, 12.5, Token::Ink2)
                                        .flex_1()
                                        .into_element(),
                                    bar(form, row.fraction, Hue::Neutral, width),
                                    figure(form, row.cost, 12.0, Token::Ink).into_element(),
                                ],
                                move || app.go(Destination::Usage),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
                .into_element(),
        };
        panel(
            app,
            "panel-cost",
            format!("Cost today {}", cost.today),
            Some(cost.note),
            Some(go(app, "Usage", Destination::Usage)),
            body,
        )
    })
}

/// The newest events in scope, each opening its task.
pub(super) fn events(app: AppState, scope: Memo<Scope>) -> AnyElement {
    let form = app.form;
    let shown = computed(move || {
        let scope = scope.get();
        app.feed.with(|feed| home::latest(feed, &scope, LATEST))
    });
    following(shown, move |events| {
        let body = if events.is_empty() {
            empty(app, "No events loaded.")
        } else {
            view()
                .children(
                    events
                        .into_iter()
                        .enumerate()
                        .map(|(at, event)| {
                            let live = event.live.clone();
                            line(
                                app,
                                format!("event-{at}"),
                                format!("{} {} {}", event.at, event.id, event.text),
                                vec![
                                    figure(form, event.at, 11.5, Token::Ink3).into_element(),
                                    figure(form, event.id, 12.0, Token::Ink2).into_element(),
                                    words(form, event.text, 12.5, Token::Ink2)
                                        .flex_1()
                                        .into_element(),
                                ],
                                move || match &live {
                                    Some(live) => app.open_live(live.clone()),
                                    None => app.go(Destination::Feed),
                                },
                            )
                        })
                        .collect::<Vec<_>>(),
                )
                .into_element()
        };
        panel(
            app,
            "panel-events",
            "Latest events".into(),
            None,
            Some(go(app, "Feed", Destination::Feed)),
            body,
        )
    })
}

/// What landed or was dropped since the last visit.
pub(super) fn finished(app: AppState, scope: Memo<Scope>) -> AnyElement {
    let form = app.form;
    let shown = computed(move || {
        let scope = scope.get();
        app.feed.with(|feed| {
            let since = home::since(feed, &scope);
            let rows: Vec<_> = since
                .finished
                .iter()
                .filter_map(|id| home::row(feed, id))
                .collect();
            (since.at, rows)
        })
    });
    following(shown, move |(at, rows)| {
        let count = rows.len();
        let body = if rows.is_empty() {
            empty(app, "Nothing finished.")
        } else {
            view()
                .children(
                    rows.into_iter()
                        .map(|row| {
                            let live = row.live.clone();
                            let said = if row.title.is_empty() {
                                row.now.clone()
                            } else {
                                format!("{} · {}", row.title, row.now)
                            };
                            line(
                                app,
                                crate::model::list::row_id(&row.live),
                                row.spoken(),
                                vec![
                                    look_mark(app, row.look, row.word),
                                    figure(form, row.id.to_string(), 12.0, Token::Ink2)
                                        .into_element(),
                                    words(form, said, 12.5, Token::Ink2).flex_1().into_element(),
                                ],
                                move || app.open_live(live.clone()),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
                .into_element()
        };
        panel(
            app,
            "panel-finished",
            format!("{} {count}", home::FINISHED),
            Some(at.map_or_else(
                || "since your last visit".to_owned(),
                |at| format!("since {at}"),
            )),
            None,
            body,
        )
    })
}

/// The burn-up of the scope: created against landed over the last days, as Activity ›
/// Timeline draws it.
pub(super) fn burnup(app: AppState, scope: Memo<Scope>) -> AnyElement {
    let request = computed(move || {
        let scope = match scope.get() {
            Scope::Project(id) => BurnupScope::Project(id.to_string()),
            Scope::All => BurnupScope::Workspace,
        };
        DetailRef::Burnup { scope: scope.key() }
    });
    following(request, move |request| {
        panel(
            app,
            "panel-burnup",
            "Burn-up".into(),
            None,
            Some(go(app, "Timeline", Destination::Timeline)),
            view()
                .when(app.form != Form::Terminal, |chart| {
                    chart.px(px(12.0)).pb(px(10.0))
                })
                .child(crate::screens::timeline::scoped_burnup(app, request))
                .into_element(),
        )
    })
}
