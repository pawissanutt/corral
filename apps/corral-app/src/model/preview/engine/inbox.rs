//! The Inbox operations on the sample's items, as corrald applies them: reading never changes
//! an outcome; a handoff is acknowledged; a question is refused with its task's next steps.

use corral_types::inbox::{InboxKind, InboxOutcome, InboxResolution};
use corral_types::{Actor, Op};

use super::super::inbox::{items, keep};
use super::super::{ago, record};
use super::{Applied, Fail, refuse};
use crate::model::daemon::Feed;

/// Applies an Inbox operation; None for any other.
pub(super) fn apply(feed: &mut Feed, op: &Op) -> Option<Applied> {
    Some(match op {
        Op::InboxRead { id, read } => read_item(feed, id, *read),
        Op::InboxAcknowledge { id } => acknowledge(feed, id),
        Op::InboxHandoff { .. } => Err(Fail::Unsupported(
            "Preview handoffs come from its sample; nothing was handed off".into(),
        )),
        _ => return None,
    })
}

fn missing(id: &str) -> Fail {
    Fail::Missing(format!("inbox item {id} not found"))
}

fn read_item(feed: &mut Feed, id: &str, read: bool) -> Applied {
    let mut rows = items(feed);
    let now = ago(feed, 0);
    let item = rows
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| missing(id))?;
    item.read = if read { item.read.or(Some(now)) } else { None };
    keep(feed, rows);
    Ok(None)
}

fn acknowledge(feed: &mut Feed, id: &str) -> Applied {
    let mut rows = items(feed);
    let now = ago(feed, 0);
    let item = rows
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| missing(id))?;
    if item.kind != InboxKind::Handoff {
        let next = item
            .task
            .as_deref()
            .and_then(|task| record(feed, task))
            .and_then(|record| record.task.blocked)
            .map(|blocked| blocked.next)
            .unwrap_or_default();
        return Err(refuse(
            format!(
                "{id} is a required action: answer it through its task, not by acknowledging it"
            ),
            next,
        ));
    }
    if item.open() {
        item.outcome = Some(InboxOutcome {
            resolution: InboxResolution::Acknowledged,
            at: now,
            by: Actor::Owner,
            seq: None,
            note: None,
        });
        item.read.get_or_insert(now);
        keep(feed, rows);
    }
    Ok(None)
}
