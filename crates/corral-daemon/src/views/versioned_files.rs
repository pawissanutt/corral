//! Project file navigation: every request authorizes its project and exact source anew.
use std::path::Path;

use anyhow::{Result, ensure};
use corral_engine::{
    Engine,
    project_files::{FileTreeKind, MissingFileCommit, ProjectFiles},
};
use corral_protocol::detail::*;
use serde::Serialize;

use super::{details, fingerprint, json_len};
use crate::state::Shared;

#[cfg(test)]
#[path = "versioned_files_tests.rs"]
mod tests;

const LIST_ROWS: usize = 200;
const ROW_BYTES: usize = 40 * 1024;
type FileResult<T> = std::result::Result<T, FileUnavailable>;

pub(super) fn read(
    shared: &Shared,
    engine: &Engine,
    query: &DetailGet,
) -> Result<Option<DetailReply>> {
    let (project, request) = match &query.target {
        DetailRef::FileVersion { project, selection } => (project, Request::Resolve(selection)),
        DetailRef::VersionedFile { target, operation } => {
            (&target.project, Request::Read(target, operation))
        }
        _ => return Ok(None),
    };
    ensure!(
        query.page.is_none(),
        "invalid: versioned file reads do not paginate"
    );
    let result = dispatch(shared, engine, project, request)
        .unwrap_or_else(|reason| VersionedFileDetail::Unavailable { reason });
    // Check authorization and availability even on a conditional read.
    let etag = fingerprint(&(&query.target, &result))?;
    details::reply(
        query,
        engine.store.latest_seq()?,
        etag,
        DetailBody::VersionedFile(result),
        None,
    )
    .map(Some)
}

enum Request<'a> {
    Resolve(&'a FileVersionSelection),
    Read(&'a VersionedFileTarget, &'a VersionedFileOperation),
}

fn dispatch(
    shared: &Shared,
    engine: &Engine,
    project: &str,
    request: Request<'_>,
) -> FileResult<VersionedFileDetail> {
    if let Request::Read(target, operation) = &request {
        validate(target, operation)?;
    }
    if project.len() > FILE_PATH_MAX_BYTES || project.chars().any(char::is_control) {
        return Err(FileUnavailable::AccessRefused);
    }
    let files = engine
        .project_files(project)
        .map_err(|_| FileUnavailable::AccessRefused)?
        .ok_or(FileUnavailable::MissingVersion)?;
    match request {
        Request::Resolve(FileVersionSelection::Branch { branch }) => {
            if branch.as_ref().is_some_and(|name| {
                name.is_empty()
                    || name.len() > FILE_PATH_MAX_BYTES
                    || name.chars().any(char::is_control)
            }) {
                return Err(FileUnavailable::AccessRefused);
            }
            let sha =
                observed(files.tip(branch.as_deref()))?.ok_or(FileUnavailable::MissingVersion)?;
            Ok(VersionedFileDetail::Resolved {
                project: project.into(),
                source: FileSource::Commit { sha },
            })
        }
        Request::Resolve(FileVersionSelection::Worktree { session }) => {
            live(shared, engine, project, files.repo(), session, None)
        }
        Request::Read(target, operation) => match &target.source {
            FileSource::Commit { sha } => committed(&files, target, sha, operation),
            FileSource::Worktree { session, identity } => {
                if identity.len() != 64
                    || !identity
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(FileUnavailable::AccessRefused);
                }
                live(
                    shared,
                    engine,
                    project,
                    files.repo(),
                    session,
                    Some((target, operation, identity)),
                )
            }
        },
    }
}

fn validate(target: &VersionedFileTarget, operation: &VersionedFileOperation) -> FileResult<()> {
    let preview = matches!(operation, VersionedFileOperation::Preview);
    if !valid_path(&target.path, !preview) || !preview && target.lines.is_some() {
        return Err(FileUnavailable::AccessRefused);
    }
    if target.lines.is_some_and(|lines| {
        lines.start == 0
            || lines.end < lines.start
            || lines.end - lines.start >= FILE_PREVIEW_LINES_MAX
    }) {
        return Err(FileUnavailable::RangeOutsideFile);
    }
    match operation {
        VersionedFileOperation::Search { query, limit }
            if !target.path.is_empty()
                || query.is_empty()
                || query.len() > FILE_SEARCH_QUERY_MAX_BYTES
                || query.chars().any(char::is_control)
                || !(1..=FILE_SEARCH_LIMIT_MAX).contains(limit) =>
        {
            Err(FileUnavailable::AccessRefused)
        }
        _ => Ok(()),
    }
}

pub(super) fn valid_path(path: &str, allow_root: bool) -> bool {
    if path.is_empty() {
        return allow_root;
    }
    let windows_drive =
        matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    path.len() <= FILE_PATH_MAX_BYTES && !windows_drive && path.split('/').all(visible)
}

pub(super) fn visible(name: &str) -> bool {
    // Use the same boundary for immutable and live file names, including old session selectors.
    !name.is_empty()
        && name.len() <= 255
        && !name.chars().any(char::is_control)
        && !name.contains(['/', '\\'])
        && ![
            ".",
            "..",
            ".git",
            ".hg",
            ".svn",
            ".corral",
            ".corral-next",
            ".worktrees",
        ]
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
}

fn observed<T>(result: Result<T>) -> FileResult<T> {
    // Git (and ordinary I/O) diagnostics may include host paths. No detail returns them.
    result.map_err(|error| {
        if error.is::<MissingFileCommit>() {
            FileUnavailable::MissingVersion
        } else {
            FileUnavailable::ReadFailed
        }
    })
}

fn committed(
    files: &ProjectFiles,
    target: &VersionedFileTarget,
    sha: &str,
    operation: &VersionedFileOperation,
) -> FileResult<VersionedFileDetail> {
    if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(FileUnavailable::AccessRefused);
    }
    let sha = sha.to_ascii_lowercase();
    let target = VersionedFileTarget {
        source: FileSource::Commit { sha: sha.clone() },
        ..target.clone()
    };
    let path = &target.path;
    match operation {
        VersionedFileOperation::List => {
            let tree =
                observed(files.tree(&sha, path, false))?.ok_or(FileUnavailable::MissingPath)?;
            let mut entries = tree
                .entries
                .into_iter()
                .filter_map(|entry| {
                    let name = if path.is_empty() {
                        &entry.path
                    } else {
                        entry.path.strip_prefix(path)?.strip_prefix('/')?
                    };
                    (visible(name)
                        && valid_path(&entry.path, false)
                        && !matches!(entry.kind, FileTreeKind::Unsupported))
                    .then(|| SessionFileEntry {
                        name: name.into(),
                        directory: matches!(entry.kind, FileTreeKind::Directory),
                    })
                })
                .collect::<Vec<_>>();
            entries.sort_unstable_by(|a, b| (!a.directory, &a.name).cmp(&(!b.directory, &b.name)));
            let truncated = cap_rows(&mut entries, LIST_ROWS)? || tree.truncated;
            Ok(VersionedFileDetail::Directory {
                target,
                listing: SessionFiles { entries, truncated },
            })
        }
        VersionedFileOperation::Search { query, limit } => {
            let tree =
                observed(files.tree(&sha, "", true))?.ok_or(FileUnavailable::MissingVersion)?;
            let query = query.to_lowercase();
            let mut paths = tree
                .entries
                .into_iter()
                .filter_map(|entry| {
                    (matches!(entry.kind, FileTreeKind::Regular(_))
                        && valid_path(&entry.path, false)
                        && entry.path.to_lowercase().contains(&query))
                    .then_some(entry.path)
                })
                .collect::<Vec<_>>();
            let truncated = cap_rows(&mut paths, usize::from(*limit))? || tree.truncated;
            Ok(VersionedFileDetail::Search {
                target,
                matches: SessionFileSearch { paths, truncated },
            })
        }
        VersionedFileOperation::Preview => {
            let entry = observed(files.entry(&sha, path))?.ok_or(FileUnavailable::MissingPath)?;
            let FileTreeKind::Regular(blob) = entry.kind else {
                return Err(FileUnavailable::UnsupportedPreview);
            };
            let bytes = observed(files.blob(&blob, FILE_PREVIEW_FILE_MAX_BYTES))?
                .ok_or(FileUnavailable::TooLarge)?;
            let preview = preview(&bytes, target.lines)?;
            Ok(VersionedFileDetail::Preview { target, preview })
        }
    }
}

fn cap_rows(rows: &mut Vec<impl Serialize>, max: usize) -> FileResult<bool> {
    let mut left = ROW_BYTES;
    let mut keep = 0;
    for row in rows.iter().take(max) {
        let bytes = observed(json_len(row))? + 1;
        if bytes > left {
            break;
        }
        left -= bytes;
        keep += 1;
    }
    let truncated = keep < rows.len();
    rows.truncate(keep);
    Ok(truncated)
}

type LiveRead<'a> = (&'a VersionedFileTarget, &'a VersionedFileOperation, &'a str);

#[cfg(target_os = "linux")]
fn live(
    shared: &Shared,
    engine: &Engine,
    project: &str,
    repo: &Path,
    session: &str,
    pinned: Option<LiveRead<'_>>,
) -> FileResult<VersionedFileDetail> {
    // Ad hoc Build records name a reusable path, not a registered checkout lifetime.
    if crate::sessions::is_build(session) {
        return Err(FileUnavailable::AccessRefused);
    }
    let read = || live_checkout(shared, engine, project, repo, session, pinned);
    observed(engine.try_read_live_task_files(read))?.ok_or(FileUnavailable::VersionBusy)?
}

#[cfg(target_os = "linux")]
fn live_checkout(
    shared: &Shared,
    engine: &Engine,
    project: &str,
    repo: &Path,
    session: &str,
    pinned: Option<LiveRead<'_>>,
) -> FileResult<VersionedFileDetail> {
    let checkout = super::versioned_worktree::open(shared, engine, project, repo, session)?;
    let Some((target, operation, identity)) = pinned else {
        let source = FileSource::Worktree {
            session: checkout.session.clone(),
            identity: checkout.identity.clone(),
        };
        return Ok(VersionedFileDetail::Resolved {
            project: project.into(),
            source,
        });
    };
    if checkout.identity != identity {
        return Err(FileUnavailable::MissingVersion);
    }
    let target = VersionedFileTarget {
        source: FileSource::Worktree {
            session: checkout.session.clone(),
            identity: identity.into(),
        },
        ..target.clone()
    };
    match operation {
        VersionedFileOperation::List => {
            let listing = checkout.list(&target.path)?;
            Ok(VersionedFileDetail::Directory { target, listing })
        }
        VersionedFileOperation::Search { query, limit } => {
            let matches = checkout.search(query, usize::from(*limit))?;
            Ok(VersionedFileDetail::Search { target, matches })
        }
        VersionedFileOperation::Preview => {
            let bytes = checkout.bytes(&target.path, FILE_PREVIEW_FILE_MAX_BYTES)?;
            let preview = preview(&bytes, target.lines)?;
            Ok(VersionedFileDetail::Preview { target, preview })
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn live(
    _: &Shared,
    _: &Engine,
    _: &str,
    _: &Path,
    _: &str,
    _: Option<LiveRead<'_>>,
) -> FileResult<VersionedFileDetail> {
    Err(FileUnavailable::AccessRefused)
}

fn preview(bytes: &[u8], requested: Option<FileLineRange>) -> FileResult<TextFilePreview> {
    let text = std::str::from_utf8(bytes).map_err(|_| FileUnavailable::UnsupportedPreview)?;
    if bytes.contains(&0) {
        return Err(FileUnavailable::UnsupportedPreview);
    }
    let lines = text.split_inclusive('\n');
    // Input is capped to one MiB, so the number of lines always fits u32.
    let total_lines = lines.clone().count() as u32;
    if total_lines == 0 && requested.is_none() {
        return Ok(TextFilePreview {
            text: String::new(),
            lines: None,
            total_lines,
        });
    }
    let FileLineRange { start, end } = requested.unwrap_or(FileLineRange {
        start: 1,
        end: FILE_PREVIEW_LINES_MAX,
    });
    if start > total_lines {
        return Err(FileUnavailable::RangeOutsideFile);
    }
    let count = end.min(total_lines) - start + 1;
    let mut text = String::new();
    let mut returned = 0;
    for line in lines.skip((start - 1) as usize).take(count as usize) {
        if text.len() + line.len() > FILE_PREVIEW_TEXT_MAX_BYTES {
            break;
        }
        text.push_str(line);
        returned += 1;
    }
    if returned == 0 {
        return Err(FileUnavailable::TooLarge);
    }
    Ok(TextFilePreview {
        text,
        lines: Some(FileLineRange {
            start,
            end: start + returned - 1,
        }),
        total_lines,
    })
}
