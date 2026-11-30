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
    project: Option<String>,
    base: Option<String>,
    head: Option<String>,
    old_path: Option<String>,
}

impl Sides {
    pub(super) fn of(project: Option<String>, patch: &corral_protocol::detail::PatchPage) -> Sides {
        let head = patch.head.clone();
        let base = patch.base.clone().or_else(|| {
            patch
                .candidate
                .as_ref()
                .filter(|candidate| head.as_deref() == Some(candidate.head.as_str()))
                .map(|candidate| candidate.base.clone())
        });
        Sides {
            project,
            base,
            head,
            old_path: patch.old_path.clone(),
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
        let version = sha.map(|sha| Version::Commit(sha.to_ascii_lowercase()));
        let unrecorded = version.is_none();
        let target = FileTarget::new(
            self.project.as_deref()?,
            version.unwrap_or(Version::Head),
            path,
            Some((first, last)),
        );
        // No commit recorded for this side: say so, and offer the current version explicitly.
        Some(target.asking(unrecorded.then_some(crate::model::files::Ask::Version)))
    }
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
    let sides = Sides::of(shown.task.row.task.project.clone(), patch);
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
