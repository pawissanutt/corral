//! The commit an artifact was recorded with, when `done` attached it in the same transaction as
//! a worker's submission: the summary and every report scanned from the submitted tree. The
//! catalog supplies it on read; nothing stores it and nothing infers it from a later run.

use anyhow::{Context, Result};
use rusqlite::OptionalExtension;

use crate::Store;

/// The first Done of the artifact's run after its attachment, only when that attachment falls in
/// the Done's own scan interval (from `artifact_scan_after_seq`, the summary's event, onwards).
/// A later Done's interval starts after it, and an artifact attached during the run precedes it.
const SUBMITTED_WITH: &str = "SELECT json_extract(d.detail, '$.sha') FROM events a
    JOIN events d ON d.task = a.task AND d.run = a.run AND d.kind = 'done' AND d.seq > a.seq
    WHERE a.kind = 'artifact' AND json_extract(a.detail, '$.reference') = ?1
      AND a.seq >= json_extract(d.detail, '$.artifact_scan_after_seq')
    ORDER BY d.seq LIMIT 1";

impl Store {
    pub(crate) fn artifact_revisions(&self) -> Result<rusqlite::CachedStatement<'_>> {
        self.connection
            .prepare_cached(SUBMITTED_WITH)
            .context("prepare artifact revision lookup")
    }
}

/// The full commit `reference` was submitted with, when the store recorded one.
pub(crate) fn revision(
    lookup: &mut rusqlite::Statement<'_>,
    reference: &str,
) -> Result<Option<String>> {
    Ok(lookup
        .query_row([reference], |row| row.get::<_, Option<String>>(0))
        .optional()
        .context("read artifact revision")?
        .flatten()
        .filter(|sha| matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())))
}
