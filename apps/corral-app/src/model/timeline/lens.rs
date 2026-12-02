//! The owner's lens on one Timeline reply: words and recorded phases that narrow the lanes, the
//! zoomed interval of the range, and the instant a hover, the keyboard or a touch reads. None
//! of it changes the request, the range, the grouping or the burn-up, and the You and Auto rows
//! keep every recorded move. Times stay the plot's whole minutes: reading an instant names only
//! the spans that cover it, never one nearby, and invents nothing between records.

use std::collections::BTreeSet;

use jiff::{Timestamp, ToSpan};

use super::live::{duration, weekday};
use super::{Kind, PlanGroup, Plot, PlotLane, PlotSegment, PlotTick, Range, State, Window};
use crate::model::daemon::Feed;
use crate::model::effect::Effect;

/// The least zoomed interval, in minutes.
pub const MIN_SPAN: i64 = 10;
/// Ticks a zoomed axis has at most.
const TICKS: i64 = 12;
/// The steps a zoomed axis picks its ticks from, in minutes.
const STEPS: [i64; 9] = [5, 10, 15, 30, 60, 120, 180, 360, 720];
/// The keyboard's ← → cross the zoomed interval in this many steps.
const KEY_STEPS: i64 = 48;
/// Spans one reading names, at most; lanes it lists when no lane is read.
const READ_MOST: usize = 3;
const LIST_MOST: usize = 4;

/// What the gaps section says when the filters leave no gap worth a look.
pub const FILTERED_GAPS_NONE: &str =
    "No block, acceptance hold or idle run of an hour or more on the lanes the filters keep.";
/// The filter field's label and placeholder.
pub const FILTER_LABEL: &str = "Filter lanes by task, run or title";
/// Which parts of the page the filters narrow, said beside them.
pub const FILTER_SCOPE: &str = "Filters narrow the lanes and the gaps worth a look. The You and \
                                Auto rows keep every move; the goal burn-up keeps its own scope.";
/// The phase options, in the legend's order.
pub const PHASES: [Kind; 9] = [
    Kind::Run,
    Kind::Gate,
    Kind::Review,
    Kind::Land,
    Kind::Drop,
    Kind::Reopen,
    Kind::Ask,
    Kind::Held,
    Kind::Idle,
];

/// `from` for `span` minutes, moved inside `bounds`.
fn fit_inside(from: i64, span: i64, (lo, hi): (i64, i64)) -> (i64, i64) {
    let span = span.min(hi - lo);
    let from = from.clamp(lo, hi - span);
    (from, from + span)
}

impl State {
    pub fn set_search(&mut self, words: &str) -> Vec<Effect> {
        words.clone_into(&mut self.search);
        Vec::new()
    }
    /// Show or stop showing one recorded phase; with none chosen every phase shows.
    pub fn toggle_phase(&mut self, kind: Kind) -> Vec<Effect> {
        if !self.phases.remove(&kind) {
            self.phases.insert(kind);
        }
        Vec::new()
    }
    pub fn clear_filters(&mut self) -> Vec<Effect> {
        self.search.clear();
        self.phases.clear();
        Vec::new()
    }
    /// Whether any filter narrows the lanes.
    pub fn filtering(&self) -> bool {
        !self.search.trim().is_empty() || !self.phases.is_empty()
    }
    /// The interval shown of the plot's `bounds`: the zoom kept inside them, all of them when
    /// not zoomed or when the zoom has grown past them.
    pub fn visible(&self, bounds: (i64, i64)) -> (i64, i64) {
        match self.zoom {
            Some((from, to)) if to - from < bounds.1 - bounds.0 => {
                fit_inside(from, (to - from).max(MIN_SPAN), bounds)
            }
            _ => bounds,
        }
    }
    /// What zooming keeps in place: the pinned instant while it shows, else the middle.
    fn anchor(&self, (from, to): (i64, i64)) -> i64 {
        self.cursor
            .filter(|at| (from..=to).contains(at))
            .unwrap_or((from + to) / 2)
    }
    fn rescale(&mut self, bounds: (i64, i64), times: i64, parts: i64) -> Vec<Effect> {
        let (from, to) = self.visible(bounds);
        let span = (to - from).max(1);
        let wanted = (span * times / parts).max(MIN_SPAN);
        if wanted >= bounds.1 - bounds.0 {
            self.zoom = None;
            return Vec::new();
        }
        let anchor = self.anchor((from, to));
        // The anchor keeps its place across the plot.
        let start = anchor - (anchor - from) * wanted / span;
        self.zoom = Some(fit_inside(start, wanted, bounds));
        Vec::new()
    }
    /// Half the interval, around the pinned instant or the middle.
    pub fn zoom_in(&mut self, bounds: (i64, i64)) -> Vec<Effect> {
        self.rescale(bounds, 1, 2)
    }
    /// Twice the interval, up to the whole range.
    pub fn zoom_out(&mut self, bounds: (i64, i64)) -> Vec<Effect> {
        self.rescale(bounds, 2, 1)
    }
    /// The whole range again.
    pub fn fit(&mut self) -> Vec<Effect> {
        self.zoom = None;
        Vec::new()
    }
    /// Half an interval earlier or later, never past the range.
    pub fn pan(&mut self, bounds: (i64, i64), later: bool) -> Vec<Effect> {
        let (from, to) = self.visible(bounds);
        if (from, to) != bounds {
            let by = ((to - from) / 2).max(1);
            let start = if later { from + by } else { from - by };
            self.zoom = Some(fit_inside(start, to - from, bounds));
        }
        Vec::new()
    }
    /// Rescales the visible interval by `factor` around `anchor` (`factor < 1.0` zooms in,
    /// `factor > 1.0` zooms out), preserving the anchor's relative screen position inside `bounds`.
    pub fn zoom_around(&mut self, bounds: (i64, i64), anchor: i64, factor: f64) -> Vec<Effect> {
        if !factor.is_finite() || factor <= 0.0 || (factor - 1.0).abs() < 1e-6 {
            return Vec::new();
        }
        let (from, to) = self.visible(bounds);
        let full = (bounds.1 - bounds.0).max(1);
        let span = (to - from).max(1);
        let raw = ((span as f64) * factor).round() as i64;
        let wanted = if factor < 1.0 {
            raw.min(span - 1).max(MIN_SPAN)
        } else {
            raw.max(span + 1)
        };
        if wanted >= full {
            self.zoom = None;
            return Vec::new();
        }
        let anchor = anchor.clamp(from, to);
        let ratio = (anchor - from) as f64 / span as f64;
        let start = anchor - (ratio * wanted as f64).round() as i64;
        self.zoom = Some(fit_inside(start, wanted, bounds));
        Vec::new()
    }
    /// Shifts the zoomed interval by `delta_minutes`, clamped inside `bounds`.
    pub fn pan_by(&mut self, bounds: (i64, i64), delta_minutes: i64) -> Vec<Effect> {
        let (from, to) = self.visible(bounds);
        if (from, to) != bounds && delta_minutes != 0 {
            self.zoom = Some(fit_inside(from + delta_minutes, to - from, bounds));
        }
        Vec::new()
    }
    /// Shifts an interactive drag from its starting interval `origin` by `delta_minutes`, avoiding
    /// cumulative rounding drift across frames.
    pub fn pan_from(
        &mut self,
        bounds: (i64, i64),
        origin: (i64, i64),
        delta_minutes: i64,
    ) -> Vec<Effect> {
        let span = (origin.1 - origin.0).max(MIN_SPAN);
        if span < bounds.1 - bounds.0 {
            self.zoom = Some(fit_inside(origin.0 + delta_minutes, span, bounds));
        }
        Vec::new()
    }
    /// Pin the instant the pointer reads at `at` on `lane`, so a key or a control that acts
    /// next acts there and the reading stays once the pointer goes.
    pub fn pin_on(&mut self, bounds: (i64, i64), at: i64, lane: Option<String>) -> Vec<Effect> {
        self.pin(bounds, Some(at));
        self.cursor_lane = lane;
        Vec::new()
    }
    /// Pin the instant read without a hover (none clears it); the zoomed interval moves to
    /// keep it in view.
    pub fn pin(&mut self, bounds: (i64, i64), at: Option<i64>) -> Vec<Effect> {
        let at = at.map(|at| at.clamp(bounds.0, bounds.1));
        if at.is_none() {
            self.cursor_lane = None;
        }
        self.cursor = at;
        let (from, to) = self.visible(bounds);
        if let Some(at) = at
            && !(from..=to).contains(&at)
            && (from, to) != bounds
        {
            self.zoom = Some(fit_inside(at - (to - from) / 2, to - from, bounds));
        }
        Vec::new()
    }
    /// The keyboard's ← →: `steps` small steps of the zoomed interval from the pinned instant,
    /// from the interval's middle when none is pinned.
    pub fn step(&mut self, bounds: (i64, i64), steps: i64) -> Vec<Effect> {
        let (from, to) = self.visible(bounds);
        let size = ((to - from) / KEY_STEPS).max(1);
        let at = match self.cursor.filter(|at| (from..=to).contains(at)) {
            Some(at) => at + steps * size,
            None => (from + to) / 2,
        };
        self.pin(bounds, Some(at))
    }
    /// Home and End: the interval's first or last minute.
    pub fn to_edge(&mut self, bounds: (i64, i64), end: bool) -> Vec<Effect> {
        let (from, to) = self.visible(bounds);
        self.pin(bounds, Some(if end { to } else { from }))
    }
    /// Page Up and Page Down: the previous or next recorded start or end on the selected lane,
    /// or on any lane `plot` shows when none is selected.
    pub fn jump(&mut self, plot: &Plot, bounds: (i64, i64), later: bool) -> Vec<Effect> {
        let at = self.cursor.unwrap_or(self.anchor(self.visible(bounds)));
        let selected = self.selected.as_deref();
        let only = selected.filter(|id| plot.lanes.iter().any(|lane| lane.id == *id));
        let edges = plot
            .lanes
            .iter()
            .filter(|lane| only.is_none_or(|id| lane.id == id))
            .flat_map(|lane| &lane.segments)
            .flat_map(|s| [s.start, s.end]);
        let next = if later {
            edges.filter(|edge| *edge > at).min()
        } else {
            edges.filter(|edge| *edge < at).max()
        };
        match next {
            Some(next) => self.pin(bounds, Some(next)),
            None => Vec::new(),
        }
    }
    /// A press on a lane at plot minute `at`. On the phone a tap reads the instant and selects
    /// the lane without opening it, so tapping again reads another instant; elsewhere the
    /// press is the lane's own, and pins the instant when it has one.
    pub fn press_at(
        &mut self,
        lane: &str,
        opens: crate::model::Live,
        at: Option<i64>,
        phone: bool,
    ) -> Vec<Effect> {
        if at.is_some() {
            self.cursor = at;
            self.cursor_lane = Some(lane.to_owned());
        }
        if phone && at.is_some() {
            self.selected = Some(lane.to_owned());
            return Vec::new();
        }
        self.press(lane, opens)
    }
}

/// Whether every word is in the lane's id, title, task title or a run it recorded (`R2`),
/// ignoring case, whichever the grouping.
fn matches(lane: &PlotLane, words: &[String]) -> bool {
    let runs = lane.segments.iter().map(|s| s.what.as_str());
    let said = [lane.id.as_str(), &lane.title, &lane.about]
        .into_iter()
        .chain(runs)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    words.iter().all(|word| said.contains(word.as_str()))
}

/// `plot` with only `lanes`: plans keep the lanes left (a plan left none goes), their bars
/// spanning those lanes; an edge stays while its dependent's lane does.
fn regroup(plot: &Plot, lanes: Vec<PlotLane>) -> Plot {
    let kept: BTreeSet<String> = lanes.iter().map(|lane| lane.id.clone()).collect();
    let groups = plot
        .groups
        .iter()
        .filter_map(|group| {
            let ids: Vec<String> = group
                .lanes
                .iter()
                .filter(|id| kept.contains(id.as_str()))
                .cloned()
                .collect();
            let span = lanes
                .iter()
                .filter(|lane| ids.contains(&lane.id))
                .flat_map(|lane| &lane.segments)
                .map(|s| (s.start, s.end))
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            (!ids.is_empty()).then(|| PlanGroup {
                lanes: ids,
                span,
                ..group.clone()
            })
        })
        .collect();
    let edges = plot
        .edges
        .iter()
        .filter(|edge| kept.contains(edge.to.as_str()))
        .cloned()
        .collect();
    Plot {
        lanes,
        groups,
        edges,
        ..plot.clone()
    }
}

/// The lanes whose id or title holds every word of the search, each showing only the chosen
/// phases (a lane with none of them goes, and its wait words go unless a wait is chosen).
pub fn filter(plot: &Plot, state: &State) -> Plot {
    if !state.filtering() {
        return plot.clone();
    }
    let words: Vec<String> = state
        .search
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let phases = &state.phases;
    // A lane's wait words name blocks and acceptance holds together: kept only while both show.
    let waits = phases.is_empty() || phases.contains(&Kind::Ask) && phases.contains(&Kind::Held);
    let lanes = plot
        .lanes
        .iter()
        .filter(|lane| matches(lane, &words))
        .filter_map(|lane| {
            let segments: Vec<PlotSegment> = lane
                .segments
                .iter()
                .filter(|s| phases.is_empty() || phases.contains(&s.kind))
                .cloned()
                .collect();
            (!segments.is_empty()).then(|| PlotLane {
                segments,
                wait: lane.wait.clone().filter(|_| waits),
                ..lane.clone()
            })
        })
        .collect();
    regroup(plot, lanes)
}

/// `plot` drawn over `from..=to` only: spans cut to it, lanes and moves outside it left out,
/// ticks as fine as the interval wants.
pub fn zoom(plot: &Plot, (from, to): (i64, i64), window: &Window, feed: &Feed) -> Plot {
    if (from, to) == (plot.start, plot.end) {
        return plot.clone();
    }
    let lanes = plot
        .lanes
        .iter()
        .filter_map(|lane| {
            let segments: Vec<PlotSegment> = lane
                .segments
                .iter()
                .filter(|s| s.end >= from && s.start <= to)
                .map(|s| PlotSegment {
                    start: s.start.max(from),
                    end: s.end.min(to),
                    ..s.clone()
                })
                .collect();
            (!segments.is_empty()).then(|| PlotLane {
                segments,
                ..lane.clone()
            })
        })
        .collect();
    let within = |at: i64| (from..=to).contains(&at);
    let mut zoomed = regroup(plot, lanes);
    zoomed.owner.retain(|marker| within(marker.at));
    zoomed.auto.retain(|marker| within(marker.at));
    zoomed
        .edges
        .retain(|edge| within(edge.from_at) && within(edge.to_at));
    zoomed.ticks = ticks(window, from, to);
    zoomed.start = from;
    zoomed.end = to;
    zoomed.accessible_label = format!(
        "{}, zoomed to {}–{}",
        plot.accessible_label,
        window.clock(from, feed),
        window.clock(to, feed)
    );
    zoomed
}

fn local(window: &Window, at: i64) -> Option<jiff::Zoned> {
    let instant = Timestamp::from_second(window.from.as_second() + at * 60).ok()?;
    Some(instant.to_zoned(window.start.time_zone().clone()))
}

/// A zoomed axis's ticks: the local days across a long interval, else round local times at
/// a step that leaves at most [`TICKS`]; a seven-day range names each midnight's day.
fn ticks(window: &Window, from: i64, to: i64) -> Vec<PlotTick> {
    let span = (to - from).max(1);
    let Some(step) = STEPS.into_iter().find(|step| span / step <= TICKS) else {
        return (0..7)
            .filter_map(|day| {
                let local = window.start.checked_add(day.days()).ok()?;
                let at = (local.timestamp().as_second() - window.from.as_second()).div_euclid(60);
                Some(PlotTick {
                    at,
                    label: weekday(&local).to_owned(),
                    minor: day % 2 != 0,
                })
            })
            .filter(|tick| (from..=to).contains(&tick.at))
            .collect();
    };
    let first = from.div_euclid(step) * step + if from % step == 0 { 0 } else { step };
    (0..)
        .map(|i| first + i * step)
        .take_while(|at| *at <= to)
        .enumerate()
        .filter_map(|(i, at)| {
            let local = local(window, at)?;
            let midnight = local.hour() == 0 && local.minute() == 0;
            let label = if window.range == Range::SevenDays && midnight {
                weekday(&local).to_owned()
            } else {
                local.strftime("%H:%M").to_string()
            };
            Some(PlotTick {
                at,
                label,
                minor: i % 2 != 0,
            })
        })
        .collect()
}

/// Where the lens stands, in the words its controls say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lens {
    /// The range's first and last plot minute.
    pub bounds: (i64, i64),
    pub visible: (i64, i64),
    pub zoomed: bool,
    pub can_zoom_in: bool,
    /// Room to move the zoomed interval earlier or later.
    pub earlier: bool,
    pub later: bool,
    /// `09:00–11:00 (2h) of 07:00–15:24`, or the whole range's.
    pub interval: String,
    pub filtering: bool,
    /// Lanes the filters keep, of the reply's.
    pub matched: usize,
    pub total: usize,
    /// Kept lanes with something in the zoomed interval.
    pub in_view: usize,
    /// The active filters: `2 of 7 lanes · "zoom" · run, gate`.
    pub summary: Option<String>,
}

/// The lens over `raw`, filtered to `filtered` and drawn as `drawn`.
pub fn lens(
    state: &State,
    (raw, filtered, drawn): (&Plot, &Plot, &Plot),
    window: &Window,
    feed: &Feed,
) -> Lens {
    let bounds = (raw.start, raw.end);
    let visible = state.visible(bounds);
    let zoomed = visible != bounds;
    let clock = |at: i64| window.clock(at, feed);
    let span = duration(visible.1 - visible.0);
    let interval = if zoomed {
        format!(
            "{}–{} ({span}) of {}–{}",
            clock(visible.0),
            clock(visible.1),
            clock(bounds.0),
            clock(bounds.1)
        )
    } else {
        format!(
            "{}–{} ({span}), the whole range",
            clock(bounds.0),
            clock(bounds.1)
        )
    };
    let filtering = state.filtering();
    let summary = filtering.then(|| {
        let mut parts = vec![format!(
            "{} of {} lanes",
            filtered.lanes.len(),
            raw.lanes.len()
        )];
        let search = state.search.trim();
        if !search.is_empty() {
            parts.push(format!("“{search}”"));
        }
        if !state.phases.is_empty() {
            let names: Vec<&str> = state.phases.iter().map(|kind| kind.label()).collect();
            parts.push(names.join(", "));
        }
        parts.join(" · ")
    });
    Lens {
        bounds,
        visible,
        zoomed,
        can_zoom_in: visible.1 - visible.0 > MIN_SPAN,
        earlier: visible.0 > bounds.0,
        later: visible.1 < bounds.1,
        interval,
        filtering,
        matched: filtered.lanes.len(),
        total: raw.lanes.len(),
        in_view: drawn.lanes.len(),
        summary,
    }
}

/// What was happening at one instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub at: i64,
    /// The instant with its zone: `14:32 UTC`.
    pub time: String,
    /// The lane read, when the instant is read on one.
    pub lane: Option<String>,
    /// The facts, one a line.
    pub lines: Vec<String>,
    pub spoken: String,
}

/// Whether `s` covers minute `at`: a span from its start to its end, a recorded instant at its
/// own minute only (the guide snaps to an instant's mark when the pointer is on it).
fn covers(s: &PlotSegment, at: i64) -> bool {
    s.start <= at && at <= s.end
}

fn describe(s: &PlotSegment, window: &Window, feed: &Feed) -> String {
    let phase = s.kind.label();
    // The recorded start, though the drawing begins at the window's edge.
    let start = window.clock(s.began, feed);
    if s.start == s.end && !s.open {
        let what = if s.what.is_empty() { phase } else { &s.what };
        return format!("{what} at {start}");
    }
    let what = if s.what.is_empty() || s.what == phase {
        String::new()
    } else {
        format!(" · {}", s.what)
    };
    let length = duration(s.end - s.began);
    if s.open {
        format!("{phase}{what} · {start}–now, ongoing · {length} so far")
    } else {
        format!(
            "{phase}{what} · {start}–{} · {length}",
            window.clock(s.end, feed)
        )
    }
}

/// Read minute `at` of `plot` (filtered, not cut by the zoom, so spans keep their own ends):
/// on lane `lane` the spans covering it, or that nothing recorded there does; with no lane,
/// which lanes have a span at it.
pub fn read(plot: &Plot, (at, lane): (i64, Option<&str>), window: &Window, feed: &Feed) -> Reading {
    let zone = local(window, at).map(|local| local.strftime("%Z").to_string());
    let time = match zone {
        Some(zone) => format!("{} {zone}", window.clock(at, feed)),
        None => window.clock(at, feed),
    };
    let on = lane.and_then(|id| plot.lanes.iter().find(|lane| lane.id == id));
    let mut lines = Vec::new();
    match on {
        Some(lane) => {
            lines.push(if lane.title.is_empty() {
                lane.id.clone()
            } else {
                format!("{} · {}", lane.id, lane.title)
            });
            let mut hits: Vec<&PlotSegment> =
                lane.segments.iter().filter(|s| covers(s, at)).collect();
            hits.sort_by_key(|s| (s.end - s.start, s.start));
            if hits.is_empty() {
                lines.push("nothing recorded at this instant".to_owned());
            }
            lines.extend(
                hits.iter()
                    .take(READ_MOST)
                    .map(|s| describe(s, window, feed)),
            );
            if hits.len() > READ_MOST {
                lines.push(format!("+{} more", hits.len() - READ_MOST));
            }
        }
        None => {
            let active: Vec<&str> = plot
                .lanes
                .iter()
                .filter(|lane| {
                    lane.segments
                        .iter()
                        .any(|s| s.start != s.end && covers(s, at))
                })
                .map(|lane| lane.id.as_str())
                .collect();
            lines.push(match active.len() {
                0 => "no lane shown has a span at this instant".to_owned(),
                n => {
                    let mut names = active[..n.min(LIST_MOST)].join(", ");
                    if n > LIST_MOST {
                        names.push_str(&format!(" +{}", n - LIST_MOST));
                    }
                    let lanes = if n == 1 { "lane" } else { "lanes" };
                    format!("{n} {lanes} active: {names}")
                }
            });
        }
    }
    let spoken = format!("{time}. {}", lines.join(". "));
    Reading {
        at,
        time,
        lane: on.map(|lane| lane.id.clone()),
        lines,
        spoken,
    }
}

#[cfg(test)]
#[path = "lens_tests.rs"]
mod tests;
