//! Facts read from corrald's live runs (`AgentRow { run, status }`) for the Sessions list and
//! the session page: what a blocked screen shows, where a session runs, and times. Every fact
//! comes from the row; what the daemon does not report is said to be unknown, never filled in.

use corral_protocol::rows::AgentRow;
use corral_types::{SessionRef, SessionStatus};

use crate::model::daemon;

/// What a blocked session's screen shows it waiting on, when the runner captured it.
pub(super) fn excerpt(row: &AgentRow) -> Option<&str> {
    match &row.status {
        SessionStatus::Blocked { excerpt } if !excerpt.trim().is_empty() => Some(excerpt),
        _ => None,
    }
}

/// The oldest owner question the host's state briefs for session `session` (the card's id):
/// `None` while no state is here (the session is not watched, or its state has not come),
/// `Some(None)` when the state briefs none.
pub(crate) fn briefed_question<'f>(
    feed: &'f daemon::Feed,
    session: &str,
) -> Option<Option<&'f str>> {
    let state = feed.live.get(session)?.state.as_ref()?;
    Some(
        state
            .cards
            .iter()
            .find(|brief| {
                matches!(
                    brief.kind,
                    corral_protocol::detail::CardKind::Question
                        | corral_protocol::detail::CardKind::Permission
                )
            })
            .map(|brief| brief.id.as_str()),
    )
}

/// Where a session runs: hosted sessions inherit their host's pane or process.
pub(crate) fn placement(session: &SessionRef) -> &SessionRef {
    match session {
        SessionRef::Pi { inner, .. } | SessionRef::Acp { inner, .. } => placement(inner),
        other => other,
    }
}

/// Unix seconds of an RFC 3339 time.
pub(crate) fn unix(at: &str) -> Option<u64> {
    let stamp: jiff::Timestamp = at.parse().ok()?;
    u64::try_from(stamp.as_second()).ok()
}

/// A daemon time as the design writes it: the local clock (`21:40`) today, with its date
/// (`Nov 14 20:53`) when it fell on an earlier day, its age (`3d ago`) when older than 20 hours;
/// absent before the first clock tick or when the daemon sent none this build can read.
pub(crate) fn clock(at: Option<&str>, feed: &daemon::Feed) -> Option<String> {
    let at = at?;
    let when = unix(at)?;
    if feed.now == 0 {
        crate::model::horizon::note(1);
        return None;
    }
    if feed.now >= when + 20 * 3600 {
        crate::model::horizon::age(when, feed.now);
        return Some(format!("{} ago", daemon::age(Some(when), feed.now)));
    }
    // The day (`today` or a date) turns on a local midnight, which is on a minute.
    crate::model::horizon::note((when + 20 * 3600).min((feed.now / 60 + 1) * 60));
    Some(crate::model::work::when(at, feed)).filter(|shown| !shown.is_empty())
}

#[cfg(test)]
mod tests {
    use super::clock;
    use crate::model::daemon::Feed;

    #[test]
    fn daemon_times_show_on_the_device_clock_not_utc() {
        // 2023-11-14T22:13:20Z on a device one hour east of UTC.
        let feed = Feed {
            now: 1_700_000_000,
            date: "2023-11-14".into(),
            clock: "23:13".into(),
            ..Feed::default()
        };
        assert_eq!(
            clock(Some("2023-11-14T22:00:00Z"), &feed).as_deref(),
            Some("23:00")
        );
    }

    #[test]
    fn a_time_from_an_earlier_day_carries_its_date() {
        // 05:00 UTC on Nov 14; the transcript line is from 20:53 the evening before.
        let feed = Feed {
            now: 1_699_938_000,
            date: "2023-11-14".into(),
            clock: "05:00".into(),
            ..Feed::default()
        };
        assert_eq!(
            clock(Some("2023-11-13T20:53:00Z"), &feed).as_deref(),
            Some("Nov 13 20:53")
        );
    }
}
