//! Working as lanes over today: each working task's runs, checks and waits drawn from the
//! Timeline detail corrald records (the request Activity › Timeline makes for Today by task, so
//! both share one read). corrald records no spans for a chat or a build, so its lane says so
//! instead of drawing an empty track that would read as a quiet day.

use corral_protocol::detail::{DetailBody, DetailRef};

use super::working;
use crate::model::daemon::Feed;
use crate::model::hue::Hue;
use crate::model::projects::Scope;
use crate::model::status::{Look, session_look, status_look, status_word};
use crate::model::timeline::{self, Grouping, Kind, Range};
use crate::model::work::age;
use crate::model::{Id, Live, agents::session_line, pipeline::phrase};

/// A span narrower than this share of the track is drawn as a mark at its start rather than as a
/// bar: a bar stretched to stay visible would claim a longer time than was recorded.
pub const BRIEF: f32 = 0.02;

/// One span of a lane's track, as fractions of the plotted part of today.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub from: f32,
    pub to: f32,
    pub kind: Kind,
    /// `T-4 R1 worker 09:12–09:40`: the span's words for a screen reader and the hint.
    pub label: String,
}

impl Segment {
    pub fn hue(&self) -> Hue {
        self.kind.hue()
    }

    /// A lasting span too short to show its length, drawn as a mark in its phase's height.
    pub fn brief(&self) -> bool {
        !self.instant() && self.to - self.from < BRIEF
    }

    /// A check, landing, drop or reopening: drawn as a mark taller than the track.
    pub fn instant(&self) -> bool {
        matches!(
            self.kind,
            Kind::Gate | Kind::Land | Kind::Drop | Kind::Reopen
        )
    }
}

/// What a lane's track holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Track {
    /// Today's record has not arrived.
    Loading,
    /// Today's record could not be read, or what is held is no longer current: what it lacks
    /// is not known to be absent.
    Unavailable,
    /// corrald keeps no timeline for this session (a chat or a build).
    Untracked,
    /// The spans corrald recorded in the plotted range; none is a recorded empty day.
    Recorded(Vec<Segment>),
}

impl Track {
    /// The few words drawn where a track has no span to draw.
    pub fn note(&self) -> Option<&'static str> {
        match self {
            Self::Loading => Some("loading…"),
            Self::Unavailable => Some("not available"),
            Self::Untracked => Some("no timeline"),
            Self::Recorded(segments) if segments.is_empty() => Some("nothing recorded"),
            Self::Recorded(_) => None,
        }
    }

    /// The track in words, for a screen reader and the hint: every span, or why there is none.
    pub fn words(&self) -> String {
        match self {
            Self::Loading => "Today's timeline is loading.".to_owned(),
            Self::Unavailable => "Today's timeline is not available now.".to_owned(),
            Self::Untracked => "corrald keeps no timeline for chats and builds.".to_owned(),
            Self::Recorded(segments) if segments.is_empty() => {
                "No span recorded in the plotted range.".to_owned()
            }
            Self::Recorded(segments) => segments
                .iter()
                .map(|segment| segment.label.clone())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }

    pub fn segments(&self) -> &[Segment] {
        match self {
            Self::Recorded(segments) => segments,
            Self::Loading | Self::Unavailable | Self::Untracked => &[],
        }
    }
}

/// One working thing as a lane.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    pub id: Id,
    pub live: Live,
    pub look: Look,
    pub word: &'static str,
    pub title: String,
    /// The pipeline's phrase, or what the session is doing.
    pub now: String,
    pub track: Track,
    /// How long it has been in its state: `2h05m`.
    pub age: String,
}

/// The phases the lanes draw, in the Timeline's legend order, and whether any lasting span is
/// too short to scale: what Working's key names.
pub fn legend(lanes: &[Lane]) -> (Vec<Kind>, bool) {
    let segments = lanes.iter().flat_map(|lane| lane.track.segments());
    let mut kinds: Vec<Kind> = segments.clone().map(|segment| segment.kind).collect();
    kinds.sort();
    kinds.dedup();
    (kinds, segments.clone().any(Segment::brief))
}

/// The Timeline detail the lanes read: today, by task; none before the clock is known.
pub fn lanes_request(feed: &Feed) -> Option<DetailRef> {
    let window = window(feed)?;
    Some(timeline::request(&timeline::State::default(), &window))
}

fn window(feed: &Feed) -> Option<timeline::Window> {
    let zone = feed.time_zone.clone().unwrap_or(jiff::tz::TimeZone::UTC);
    timeline::window(Range::Today, feed.now / 60 * 60, &zone)
}

/// The working things in scope as lanes, with the clock the tracks start at (`06:00`) once the
/// day's spans are loaded. A track ends at now, as its head says.
pub fn lanes(feed: &Feed, scope: &Scope) -> (Vec<Lane>, Option<String>) {
    let read = window(feed).and_then(|window| {
        let request = timeline::request(&timeline::State::default(), &window);
        feed.detail(&request).map(|cache| (cache, window))
    });
    // A read that failed, or one marked stale, keeps what it held; that still draws, but a lane
    // it lacks is not known to have nothing recorded.
    let current = read
        .as_ref()
        .is_some_and(|(cache, _)| !cache.stale && cache.error.is_none());
    let failed = read
        .as_ref()
        .is_some_and(|(cache, _)| cache.error.is_some());
    let plot = read.and_then(|(cache, window)| match cache.body()? {
        DetailBody::Timeline(page) => Some((
            timeline::live_plot(page, &window, Grouping::ByTask, feed),
            window,
        )),
        _ => None,
    });
    let from = plot.as_ref().map(|(plot, window)| {
        let at = window.from.as_second() + plot.start * 60;
        jiff::Timestamp::from_second(at)
            .map(|at| crate::model::work::stamp_at(at, feed))
            .unwrap_or_default()
    });
    let lanes = working(feed, scope)
        .into_iter()
        .filter_map(|id| {
            let Some((plot, _)) = plot.as_ref() else {
                let track = if failed {
                    Track::Unavailable
                } else {
                    Track::Loading
                };
                return lane(feed, id, track);
            };
            let Some(lane_plot) = plot.lanes.iter().find(|lane| lane.id == id.as_str()) else {
                // Only tasks have recorded spans; a session's lane never has one to find.
                let track = if feed.board.task(&id).is_none() {
                    Track::Untracked
                } else if current {
                    Track::Recorded(Vec::new())
                } else {
                    Track::Unavailable
                };
                return lane(feed, id, track);
            };
            // The plot keeps an hour's room after a start just past the hour; Home's track ends
            // at now, so it never draws time that has not happened.
            let span = (plot.now.at - plot.start).max(1) as f32;
            let at = |minute: i64| ((minute - plot.start) as f32 / span).clamp(0.0, 1.0);
            let segments = lane_plot
                .segments
                .iter()
                .map(|segment| Segment {
                    from: at(segment.start),
                    to: at(segment.end),
                    kind: segment.kind,
                    label: segment.label.clone(),
                })
                .collect();
            lane(feed, id, Track::Recorded(segments))
        })
        .collect();
    (lanes, from.filter(|from| !from.is_empty()))
}

fn lane(feed: &Feed, id: Id, track: Track) -> Option<Lane> {
    if let Some(task) = feed.board.task(&id) {
        return Some(Lane {
            live: Live::Task(id.clone()),
            look: status_look(task.status()),
            word: status_word(task.status()),
            title: task.title().to_owned(),
            now: phrase(task, feed),
            age: age(task.since(), feed.now),
            id,
            track,
        });
    }
    let session = session_line(feed, &id)?;
    Some(Lane {
        live: Live::Session(id.clone()),
        look: session_look(session.state),
        word: session.state.word(),
        title: if session.name.is_empty() {
            session.role.clone()
        } else {
            session.name.clone()
        },
        now: session.doing.unwrap_or_default(),
        age: String::new(),
        id,
        track,
    })
}

#[cfg(test)]
#[path = "lanes_tests.rs"]
mod tests;
