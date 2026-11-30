//! What a file preview shows: the project and version it reads, whether those bytes are live,
//! the lines around the requested ones with those marked, and in words whatever corrald could
//! not show (a missing version or path, a binary or oversized file, lines past the end), each
//! with the one explicit way on it offers. Nothing here falls back to another version unasked.

use corral_protocol::app::VERSIONED_FILES_V1;
use corral_protocol::detail::{
    DetailBody, DetailRef, FILE_SEARCH_LIMIT_MAX, FileUnavailable, SessionFileSearch,
    TextFilePreview, VersionedFileDetail, VersionedFileOperation, VersionedFileTarget,
};

use super::{Ask, FileTarget, Version};
use crate::model::daemon::Feed;

/// The first read a preview needs: the version's resolution while it is unresolved, else the
/// lines around the requested ones at the exact source.
pub fn read(target: &FileTarget) -> DetailRef {
    match (target.version.selection(), read_target(target)) {
        (_, Some(exact)) if target.ask == Some(Ask::Name) => DetailRef::VersionedFile {
            target: exact,
            operation: VersionedFileOperation::Search {
                query: target.name().to_owned(),
                limit: FILE_SEARCH_LIMIT_MAX,
            },
        },
        (_, Some(exact)) => DetailRef::VersionedFile {
            target: exact,
            operation: VersionedFileOperation::Preview,
        },
        (selection, None) => DetailRef::FileVersion {
            project: target.project.clone(),
            selection: selection
                .unwrap_or(corral_protocol::detail::FileVersionSelection::Branch { branch: None }),
        },
    }
}

/// The exact read of a pinned target: the lines around the requested ones at its source, or
/// for a file name to choose by, the files of that name.
pub fn read_target(target: &FileTarget) -> Option<VersionedFileTarget> {
    let named = target.ask == Some(Ask::Name);
    Some(VersionedFileTarget {
        project: target.project.clone(),
        source: target.version.source()?,
        path: if named {
            String::new()
        } else {
            target.path.clone()
        },
        lines: if named { None } else { target.context() },
    })
}

/// Whether the target reads anything before the owner answers: a version the text does not
/// record is not read at all until the owner asks for the current one.
pub fn reads(target: &FileTarget) -> bool {
    !target.unrecorded()
}

/// The exact version an unresolved target resolved to, once corrald has answered.
pub fn resolved(feed: &Feed, target: &FileTarget) -> Option<Version> {
    target.version.selection()?;
    let cache = feed.detail(&read(target))?;
    // Only an answer that came back on the open connection: a disconnect keeps the last body
    // marked stale, which is no resolution of this visit.
    if cache.loading || cache.stale || cache.error.is_some() {
        return None;
    }
    match cache.body()? {
        DetailBody::VersionedFile(VersionedFileDetail::Resolved { project, source })
            if *project == target.project =>
        {
            Some(Version::of(source))
        }
        _ => None,
    }
}

/// One line of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub number: u32,
    pub text: String,
    /// One of the requested lines.
    pub marked: bool,
}

/// What stands in the preview's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Reading,
    /// The file's lines, and a note on what is not among them (the end of the file, a bound).
    Lines {
        lines: Vec<Line>,
        note: Option<String>,
    },
    /// What corrald could not show, in words, and the way on it offers.
    Unavailable {
        words: String,
        offer: Option<Offer>,
    },
    /// The text records no version: in words, and the explicit step to the current one.
    Unrecorded {
        words: String,
        current: FileTarget,
    },
    /// The files of the mentioned name to choose from, and what the search could not say.
    Choose {
        words: String,
        choices: Vec<FileTarget>,
    },
}

/// The one explicit step an unavailable preview offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// The same file and lines at the project's current HEAD.
    Current(FileTarget),
    /// The same version from the file's first line.
    FromStart(FileTarget),
    /// The same read again.
    Retry(DetailRef),
    /// The files of this name at the same version, to choose from.
    Find(FileTarget),
}

impl Offer {
    pub fn label(&self) -> &'static str {
        match self {
            Offer::Current(_) => "Open current version",
            Offer::FromStart(_) => "Show from the first line",
            Offer::Retry(_) => "Try again",
            Offer::Find(_) => "Find files of this name",
        }
    }
}

/// The copied link and whether it may show other bytes later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The address's path, with its leading slash.
    pub path: String,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub target: FileTarget,
    pub project: String,
    /// `8b32c4a`, `live worktree T-12_R1`, `HEAD`.
    pub version: String,
    /// The bytes can change under the preview: a live worktree, or a selection not yet pinned.
    pub live: bool,
    /// What the version means, for a hint or a phone's second line.
    pub version_hint: String,
    pub name: String,
    pub folder: String,
    /// The requested lines as written after the path (`:16-20`).
    pub lines: String,
    pub body: Body,
    /// Copy link: always the exact version once resolved; a live worktree's link stays live.
    pub link: Option<Link>,
    /// Open current version: the same file at the project's HEAD, an explicit step. Offered on
    /// a commit or live worktree; at HEAD already it would show the same.
    pub current: Option<FileTarget>,
    /// Reread the lines: the live worktree's bytes may have changed.
    pub reread: Option<DetailRef>,
    /// The session whose own Files view opens this file of its worktree, for what this preview
    /// does not draw (rendered Markdown, images, a sandboxed HTML page, a large file whole).
    pub classic: Option<crate::model::Id>,
}

pub fn preview(feed: &Feed, target: &FileTarget) -> Preview {
    let version = &target.version;
    // Nothing to link or switch from while the owner is still asked.
    let pinned = version.source().is_some() && target.ask.is_none();
    let current = (pinned && feed.capable(VERSIONED_FILES_V1)).then(|| target.at(Version::Head));
    let version_hint = match version {
        _ if target.unrecorded() => {
            "The text this came from does not record which version it meant.".into()
        }
        Version::Commit(sha) => format!("Commit {sha}: these bytes do not change."),
        Version::Live { session, .. } => {
            format!("{session}'s worktree as it is now: its files may change while the run works.")
        }
        Version::Head => "The project's checkout HEAD, pinned to its commit once read.".into(),
        Version::Branch(name) => format!("Branch {name}, pinned to its tip commit once read."),
        Version::Worktree(session) => {
            format!("{session}'s worktree, pinned to this checkout once read.")
        }
    };
    let read = read(target);
    let unrecorded = target.unrecorded();
    let body = if unrecorded {
        self::unrecorded(target)
    } else {
        body(feed, target, &read)
    };
    let reread =
        (matches!(version, Version::Live { .. }) && target.ask.is_none()).then(|| read.clone());
    Preview {
        project: target.project.clone(),
        version: if unrecorded {
            "version not recorded".into()
        } else {
            version.label()
        },
        live: version.mutable() && !unrecorded,
        version_hint,
        name: target.name().to_owned(),
        folder: target.folder().to_owned(),
        lines: target.line_suffix(),
        body,
        link: pinned.then(|| Link {
            path: format!("/{}", target.path()),
            live: version.mutable(),
        }),
        current,
        reread,
        classic: classic(feed, target),
        target: target.clone(),
    }
}

/// The task run whose worktree `target` reads, while corrald still serves its session Files.
fn classic(feed: &Feed, target: &FileTarget) -> Option<crate::model::Id> {
    if target.ask.is_some() {
        return None;
    }
    classic_of(feed, &target.project, &target.version)
}

/// The task run of `project` whose worktree `version` names, while corrald still serves that
/// session's own Files: the step to it for what the shared views do not draw or cannot read
/// (an older checkout corrald does not pin). A pinned source names the run as corrald does
/// (`T-12/R1`); a run of another project is not offered.
pub fn classic_of(feed: &Feed, project: &str, version: &Version) -> Option<crate::model::Id> {
    let (Version::Live { session, .. } | Version::Worktree(session)) = version else {
        return None;
    };
    let session = run_key(session);
    let origin = super::mention::session_origin(feed, &session)?;
    (feed.capable(corral_protocol::app::SESSION_FILES_V1) && origin.project == project)
        .then(|| crate::model::Id::from(session.as_str()))
}

/// The app's key of the run a worktree source names: corrald pins a worktree under its
/// canonical `T-12/R1`, while the app keys the run's session `T-12_R1`.
pub(crate) fn run_key(session: &str) -> String {
    session.replacen('/', "_", 1)
}

/// A text without a recorded version: what that means, and the one step to read it as it is
/// now, which goes on to ask which file a bare name is.
fn unrecorded(target: &FileTarget) -> Body {
    let named = (target.ask == Some(Ask::VersionThenName)).then_some(Ask::Name);
    Body::Unrecorded {
        words: format!(
            "No version of {} is recorded for {}{}. The current version may differ from the \
             one meant.",
            target.project,
            target.path,
            target.line_suffix()
        ),
        current: target.at(Version::Head).asking(named),
    }
}

/// The files the search found whose name is the mentioned one: the exact path first, then
/// those whose path ends as written, then the rest. Never one picked for the owner.
fn choose(target: &FileTarget, found: &SessionFileSearch) -> Body {
    let name = target.name();
    let tail = format!("/{}", target.path);
    let rank = |path: &str| {
        if path == target.path {
            0
        } else if path.ends_with(&tail) {
            1
        } else {
            2
        }
    };
    let mut paths: Vec<&String> = found
        .paths
        .iter()
        .filter(|path| path.rsplit('/').next() == Some(name))
        .collect();
    paths.sort_by_key(|path| (rank(path), path.len(), path.as_str()));
    paths.dedup();
    let version = target.version.label();
    let bound = if found.truncated {
        " The search reached its bound: files of this name may be missing."
    } else {
        ""
    };
    let words = match paths.len() {
        0 => format!("No file named {name} at {version}.{bound}"),
        1 => format!("One file named {name} at {version}.{bound}"),
        n => format!("{n} files named {name} at {version}: choose one.{bound}"),
    };
    Body::Choose {
        words,
        choices: paths.into_iter().map(|path| target.chosen(path)).collect(),
    }
}

fn body(feed: &Feed, target: &FileTarget, read: &DetailRef) -> Body {
    let body = served(feed, target, read);
    // Kept while it is asked for again too: until a fresh answer comes, the old bytes show.
    let Some(cache) = feed.detail(read).filter(|cache| cache.stale) else {
        return body;
    };
    if !target.version.mutable() {
        return body;
    }
    match body {
        // A selection read before the connection dropped is not resolved for this visit.
        Body::Reading if !cache.loading => Body::Unavailable {
            words: "The connection dropped before this version was resolved.".into(),
            offer: Some(Offer::Retry(read.clone())),
        },
        Body::Lines { lines, note } => {
            let stale = "Read before the connection dropped: the worktree may have changed since.";
            Body::Lines {
                lines,
                note: Some(note.map_or_else(|| stale.to_owned(), |note| format!("{stale} {note}"))),
            }
        }
        body => body,
    }
}

fn served(feed: &Feed, target: &FileTarget, read: &DetailRef) -> Body {
    if !feed.capable(VERSIONED_FILES_V1) {
        return Body::Unavailable {
            words: "This corrald cannot open project files by version (files.versioned.v1 is \
                    not offered)."
                .into(),
            offer: None,
        };
    }
    let Some(cache) = feed.detail(read) else {
        return Body::Reading;
    };
    // Moving bytes whose latest read failed are not shown as if current.
    if target.version.mutable()
        && !cache.loading
        && let Some(error) = &cache.error
    {
        return Body::Unavailable {
            words: format!("The file could not be read: {}.", error.message),
            offer: Some(Offer::Retry(read.clone())),
        };
    }
    match cache.body() {
        Some(DetailBody::VersionedFile(VersionedFileDetail::Preview { preview, .. })) => {
            lines(target, preview)
        }
        Some(DetailBody::VersionedFile(VersionedFileDetail::Search { matches, .. })) => {
            choose(target, matches)
        }
        Some(DetailBody::VersionedFile(VersionedFileDetail::Unavailable { reason })) => {
            unavailable(target, *reason, read)
        }
        // Pinned by the page once read; until then the lines are not asked for.
        Some(DetailBody::VersionedFile(VersionedFileDetail::Resolved { .. })) => Body::Reading,
        Some(_) => Body::Unavailable {
            words: "corrald did not serve a file preview.".into(),
            offer: Some(Offer::Retry(read.clone())),
        },
        None => match &cache.error {
            Some(error) if !cache.loading => Body::Unavailable {
                words: format!("The file could not be read: {}.", error.message),
                offer: Some(Offer::Retry(read.clone())),
            },
            _ => Body::Reading,
        },
    }
}

fn lines(target: &FileTarget, preview: &TextFilePreview) -> Body {
    let Some(range) = preview.lines else {
        return Body::Lines {
            lines: Vec::new(),
            note: Some("The file is empty.".into()),
        };
    };
    let marked = |number: u32| {
        target
            .lines
            .is_some_and(|(start, end)| (start..=end).contains(&number))
    };
    let lines: Vec<Line> = preview
        .text
        .split_inclusive('\n')
        .zip(range.start..)
        .map(|(text, number)| Line {
            number,
            text: text.trim_end_matches(['\n', '\r']).to_owned(),
            marked: marked(number),
        })
        .collect();
    let last = range.end;
    let total = preview.total_lines;
    let note = match target.lines {
        Some((start, end)) if start > total => Some(format!(
            "Lines {start}–{end} are past the end of this file at {}: it has {total} lines.",
            target.version.label()
        )),
        Some((start, _)) if last < start => Some(format!(
            "Line {start} is past the preview's size bound: the lines before it fill it."
        )),
        Some((_, end)) if last < end.min(total) => Some(format!(
            "Lines {}–{} are past the preview's size bound.",
            last + 1,
            end.min(total)
        )),
        Some((_, end)) if end > total => Some(format!(
            "The file ends at line {total}: lines {}–{end} do not exist in this version.",
            total + 1
        )),
        None if last < total => Some(format!("Showing lines 1–{last} of {total}.")),
        _ => None,
    };
    Body::Lines { lines, note }
}

fn unavailable(target: &FileTarget, reason: FileUnavailable, read: &DetailRef) -> Body {
    let version = target.version.label();
    let path = &target.path;
    let current = || Some(Offer::Current(target.at(Version::Head)));
    let (words, offer) = match reason {
        FileUnavailable::MissingVersion => (
            match &target.version {
                Version::Live { session, .. } | Version::Worktree(session) => format!(
                    "{session}'s worktree is gone or was replaced. Corral shows no other version \
                     in its place."
                ),
                _ => format!("Version {version} is not in this project."),
            },
            current(),
        ),
        FileUnavailable::VersionBusy => (
            "The worktree is changing hands between runs. Try this exact version again.".into(),
            Some(Offer::Retry(read.clone())),
        ),
        // A file of that name elsewhere is found only when asked, never opened in its place.
        FileUnavailable::MissingPath if target.ask.is_none() => (
            format!("{path} does not exist at {version}."),
            Some(Offer::Find(target.asking(Some(Ask::Name)))),
        ),
        FileUnavailable::MissingPath => (format!("{path} does not exist at {version}."), current()),
        FileUnavailable::UnsupportedPreview => (
            "This is a binary or non-UTF-8 file: there is no text preview.".into(),
            None,
        ),
        FileUnavailable::AccessRefused => (
            "corrald refused to read this path: it is outside the project or not readable here."
                .into(),
            None,
        ),
        FileUnavailable::TooLarge => (
            "The file is too large to preview (over 1 MiB, or a line too long to show).".into(),
            None,
        ),
        FileUnavailable::RangeOutsideFile => (
            format!(
                "Lines{} are outside this file at {version}.",
                target.line_suffix().replacen(':', " ", 1)
            ),
            Some(Offer::FromStart(target.from_start())),
        ),
        FileUnavailable::ReadFailed | FileUnavailable::Other => (
            "corrald could not read this file now.".into(),
            Some(Offer::Retry(read.clone())),
        ),
    };
    Body::Unavailable { words, offer }
}
