//! The sample's Inbox, kept as corrald keeps it: a question per block (`blocked:<seq>`), opened
//! from the sample's Blocked events, a newer block superseding the older, and closed by what
//! the task's events say happened after the block; a handoff the owner acknowledges; and a
//! History with an acknowledged handoff and an answered question. `DetailRef::Inbox` is served
//! from these items, narrowed as corrald narrows it.

use corral_protocol::detail::{DetailBody, DetailRef, InboxPage};
use corral_protocol::rows::InboxCount;
use corral_types::inbox::{InboxItem, InboxKind, InboxOutcome, InboxResolution};
use corral_types::placement::{
    PlacementDestination, PlacementPage, PlacementResult, PlacementTarget,
};
use corral_types::{Actor, EventKind, Status};

use super::sample::{DAY, HOUR, MINUTE};
use super::{ago, put, record, records};
use crate::model::daemon::Feed;

/// Where the sample keeps every item: a detail no request names (no project is called this),
/// as the sample keeps its task records among the details.
fn store() -> DetailRef {
    DetailRef::Inbox {
        history: true,
        project: Some("\u{0}preview-inbox".into()),
        filter: None,
    }
}

pub(super) fn items(feed: &Feed) -> Vec<InboxItem> {
    match feed.detail(&store()).and_then(|cache| cache.body()) {
        Some(DetailBody::Inbox(page)) => page.rows.clone(),
        _ => Vec::new(),
    }
}

pub(super) fn keep(feed: &mut Feed, rows: Vec<InboxItem>) {
    put(feed, store(), DetailBody::Inbox(InboxPage { rows }));
}

fn next_id(items: &[InboxItem]) -> String {
    let n = items
        .iter()
        .filter_map(|item| item.id.strip_prefix("I-")?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("I-{}", n + 1)
}

/// `T-2:4`: the canonical reference of task `task`'s artifact titled `title`.
fn artifact(feed: &Feed, task: &str, title: &str) -> Option<String> {
    record(feed, task)?
        .artifacts
        .iter()
        .find(|artifact| artifact.title == title)
        .map(|artifact| format!("{task}:{}", artifact.id))
}

fn handoff(feed: &Feed, id: &str, task: &str, title: &str, summary: &str, at: u64) -> InboxItem {
    InboxItem {
        placement: None,
        id: id.into(),
        kind: InboxKind::Handoff,
        source: format!("handoff:{}-{id}", task.to_lowercase()),
        project: record(feed, task).and_then(|record| record.task.project),
        task: Some(task.into()),
        run: None,
        title: title.into(),
        summary: Some(summary.into()),
        artifacts: Vec::new(),
        from: Actor::Agent,
        attempt: None,
        created: ago(feed, at),
        read: None,
        card: None,
        outcome: None,
    }
}

/// The sample's items before the owner touches them; the questions follow the Blocked tasks.
pub(super) fn populate(feed: &mut Feed) {
    let mut done = handoff(
        feed,
        "I-1",
        "T-1",
        "Plan for the four places is written",
        "The plan names the pages under each place and what moved where.",
        2 * DAY,
    );
    done.artifacts.extend(artifact(feed, "T-1", "plan.md"));
    done.read = Some(ago(feed, 2 * DAY - HOUR));
    done.outcome = Some(InboxOutcome {
        placement: None,
        resolution: InboxResolution::Acknowledged,
        at: ago(feed, 2 * DAY - HOUR),
        by: Actor::Owner,
        seq: None,
        note: None,
    });
    let answered = answered_question(feed);
    let mut open = handoff(
        feed,
        "I-3",
        "T-2",
        "Actions menu report ready",
        "The report covers every operation in the menu and how the next step is chosen; the brief it follows is attached.",
        2 * HOUR,
    );
    open.artifacts
        .extend(artifact(feed, "T-2", "actions-menu-report.md"));
    open.artifacts
        .extend(artifact(feed, "T-2", "actions-menu-brief.md"));
    let rows = [Some(done), answered, Some(open)]
        .into_iter()
        .flatten()
        .chain(placements(feed))
        .collect();
    keep(feed, rows);
    settle(feed);
}

/// The sample's document placements in `T-2`'s project, proposed from its library as the
/// sample seeds it: a new document in a new folder under `F-1` (`I-4`); a revision of `D-1`
/// proposed when it was at revision 1, so accepting it is refused until it is redirected to
/// `D-1` as it is now (`I-5`); and an accepted one in History that went to `D-1` revision 2
/// (`I-6`).
fn placements(feed: &Feed) -> Vec<InboxItem> {
    let Some(project) = record(feed, "T-2").and_then(|record| record.task.project) else {
        return Vec::new();
    };
    let Some(library) = crate::model::documents::served_tree(feed, &project).cloned() else {
        return Vec::new();
    };
    let (Some(brief), Some(report)) = (
        artifact(feed, "T-2", "actions-menu-brief.md"),
        artifact(feed, "T-2", "actions-menu-report.md"),
    ) else {
        return Vec::new();
    };
    let Some(findings) = library.documents.iter().find(|held| held.id == "D-1") else {
        return Vec::new();
    };
    let routing: Vec<_> = library
        .folders
        .iter()
        .filter(|folder| folder.id == "F-1")
        .cloned()
        .collect();
    let proposal = |id: &str, title: &str, reason: &str, source: &str, at: u64| InboxItem {
        id: id.into(),
        kind: InboxKind::DocumentPlacement,
        source: format!("proposal:{}", id.to_lowercase()),
        project: Some(project.clone()),
        task: Some("T-2".into()),
        run: None,
        title: title.into(),
        summary: Some(reason.into()),
        artifacts: vec![source.to_owned()],
        from: Actor::Agent,
        attempt: None,
        created: ago(feed, at),
        read: None,
        card: None,
        outcome: None,
        placement: None,
    };
    let mut create = proposal(
        "I-4",
        "Session actions brief",
        "Every later actions task follows this brief; keep it beside the rollout findings, in a folder of its own.",
        &brief,
        40 * MINUTE,
    );
    create.placement = PlacementTarget::from_tree(
        &library,
        PlacementDestination::Create {
            folder: Some("F-1".into()),
            new_folder: Some("Briefs".into()),
        },
    );
    let page = PlacementPage {
        title: findings.title.clone(),
        updated: findings.updated,
    };
    let mut stale = proposal(
        "I-5",
        "Rollout findings",
        "The findings should carry the brief they answer as their newest revision.",
        &brief,
        3 * HOUR,
    );
    stale.placement = Some(PlacementTarget {
        destination: PlacementDestination::Update {
            document: "D-1".into(),
            revision: findings.revision.saturating_sub(1).max(1),
        },
        path: routing.clone(),
        document: Some(page.clone()),
    });
    let mut accepted = proposal(
        "I-6",
        "Rollout findings",
        "The final report supersedes the draft the findings were published from.",
        &report,
        2 * HOUR + 30 * MINUTE,
    );
    accepted.read = Some(ago(feed, 2 * HOUR + 10 * MINUTE));
    accepted.placement = Some(PlacementTarget {
        destination: PlacementDestination::Update {
            document: "D-1".into(),
            revision: 1,
        },
        path: routing.clone(),
        document: Some(page),
    });
    accepted.outcome = Some(InboxOutcome {
        resolution: InboxResolution::Accepted,
        at: ago(feed, 2 * HOUR),
        by: Actor::Owner,
        seq: None,
        note: None,
        placement: Some(PlacementResult {
            document: "D-1".into(),
            revision: findings.revision,
            title: findings.title.clone(),
            path: routing,
        }),
    });
    vec![create, stale, accepted]
}

/// A question on a task that is no longer Blocked, answered by the owner a day ago.
fn answered_question(feed: &Feed) -> Option<InboxItem> {
    let task = "T-10";
    let rec = record(feed, task)?;
    let seq = feed
        .changes
        .values()
        .find(|event| event.task.as_deref() == Some(task))?
        .seq;
    Some(InboxItem {
        placement: None,
        id: "I-2".into(),
        kind: InboxKind::Question,
        source: format!("blocked:{seq}"),
        project: rec.task.project.clone(),
        task: Some(task.into()),
        run: None,
        title: format!("{}: worker needs a reply", rec.task.title),
        summary: Some("Should a day with no records show as zero or as missing?".into()),
        artifacts: Vec::new(),
        from: Actor::Agent,
        attempt: None,
        created: ago(feed, DAY + 3 * HOUR),
        read: Some(ago(feed, DAY + 2 * HOUR)),
        card: None,
        outcome: Some(InboxOutcome {
            placement: None,
            resolution: InboxResolution::Answered,
            at: ago(feed, DAY + 2 * HOUR - 20 * MINUTE),
            by: Actor::Owner,
            seq: None,
            note: Some("Missing: zero would claim we know nothing was spent.".into()),
        }),
    })
}

/// How a question closes, from the latest event after its block, as corrald settles it.
fn resolution(kind: EventKind) -> Option<InboxResolution> {
    Some(match kind {
        EventKind::Replied => InboxResolution::Answered,
        EventKind::Resumed => InboxResolution::Resumed,
        EventKind::Dispatched => InboxResolution::Retried,
        EventKind::Stopped => InboxResolution::Stopped,
        EventKind::Dropped => InboxResolution::Dropped,
        EventKind::Moved | EventKind::Landed | EventKind::Reopened | EventKind::Done => {
            InboxResolution::Cleared
        }
        _ => return None,
    })
}

fn block_seq(item: &InboxItem) -> u64 {
    item.source
        .strip_prefix("blocked:")
        .and_then(|seq| seq.parse().ok())
        .unwrap_or(0)
}

/// Opens a question for each block without one (superseding an older one on the same task)
/// and closes each open question whose task left Blocked.
pub(super) fn settle(feed: &mut Feed) {
    let mut rows = items(feed);
    for rec in records(feed) {
        let id = rec.task.id.as_str();
        let Some(blocked) = rec
            .task
            .blocked
            .as_ref()
            .filter(|_| rec.task.status == Status::Blocked)
        else {
            close(feed, &mut rows, id);
            continue;
        };
        let Some(event) =
            feed.changes.values().rev().find(|event| {
                event.kind == EventKind::Blocked && event.task.as_deref() == Some(id)
            })
        else {
            continue;
        };
        let source = format!("blocked:{}", event.seq);
        if rows.iter().any(|item| item.source == source) {
            continue;
        }
        for item in rows.iter_mut().filter(|item| {
            item.open() && item.kind == InboxKind::Question && item.task.as_deref() == Some(id)
        }) {
            item.outcome = Some(InboxOutcome {
                placement: None,
                resolution: InboxResolution::Superseded,
                at: event.ts,
                by: event.actor,
                seq: Some(event.seq),
                note: None,
            });
        }
        let item = InboxItem {
            placement: None,
            id: next_id(&rows),
            kind: InboxKind::Question,
            source,
            project: rec.task.project.clone(),
            task: Some(id.to_owned()),
            run: event.run.clone(),
            title: format!("{}: {}", rec.task.title, blocked.reason),
            summary: blocked.detail.clone(),
            artifacts: Vec::new(),
            from: event.actor,
            attempt: None,
            created: event.ts,
            read: None,
            card: None,
            outcome: None,
        };
        rows.push(item);
    }
    keep(feed, rows);
}

/// Closes task `task`'s open questions by the latest settling event after their block.
fn close(feed: &Feed, rows: &mut [InboxItem], task: &str) {
    for item in rows.iter_mut().filter(|item| {
        item.open() && item.kind == InboxKind::Question && item.task.as_deref() == Some(task)
    }) {
        let since = block_seq(item);
        let after = || {
            feed.changes
                .values()
                .rev()
                .filter(move |event| event.seq > since && event.task.as_deref() == Some(task))
        };
        // An owner's reply answers the block even though the worker's Resumed follows it, as
        // corrald resolves it on the reply itself.
        let settled = after()
            .find(|event| event.kind == EventKind::Replied)
            .map(|event| (event, InboxResolution::Answered))
            .or_else(|| {
                after()
                    .find_map(|event| resolution(event.kind).map(|resolution| (event, resolution)))
            });
        item.outcome = Some(match settled {
            Some((event, resolution)) => InboxOutcome {
                placement: None,
                resolution,
                at: event.ts,
                by: event.actor,
                seq: Some(event.seq),
                note: (resolution == InboxResolution::Answered)
                    .then(|| event.detail.get("text")?.as_str().map(str::to_owned))
                    .flatten()
                    .filter(|text| !text.trim().is_empty()),
            },
            None => InboxOutcome {
                placement: None,
                resolution: InboxResolution::Cleared,
                at: ago(feed, 0),
                by: Actor::Auto,
                seq: None,
                note: None,
            },
        });
    }
}

/// The open and unread items of `project`, for its row.
pub(super) fn count(feed: &Feed, project: &str) -> Option<InboxCount> {
    let rows = items(feed);
    let mine = rows
        .iter()
        .filter(|item| item.project.as_deref() == Some(project));
    let (open, unread) = mine.fold((0, 0), |(open, unread), item| {
        (
            open + u64::from(item.open()),
            unread + u64::from(item.read.is_none()),
        )
    });
    // The sample serves every held Inbox list again itself after a change.
    Some(InboxCount {
        open,
        unread,
        changed: 0,
    })
}

fn matches(item: &InboxItem, words: &str) -> bool {
    let hay = [
        Some(item.id.as_str()),
        Some(item.title.as_str()),
        item.summary.as_deref(),
        item.project.as_deref(),
        item.task.as_deref(),
        Some(item.source.as_str()),
        item.outcome
            .as_ref()
            .map(|outcome| outcome.resolution.as_str()),
        item.outcome
            .as_ref()
            .and_then(|outcome| outcome.note.as_deref()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();
    words
        .split_whitespace()
        .all(|word| hay.contains(&word.to_lowercase()))
}

/// Serves `target`: To review newest first, History most recently resolved first.
pub(super) fn serve(feed: &mut Feed, target: &DetailRef) -> Result<(), String> {
    let DetailRef::Inbox {
        history,
        project,
        filter,
    } = target
    else {
        return Err("not an Inbox request".into());
    };
    let mut rows: Vec<InboxItem> = items(feed)
        .into_iter()
        .filter(|item| item.open() != *history)
        .filter(|item| project.is_none() || item.project == *project)
        .filter(|item| filter.as_deref().is_none_or(|words| matches(item, words)))
        .collect();
    if *history {
        rows.sort_by_key(|item| std::cmp::Reverse(item.outcome.as_ref().map(|outcome| outcome.at)));
    } else {
        rows.sort_by_key(|item| std::cmp::Reverse(item.created));
    }
    put(feed, target.clone(), DetailBody::Inbox(InboxPage { rows }));
    Ok(())
}

/// Serves every Inbox list the app holds again after the sample changed.
pub(super) fn again(feed: &mut Feed) {
    let held: Vec<DetailRef> = feed
        .details
        .values()
        .map(|cache| cache.target.clone())
        .filter(|target| matches!(target, DetailRef::Inbox { .. }) && *target != store())
        .collect();
    for target in held {
        // Every held target is an Inbox request, which serve always answers.
        let _ = serve(feed, &target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rebuild of the sample's details must not wipe the items To review serves.
    #[test]
    fn the_sample_to_review_holds_a_handoff_and_a_question() {
        let mut feed = super::super::feed(1_800_000_000, "2027-01-15".into(), "08:00".into(), None);
        let target = DetailRef::Inbox {
            history: false,
            project: None,
            filter: None,
        };
        super::super::detail(&mut feed, &target, None).unwrap();
        let Some(DetailBody::Inbox(page)) = feed.detail(&target).and_then(|c| c.body()) else {
            panic!("no inbox page");
        };
        let kinds: Vec<_> = page.rows.iter().map(|item| item.kind).collect();
        assert!(kinds.contains(&InboxKind::Handoff), "{kinds:?}");
        assert!(kinds.contains(&InboxKind::Question), "{kinds:?}");
    }
}
