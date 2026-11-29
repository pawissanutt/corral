//! Engine-side outbox. Only an input never claimed is eligible to send.

use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params};

use crate::{Run, Store};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS acp_worker_initial (
    task TEXT NOT NULL, run TEXT NOT NULL, input_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','claimed','unknown','rejected','delivered')),
    text TEXT,
    CHECK((state = 'pending') = (text IS NOT NULL)),
    PRIMARY KEY(task,run),
    FOREIGN KEY(task,run) REFERENCES runs(task,id) ON DELETE CASCADE
);";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Initial {
    Pending,
    Claimed,
    Unknown,
    Rejected,
    Delivered,
}

impl Store {
    pub(crate) fn stage_acp_initial(&self, run: &Run, text: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO acp_worker_initial(task,run,input_id,state,text) VALUES (?1,?2,?3,'pending',?4)",
            params![run.task, run.id, initial_id(run), text],
        ).context("stage ACP initial input")?;
        Ok(())
    }

    pub(crate) fn acp_initial(&self, run: &Run) -> Result<Option<Initial>> {
        let state: Option<String> = self
            .connection
            .query_row(
                "SELECT state FROM acp_worker_initial WHERE task=?1 AND run=?2 AND input_id=?3",
                params![run.task, run.id, initial_id(run)],
                |row| row.get(0),
            )
            .optional()
            .context("read ACP initial input state")?;
        state
            .map(|state| {
                Ok(match state.as_str() {
                    "pending" => Initial::Pending,
                    "claimed" => Initial::Claimed,
                    "unknown" => Initial::Unknown,
                    "rejected" => Initial::Rejected,
                    "delivered" => Initial::Delivered,
                    _ => anyhow::bail!("invalid ACP initial input state"),
                })
            })
            .transpose()
    }

    /// Must commit before the first socket send. Clearing the text durably also
    /// ensures an interrupted caller can never accidentally replay the payload.
    pub(crate) fn claim_acp_initial(&self, run: &Run) -> Result<Option<String>> {
        let text = self.connection.query_row(
            "SELECT text FROM acp_worker_initial WHERE task=?1 AND run=?2 AND input_id=?3 AND state='pending'",
            params![run.task, run.id, initial_id(run)], |row| row.get(0),
        ).optional().context("read pending ACP initial input")?;
        if text.is_some() {
            ensure!(self.connection.execute(
                "UPDATE acp_worker_initial SET state='claimed', text=NULL WHERE task=?1 AND run=?2 AND input_id=?3 AND state='pending'",
                params![run.task, run.id, initial_id(run)],
            ).context("claim ACP initial input")? == 1, "ACP initial claim changed concurrently");
        }
        Ok(text)
    }

    pub(crate) fn finish_acp_initial(&self, run: &Run, state: Initial) -> Result<bool> {
        let state = match state {
            Initial::Unknown => "unknown",
            Initial::Rejected => "rejected",
            Initial::Delivered => "delivered",
            _ => anyhow::bail!("invalid ACP post-send state"),
        };
        Ok(self.connection.execute(
            "UPDATE acp_worker_initial SET state=?4 WHERE task=?1 AND run=?2 AND input_id=?3 AND state IN ('claimed','unknown') AND state<>?4",
            params![run.task, run.id, initial_id(run), state],
        ).context("record ACP initial delivery receipt")? == 1)
    }
}

fn initial_id(run: &Run) -> String {
    format!("initial:{}", run.id)
}
