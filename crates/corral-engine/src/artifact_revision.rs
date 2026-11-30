//! The commit an artifact was recorded with, when `done` attached it in the same transaction as
//! a worker's submission: the summary and every report scanned from the submitted tree. The
//! catalog supplies it on read; nothing stores it and nothing infers it from a later run.

use anyhow::{Context, Result};
use rusqlite::OptionalExtension;

use crate::Store;

/// The first Done of the artifact's run after its attachment, only when that attachment falls in
/// the Done's own scan interval (from `artifact_scan_after_seq`, the summary's event, onwards).
/// A later Done's interval starts after it, and an artifact attached during the run precedes it.
const SUBMITTED_WITH: &str =
    "SELECT json_extract(d.detail, '$.sha'), json_extract(d.detail, '$.project')
    FROM events a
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

/// The full commit `reference` was submitted with and the project that submission recorded,
/// when the store recorded both: a commit names nothing without the repository it is in, and
/// the task's project now may be another one.
pub(crate) fn revision(
    lookup: &mut rusqlite::Statement<'_>,
    reference: &str,
) -> Result<Option<(String, String)>> {
    let found = lookup
        .query_row([reference], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
            ))
        })
        .optional()
        .context("read artifact revision")?;
    Ok(match found {
        Some((Some(sha), Some(project)))
            if matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Some((sha, project))
        }
        _ => None,
    })
}

/// Sets the catalog-supplied revision of `artifact` and the project it was recorded in.
pub(crate) fn supply(
    lookup: &mut rusqlite::Statement<'_>,
    artifact: &mut crate::Artifact,
    reference: &str,
) -> Result<()> {
    let (revision, project) = revision(lookup, reference)?.unzip();
    artifact.revision = revision;
    artifact.revision_project = project;
    Ok(())
}
