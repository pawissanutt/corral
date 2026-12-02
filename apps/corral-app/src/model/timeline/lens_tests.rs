use jiff::tz::TimeZone;

use super::*;
use crate::model::timeline::{Marker, Opens, live_plot};
use crate::model::{Id, Live};

/// 05:00 UTC: the plot runs from midnight, minute 0, to now, minute 300.
const NOW: u64 = 1_763_182_800;

fn setting() -> (Window, Feed) {
    let feed = Feed {
        now: NOW,
        time_zone: Some(TimeZone::UTC),
        ..Feed::default()
    };
    let window = super::super::window(Range::Today, NOW, &TimeZone::UTC).unwrap();
    (window, feed)
}

fn span(kind: Kind, start: i64, end: i64, what: &str) -> PlotSegment {
    PlotSegment {
        kind,
        start,
        end,
        label: String::new(),
        what: what.into(),
        open: false,
        began: start,
        seconds: (start * 60, end * 60),
    }
}

fn lane(id: &str, title: &str, segments: Vec<PlotSegment>) -> PlotLane {
    PlotLane {
        id: id.into(),
        title: title.into(),
        about: String::new(),
        segments,
        wait: None,
        warning: None,
        opens: Opens {
            live: Live::Task(Id::new(id)),
            label: String::new(),
        },
    }
}

/// T-1 runs 01:00–03:00 with a gate at 02:00; T-2 overlaps it 01:40–02:30, then waits on
/// nothing until its review 03:20–04:00 (the gap); T-3's run is still open from 03:50.
fn fixture() -> Plot {
    let mut open = span(Kind::Run, 230, 300, "R1 worker · pi");
    open.open = true;
    Plot {
        start: 0,
        end: 300,
        ticks: Vec::new(),
        owner: Vec::new(),
        auto: Vec::new(),
        lanes: vec![
            lane(
                "T-1",
                "Timeline zoom",
                vec![
                    span(Kind::Run, 60, 180, "R1 worker · pi · done"),
                    span(Kind::Gate, 120, 120, "gate"),
                ],
            ),
            lane(
                "T-2",
                "Lane filters",
                vec![
                    span(Kind::Run, 100, 150, "R1 worker · pi · done"),
                    span(Kind::Review, 200, 240, "R2 reviewer · pi · done"),
                ],
            ),
            lane("T-3", "Hover guide", vec![open]),
        ],
        groups: Vec::new(),
        edges: Vec::new(),
        now: Marker {
            at: 300,
            label: "now".into(),
        },
        accessible_label: String::new(),
    }
}

#[test]
fn filters_combine_words_and_phases_and_clear_together() {
    let plot = fixture();
    let mut state = State::default();
    state.set_search("t-2");
    state.toggle_phase(Kind::Review);
    let kept = filter(&plot, &state);
    assert_eq!(kept.lanes.len(), 1);
    assert_eq!(
        kept.lanes[0].segments,
        vec![plot.lanes[1].segments[1].clone()]
    );
    // A run's id finds the task lane that recorded it.
    let mut by_run = State::default();
    by_run.set_search("r2 reviewer");
    let found: Vec<String> = filter(&plot, &by_run)
        .lanes
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(found, ["T-2"]);
    // Words that match no lane leave none, which the lens tells from a reply with none.
    state.set_search("nothing here");
    let none = filter(&plot, &state);
    let (window, feed) = setting();
    let facts = lens(&state, (&plot, &none, &none), &window, &feed);
    assert_eq!((facts.matched, facts.total), (0, 3));
    assert!(facts.summary.unwrap().contains("0 of 3 lanes"));
    state.clear_filters();
    assert_eq!(filter(&plot, &state), plot);
}

#[test]
fn reading_names_the_spans_at_an_instant_and_never_one_beside_a_gap() {
    let plot = fixture();
    let (window, feed) = setting();
    // 02:00 on T-1: its run and its gate, the instant first.
    let at = read(&plot, (120, Some("T-1")), &window, &feed);
    assert_eq!(at.time, "02:00 UTC");
    assert_eq!(at.lines[0], "T-1 · Timeline zoom");
    assert_eq!(at.lines[1], "gate at 02:00");
    assert_eq!(
        at.lines[2],
        "run · R1 worker · pi · done · 01:00–03:00 · 2h00m"
    );
    // A minute beside the gate is not the gate's.
    let beside = read(&plot, (121, Some("T-1")), &window, &feed);
    assert_eq!(beside.lines.len(), 2, "{beside:?}");
    // 03:00 on T-2 falls between its run and its review.
    let gap = read(&plot, (180, Some("T-2")), &window, &feed);
    assert_eq!(gap.lines[1..], ["nothing recorded at this instant"]);
    // An open run says so.
    let open = read(&plot, (260, Some("T-3")), &window, &feed);
    assert!(
        open.lines[1].contains("03:50–now, ongoing · 1h10m so far"),
        "{open:?}"
    );
    // Off every lane: which lanes overlap there.
    let across = read(&plot, (130, None), &window, &feed);
    assert_eq!(across.lines, ["2 lanes active: T-1, T-2"]);
}

#[test]
fn zooming_keeps_the_pinned_instant_in_view_inside_the_range_and_fit_resets() {
    let plot = fixture();
    let (window, feed) = setting();
    let bounds = (plot.start, plot.end);
    let mut state = State::default();
    state.pin(bounds, Some(280));
    state.zoom_in(bounds);
    state.zoom_in(bounds);
    let shown = state.visible(bounds);
    assert_eq!(shown.1 - shown.0, 75);
    assert!(
        (shown.0..=shown.1).contains(&280) && shown.1 <= 300,
        "{shown:?}"
    );
    // Earlier stops at the range's start.
    for _ in 0..10 {
        state.pan(bounds, false);
    }
    assert_eq!(state.visible(bounds), (0, 75));
    let drawn = zoom(&plot, state.visible(bounds), &window, &feed);
    assert_eq!(drawn.lanes.len(), 1, "T-2 and T-3 start after the interval");
    assert_eq!(drawn.lanes[0].segments[0].start, 60);
    assert_eq!(drawn.lanes[0].segments[0].end, 75);
    assert!(drawn.ticks.iter().all(|tick| (0..=75).contains(&tick.at)));
    // The cut span still reads with its own recorded ends.
    let at = read(&plot, (70, Some("T-1")), &window, &feed);
    assert!(at.lines[1].ends_with("01:00–03:00 · 2h00m"));
    // Zooming changes neither the grouping nor the filters.
    state.set_search("T-1");
    let before = (state.grouping, state.search.clone(), state.phases.clone());
    state.zoom_out(bounds);
    assert_eq!(
        before,
        (state.grouping, state.search.clone(), state.phases.clone())
    );
    state.fit();
    assert_eq!(state.visible(bounds), bounds);
}

#[test]
fn a_recorded_page_marks_open_spans_and_spans_begun_before_the_window() {
    let (window, feed) = setting();
    let page = corral_protocol::detail::TimelinePage {
        runs: Vec::new(),
        events: vec![corral_types::Event {
            seq: 1,
            ts: "2025-11-14T23:00:00Z".parse().unwrap(),
            task: Some("T-9".into()),
            run: None,
            project: None,
            kind: corral_types::EventKind::Blocked,
            actor: corral_types::Actor::Auto,
            detail: serde_json::Value::Null,
        }],
        tasks: Vec::new(),
    };
    let plot = live_plot(&page, &window, super::super::Grouping::ByTask, &feed);
    let blocked = &plot.lanes[0].segments[0];
    assert!(blocked.open && blocked.began < blocked.start);
    let at = read(&plot, (10, Some("T-9")), &window, &feed);
    assert!(
        at.lines[1].contains("Nov 14 23:00–now, ongoing · 6h00m so far"),
        "{at:?}"
    );
}

#[test]
fn pointer_zoom_keeps_anchor_in_place_and_continuous_pan_clamps_to_bounds() {
    let bounds = (0, 300);
    let mut state = State::default();

    // Zoom in around minute 240 (at 80% of [0, 300]): span halves to 150 and 240 stays at 80%.
    state.zoom_around(bounds, 240, 0.5);
    assert_eq!(state.visible(bounds), (120, 270));

    // Repeated gentle zoom-in converges cleanly down to MIN_SPAN without stalling or panicking.
    for _ in 0..40 {
        state.zoom_around(bounds, 240, 0.8);
    }
    let min_view = state.visible(bounds);
    assert_eq!(min_view.1 - min_view.0, MIN_SPAN);

    // Small zoom-out factor still expands by at least 1 minute from MIN_SPAN.
    state.zoom_around(bounds, 240, 1.05);
    let widened = state.visible(bounds);
    assert!(widened.1 - widened.0 > MIN_SPAN);

    // Continuous pan_by and origin-based pan_from clamp cleanly inside bounds.
    state.zoom = Some((120, 270));
    state.pan_by(bounds, 20);
    assert_eq!(state.visible(bounds), (140, 290));
    state.pan_from(bounds, (120, 270), -500);
    assert_eq!(state.visible(bounds), (0, 150));
    state.pan_from(bounds, (120, 270), 500);
    assert_eq!(state.visible(bounds), (150, 300));

    // Large zoom-out clears zoom back to full range.
    state.zoom_around(bounds, 200, 3.0);
    assert_eq!(state.zoom, None);
    assert_eq!(state.visible(bounds), bounds);
}
