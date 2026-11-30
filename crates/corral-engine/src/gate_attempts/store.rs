use anyhow::{Context, Result};
use corral_types::GateAttempt;
use rusqlite::params;

use super::StoredAttempt;
use crate::{Check, Store, store::encode};

impl Store {
    /// Landing gates also pin their integration base, even if a different base
    /// happens to produce the same candidate SHA. Legacy/ordinary gates are SHA-only.
    pub(crate) fn gate_landing_base(&self, check: &Check) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT (SELECT json_extract(document,'$.landing_base') FROM gate_attempts
             WHERE task=?1 AND json_extract(document,'$.check.log')=?2)",
                params![check.task, check.log],
                |row| row.get(0),
            )
            .context("read landing gate's pinned base")
    }

    /// Legacy checks lack evidence that the worktree matched the original tree.
    pub(crate) fn gate_proves_landing(&self, check: &Check, base: &str) -> Result<bool> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM gate_attempts
              WHERE task=?1 AND json_extract(document,'$.check.log')=?2
                AND json_extract(document,'$.original_tree')=1
                AND coalesce(json_extract(document,'$.landing_base'), ?3)=?3)",
                params![check.task, check.log, base],
                |row| row.get(0),
            )
            .context("verify gate proof for the original landing tree")
    }

    pub(super) fn latest_stored_gate_attempt(&self, task: &str) -> Result<Option<StoredAttempt>> {
        self.optional_document(
            "SELECT document FROM gate_attempts WHERE task=?1 ORDER BY seq DESC LIMIT 1",
            [task],
        )
    }

    pub(super) fn gate_attempt(&self, task: &str, id: &str) -> Result<Option<StoredAttempt>> {
        self.optional_document(
            "SELECT document FROM gate_attempts WHERE task=?1 AND id=?2",
            params![task, id],
        )
    }

    pub(super) fn record_gate_interruption(&self, stored: StoredAttempt) -> Result<StoredAttempt> {
        let attempt = &stored.attempt;
        let updated = self
            .connection
            .execute(
                "UPDATE gate_attempts SET document=?3 WHERE task=?1 AND id=?2
                AND json_extract(document, '$.finished') IS NULL
                AND json_extract(document, '$.decision.cancelled') IS NULL
                AND json_extract(document, '$.decision.timed_out') IS NULL",
                params![attempt.task, attempt.id, encode(&stored)?],
            )
            .context("record observed gate interruption")?;
        if updated == 0 {
            return self
                .gate_attempt(&attempt.task, &attempt.id)?
                .context("gate attempt disappeared");
        }
        Ok(stored)
    }

    pub(super) fn finish_gate_attempt(&self, attempt: &GateAttempt) -> Result<()> {
        self.connection
            .execute(
                "UPDATE gate_attempts SET document=json_set(?3,
                    '$.landing_base', json_extract(document, '$.landing_base'),
                    '$.original_tree', json(CASE WHEN json_extract(document, '$.original_tree')=1
                        THEN 'true' ELSE 'false' END))
                 WHERE task=?1 AND id=?2",
                params![attempt.task, attempt.id, encode(attempt)?],
            )
            .context("finish gate attempt")?;
        Ok(())
    }
}
