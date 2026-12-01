use corral_protocol::detail::{DetailBody, TimelinePage};
use corral_types::{Role, Run, Status, Task as TaskRecord};
use jiff::Timestamp;
use std::path::PathBuf;

use super::*;
use crate::model::daemon::{DetailCache, Task, bare_task, detail_key, task_row};

fn at(at: &str) -> Timestamp {
    at.parse().unwrap()
}

fn running(id: &str) -> Task {
    let task: TaskRecord = bare_task(id, id, Status::Running, at("2026-11-15T00:00:00Z"));
    Task::new(task_row(task))
}

fn run(task: &str, started: &str) -> Run {
    Run {
        id: "R1".into(),
        task: task.into(),
        role: Role::Worker,
        profile: "pi".into(),
        harness: "pi".into(),
        model: None,
        effort: None,
        worktree: PathBuf::new(),
        branch: String::new(),
        base: String::new(),
        base_sha: String::new(),
        session: None,
        started: at(started),
        ended: None,
        profile_snapshot: None,
        outcome: None,
        summary: None,
        head_sha: None,
        quiet_since: None,
    }
}

/// Just after midnight the plot keeps an hour's room, so a run open until now filled a third of
/// a track headed "00:00 to now"; and a task with nothing recorded looked like one still loading.
#[test]
fn a_track_ends_at_now_and_tells_an_empty_record_from_none_yet() {
    let mut feed = Feed {
        now: at("2026-11-15T00:20:00Z").as_second() as u64,
        time_zone: Some(jiff::tz::TimeZone::UTC),
        ..Feed::default()
    };
    feed.board
        .apply_batch(1, vec![running("T-1"), running("T-2")], &[]);
    let (lanes, _) = super::lanes(&feed, &Scope::All);
    assert!(lanes.iter().all(|lane| lane.track == Track::Loading));

    load(&mut feed, vec![run("T-1", "2026-11-15T00:05:00Z")]);
    let (lanes, from) = super::lanes(&feed, &Scope::All);
    assert_eq!(
        from.as_deref().map(|from| from.ends_with("00:00")),
        Some(true)
    );
    let run = lanes[0].track.segments()[0].clone();
    assert_eq!((run.kind, run.from, run.to), (Kind::Run, 0.25, 1.0));
    assert_eq!(lanes[1].track, Track::Recorded(Vec::new()));

    // A refetch under way marks the held read loading and stale: neither drawn nor a failure.
    for cache in feed.details.values_mut() {
        cache.loading = true;
        cache.stale = true;
    }
    let (lanes, from) = super::lanes(&feed, &Scope::All);
    assert_eq!(from, None);
    assert!(lanes.iter().all(|lane| lane.track == Track::Loading));

    // A stale read held T-1's run open; drawn, it ran on with the clock as if still observed.
    for cache in feed.details.values_mut() {
        cache.loading = false;
    }
    let (lanes, from) = super::lanes(&feed, &Scope::All);
    assert_eq!(from, None);
    assert!(lanes.iter().all(|lane| lane.track == Track::Unavailable));
}

/// The plot counts whole minutes, so at 00:01:01 a run open since 00:00:59 spanned minute 0 to
/// minute 1: the whole track, for two seconds of the sixty-one shown; and one stamped 00:01:20
/// (a clock ahead of this device's) shared now's minute and was pinned to the track's end.
#[test]
fn a_span_just_across_a_minute_keeps_its_seconds() {
    let mut feed = Feed {
        now: at("2026-11-15T00:01:01Z").as_second() as u64,
        time_zone: Some(jiff::tz::TimeZone::UTC),
        ..Feed::default()
    };
    feed.board
        .apply_batch(1, vec![running("T-1"), running("T-2")], &[]);
    load(
        &mut feed,
        vec![
            run("T-1", "2026-11-15T00:00:59Z"),
            run("T-2", "2026-11-15T00:01:20Z"),
        ],
    );
    let (lanes, _) = super::lanes(&feed, &Scope::All);
    let run = lanes[0].track.segments()[0].clone();
    assert_eq!((run.from, run.to), (59.0 / 61.0, 1.0));
    assert_eq!(lanes[1].track, Track::Recorded(Vec::new()));
}

fn load(feed: &mut Feed, runs: Vec<Run>) {
    let target = lanes_request(feed).unwrap();
    let page = TimelinePage {
        runs,
        events: Vec::new(),
        tasks: Vec::new(),
    };
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(DetailBody::Timeline(page)),
        },
    );
}
