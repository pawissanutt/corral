//! Pin each observation through its final ACK; observations may coalesce between walks.
use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use corral_protocol::{
    app::APP_CONTROL_MAX,
    frame::Frame,
    rows::TaskRow,
    subscription::{BoardCursor, SubOpen, Topic},
};

use crate::{
    state::Shared,
    views::{PageRows, Rows},
};

mod terminal;
pub(crate) use terminal::TerminalCache;
pub(super) use terminal::TerminalTopics;

mod session;
pub(super) use session::SessionTopics;
pub(crate) use session::{SessionLive, join_session_live, start_session_live};

const ROWS_PER_PAGE: usize = 100;

pub(super) struct Subscriber {
    pub topic: Topic,
    epoch: u64,
    reset: bool,
    tasks_delta: bool,
    rev: u64,
    pending: Option<BoardCursor>,
    delivered: Option<Arc<Rows>>,
    walk: Option<Walk>,
}

struct Walk {
    next: Arc<Rows>,
    upserts: Option<Vec<usize>>,
    row: usize,
    left: Vec<String>,
    removal: usize,
}

impl Walk {
    fn new(next: Arc<Rows>, old: Option<&Rows>, tasks_delta: bool) -> Self {
        let (upserts, left) = match (old, next.as_ref()) {
            (Some(Rows::Tasks(old)), Rows::Tasks(new)) if tasks_delta => {
                let (upserts, left) = task_changes(old, new);
                (Some(upserts), left)
            }
            (Some(old), _) => {
                let ids: BTreeSet<_> = (0..next.len()).map(|i| next.id(i)).collect();
                let left = (0..old.len())
                    .map(|i| old.id(i))
                    .filter(|id| !ids.contains(id))
                    .map(|id| id.into_owned())
                    .collect();
                (None, left)
            }
            (None, _) => (None, Vec::new()),
        };
        Self {
            next,
            upserts,
            row: 0,
            left,
            removal: 0,
        }
    }

    fn row_count(&self) -> usize {
        self.upserts
            .as_ref()
            .map_or_else(|| self.next.len(), Vec::len)
    }

    fn selection(&self, range: Range<usize>) -> PageRows<'_> {
        match &self.upserts {
            Some(upserts) => PageRows::Tasks(&upserts[range]),
            None => PageRows::Range(range),
        }
    }
}

// Compare the served rows, including all derived fields. Keep upserts in the new
// projection's order and removals in the old one's, regardless of lookup order.
fn task_changes(old: &[TaskRow], new: &[TaskRow]) -> (Vec<usize>, Vec<String>) {
    let mut remaining: HashMap<_, _> = old.iter().map(|row| (row.task.id.as_str(), row)).collect();
    let upserts = new
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            (remaining.remove(row.task.id.as_str()) != Some(row)).then_some(index)
        })
        .collect();
    let left = old
        .iter()
        .filter(|row| remaining.contains_key(row.task.id.as_str()))
        .map(|row| row.task.id.clone())
        .collect();
    (upserts, left)
}

impl Subscriber {
    pub(super) fn new(epoch: u64, open: SubOpen, patch_after: Option<u64>) -> Self {
        Self {
            topic: open.topic,
            epoch,
            tasks_delta: patch_after.is_some(),
            // The daemon does not keep replay history for disconnected callers.
            reset: open.since.is_some_and(|since| {
                since.epoch != epoch || since.cursor != BoardCursor::default()
            }),
            rev: patch_after.unwrap_or_default(),
            pending: None,
            delivered: None,
            walk: None,
        }
    }

    pub(super) fn revision(&self) -> u64 {
        self.rev
    }

    pub(super) fn ack(&mut self, cursor: BoardCursor) -> Result<()> {
        ensure!(
            self.pending.as_ref() == Some(&cursor),
            "ack does not match the in-flight cursor"
        );
        self.pending = None;
        if cursor.after.is_none() {
            self.delivered = self.walk.take().map(|walk| walk.next);
        }
        Ok(())
    }

    pub(super) fn reset_on_next_page(&mut self) {
        self.reset = true;
    }

    pub(super) fn next(
        &mut self,
        shared: &Shared,
        build_rows: bool,
        acp_workbench: bool,
    ) -> Result<Option<(Frame, bool)>> {
        if self.pending.is_some() {
            return Ok(None);
        }
        if self.reset || self.epoch != shared.epoch() {
            return Ok(Some((super::reset(self.topic, shared.epoch())?, true)));
        }
        if self.walk.is_none() {
            let next = if self.topic == Topic::Host {
                shared.host.latest(shared.root())
            } else if self.topic == Topic::Assistant && build_rows {
                shared.row_cache.assistant_with_builds(shared)?
            } else if self.topic == Topic::Projects && acp_workbench {
                shared.row_cache.projects_with_acp_workbench(shared)?
            } else {
                shared.row_cache.get(shared, self.topic)?
            };
            if self
                .delivered
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, &next))
            {
                return Ok(None);
            }
            self.rev = self
                .rev
                .checked_add(1)
                .context("topic revision exhausted")?;
            self.walk = Some(Walk::new(next, self.delivered.as_deref(), self.tasks_delta));
        }
        self.page().map(|frame| Some((frame, false)))
    }

    fn page(&mut self) -> Result<Frame> {
        let walk = self.walk.as_mut().context("topic walk is unavailable")?;
        let rows_remaining = walk.row_count() - walk.row;
        let left_remaining = walk.left.len() - walk.removal;
        let sending_rows = rows_remaining > 0;
        let mut count = if sending_rows {
            rows_remaining
        } else {
            left_remaining
        }
        .min(ROWS_PER_PAGE);
        loop {
            let (rows, left) = if sending_rows { (count, 0) } else { (0, count) };
            let row = walk.row + rows;
            let removal = walk.removal + left;
            let more = rows < rows_remaining || left < left_remaining;
            let cursor = BoardCursor {
                rev: self.rev,
                after: more.then(|| format!("{row}:{removal}")),
            };
            let frame = walk.next.frame(
                self.topic,
                self.epoch,
                cursor.clone(),
                walk.selection(walk.row..row),
                &walk.left[walk.removal..removal],
                more,
            )?;
            if frame.payload.len() <= APP_CONTROL_MAX {
                walk.row = row;
                walk.removal = removal;
                self.pending = Some(cursor);
                return Ok(frame);
            }
            ensure!(count > 1, "single topic row exceeds CONTROL budget");
            count /= 2;
        }
    }
}

#[cfg(test)]
mod tests;
