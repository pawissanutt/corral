//! The served candidate's Diff tab: each file of the stored diff, and its patch once expanded
//! (fetched as `ReviewFile`, never read from a host path).

use corral_protocol::detail::{DetailBody, ReviewDetail, ReviewFile};

use crate::model::daemon::Feed;
use crate::model::effect::Env;
use crate::model::hue::Hue;
use crate::model::nav::Form;
use crate::model::text::span;

use crate::model::board::LineKind;
use crate::model::files::{FileTarget, Version};

use super::diff::{NumberedLine, parse_patch};
use super::live::{Shown, file_ref};
use super::view::{ButtonStyle, DiffView, FileBody, FileView, HunkView, button, hunk_content};
use super::{Action, Layout, State};

/// The commits a file's patch is read at, as corrald recorded them with that stored patch: the
/// submission's head and base (`PatchPage.head`, `PatchPage.base`), or the base it still attaches
/// as the candidate's coordinates to that same head. The base side reads the file's decoded path
/// before a rename. A side without a recorded commit still opens, as a version not recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sides {
    /// The project the commits are in: recorded with the patch, or the task's own while corrald
    /// still attaches its live candidate coordinates. None leaves both sides unrecorded.
    recorded: Option<String>,
    /// The task's project now, where an unrecorded side offers its current version.
    project: Option<String>,
    base: Option<String>,
    head: Option<String>,
    old_path: Option<String>,
}

impl Sides {
    /// `notes` are the patch's header lines: an older corrald names the pre-rename path only
    /// there, in Git's own spelling.
    pub(super) fn of(
        project: Option<String>,
        patch: &corral_protocol::detail::PatchPage,
        notes: &[String],
    ) -> Sides {
        let head = patch.head.clone();
        let base = patch.base.clone().or_else(|| {
            patch
                .candidate
                .as_ref()
                .filter(|candidate| head.as_deref() == Some(candidate.head.as_str()))
                .map(|candidate| candidate.base.clone())
        });
        // An older corrald names no project: its coordinates are trusted only while it attaches
        // them as the live candidate, which is the task's checkout now.
        let recorded = patch
            .project
            .clone()
            .or_else(|| patch.candidate.as_ref().and(project.clone()));
        Sides {
            recorded,
            project,
            base,
            head,
            old_path: patch.old_path.clone().or_else(|| {
                notes
                    .iter()
                    .find_map(|note| {
                        note.strip_prefix("rename from ")
                            .or_else(|| note.strip_prefix("copy from "))
                    })
                    .map(git_path)
            }),
        }
    }

    /// The lines of `kind` a hunk holds, in the file at that side's commit.
    pub(super) fn open(
        &self,
        path: &str,
        lines: &[NumberedLine],
        kind: LineKind,
    ) -> Option<FileTarget> {
        let path = match kind {
            LineKind::Del => self.old_path.as_deref().unwrap_or(path),
            _ => path,
        };
        let numbers = lines
            .iter()
            .filter(|line| line.kind == kind)
            .filter_map(|line| match kind {
                LineKind::Del => line.old,
                _ => line.new,
            });
        let (first, last) = numbers.fold(None, |range: Option<(u32, u32)>, n| {
            Some(range.map_or((n, n), |(a, b)| (a.min(n), b.max(n))))
        })?;
        let sha = match kind {
            LineKind::Del => self.base.as_ref(),
            _ => self.head.as_ref(),
        }
        .filter(|sha| matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()));
        let recorded = sha.zip(self.recorded.as_deref());
        let unrecorded = recorded.is_none();
        let (project, version) = match recorded {
            Some((sha, project)) => (project, Version::Commit(sha.to_ascii_lowercase())),
            None => (self.project.as_deref()?, Version::Head),
        };
        let target = FileTarget::new(project, version, path, Some((first, last)));
        // No commit recorded for this side: say so, and offer the current version explicitly.
        Some(target.asking(unrecorded.then_some(crate::model::files::Ask::Version)))
    }
}

/// A path as Git writes it in a patch header: plain, or C-quoted with octal escapes for
/// bytes outside ASCII (`"\303\251.rs"` is `é.rs`).
fn git_path(path: &str) -> String {
    let Some(body) = path
        .strip_prefix('"')
        .and_then(|body| body.strip_suffix('"'))
    else {
        return path.to_owned();
    };
    let mut decoded = Vec::with_capacity(body.len());
    let mut bytes = body.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            decoded.push(byte);
            continue;
        }
        let Some(next) = bytes.next() else { break };
        let octal = |byte: Option<u8>| {
            byte.filter(|b| (b'0'..=b'7').contains(b))
                .map_or(0, |b| b - b'0')
        };
        decoded.push(match next {
            b'a' => 7,
            b'b' => 8,
            b't' => 9,
            b'n' => 10,
            b'v' => 11,
            b'f' => 12,
            b'r' => 13,
            b'0'..=b'3' => {
                let (middle, last) = (octal(bytes.next()), octal(bytes.next()));
                (next - b'0') * 64 + middle * 8 + last
            }
            value => value,
        });
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn file_view(
    state: &State,
    feed: &Feed,
    shown: &Shown,
    file: &ReviewFile,
    layout: Layout,
) -> FileView {
    let id = shown.id();
    let heading = vec![
        span(file.path.clone()).mono(),
        span(format!(" +{}", file.added)).hue(Hue::Ok),
        span(format!(" −{}", file.deleted)).hue(Hue::Fail),
    ];
    let expanded = state.expanded.contains(&(id.clone(), file.path.clone()));
    let mut view = FileView {
        path: file.path.clone(),
        heading,
        ask: None,
        collapse: None,
        body: FileBody::Collapsed(button(
            format!("{} changed lines · expand", file.added + file.deleted),
            Action::Expand(file.path.clone()),
            ButtonStyle::Ghost,
        )),
    };
    if !expanded {
        return view;
    }
    view.collapse = Some(button(
        "Collapse",
        Action::Collapse(file.path.clone()),
        ButtonStyle::Quiet,
    ));
    let cache = feed.detail(&file_ref(id, &file.path));
    let patch = cache.and_then(|cache| match cache.body() {
        Some(DetailBody::ReviewFile(page)) => Some(page),
        _ => None,
    });
    let Some(patch) = patch else {
        view.body = match cache.and_then(|cache| cache.error.as_ref()) {
            Some(error) => FileBody::Unavailable(format!(
                "Patch unavailable: {}. Collapse and expand to try again.",
                error.message
            )),
            None => FileBody::Loading("Loading this file's patch…".into()),
        };
        return view;
    };
    let parsed = parse_patch(&patch.patch, true);
    view.ask = Some(button(
        "Ask about this file",
        Action::AskAbout {
            path: file.path.clone(),
            hunk: parsed.hunks.first().map(|hunk| hunk.header.clone()),
        },
        ButtonStyle::Quiet,
    ));
    let sides = Sides::of(shown.task.row.task.project.clone(), patch, &parsed.notes);
    let mut notes = parsed.notes;
    if parsed.hunks.is_empty() && notes.is_empty() {
        notes.push("No textual changes are served for this file.".into());
    }
    view.body = FileBody::Hunks {
        hunks: parsed
            .hunks
            .into_iter()
            .map(|hunk| HunkView {
                base: sides.open(&file.path, &hunk.lines, LineKind::Del),
                candidate: sides.open(&file.path, &hunk.lines, LineKind::Add),
                header: hunk.header,
                content: hunk_content(hunk.lines, layout),
            })
            .collect(),
        notes,
        tail: patch.truncated.then(|| {
            "corrald stops this patch at its size bound; the rest of the file's changes are not served to the app.".into()
        }),
    };
    view
}

/// The Diff tab of a served candidate.
pub(super) fn diff(
    state: &State,
    feed: &Feed,
    shown: &Shown,
    review: &ReviewDetail,
    layout: Layout,
    env: Env,
) -> DiffView {
    DiffView {
        layout,
        notice: (env.form == Form::Phone)
            .then_some("Unified on phones; side by side needs ≥ 1100 pt of content."),
        files: review
            .files
            .iter()
            .map(|file| file_view(state, feed, shown, file, layout))
            .collect(),
        empty: review.files.is_empty().then(|| {
            if review.run.is_none() {
                "No worker run has finished for this task, so corrald stores no diff yet.".into()
            } else {
                "corrald reports no changed files for this candidate.".into()
            }
        }),
    }
}

#[cfg(test)]
#[path = "live_files_tests.rs"]
mod tests;
