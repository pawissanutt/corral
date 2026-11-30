//! The sample's project files at exact versions: two commits of `corral` where the same line
//! differs (HEAD has moved past the one T-10's review comment links), a run's live worktree
//! with an uncommitted change, and a binary and an oversized file. Answered as corrald answers,
//! unavailable reasons included.

use corral_protocol::detail::*;

use super::put;
use crate::model::daemon::Feed;

/// The commit T-10's review comment links, before HEAD moved.
pub const LINKED: &str = "3f9d2e17c5a04b8e9d61f0a2b7c4e5d6a8b9c0d1";
/// The project's HEAD now.
pub const HEAD: &str = "8b32c4a9e1d7f6b5a4c3d2e1f0a9b8c7d6e5f4a3";
pub const PROJECT: &str = "corral";
pub const TITLE: &str = "src/artifacts/title.rs";
/// A second file of the same name, so a bare `title.rs` is ambiguous.
pub const LEGACY_TITLE: &str = "crates/legacy/src/artifacts/title.rs";
/// Every path the sample holds at some version, which a search walks.
const PATHS: [&str; 6] = [
    TITLE,
    LEGACY_TITLE,
    "README.md",
    "NOTES.md",
    "assets/logo.png",
    "data/events.json",
];

const TITLE_LINKED: &str = "//! An artifact's shown title.

use crate::artifact::Artifact;

/// What the finder and the library name an artifact by.
///
/// The recorded title when it says anything; otherwise the attached file's name, so a row is
/// never blank.
pub fn shown(artifact: &Artifact) -> String {
    let filename = artifact
        .path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let title = artifact.title();
    if title.is_empty() {
        return filename;
    }
    title
}
";

const TITLE_HEAD: &str = "//! An artifact's shown title.

use crate::artifact::Artifact;

/// What the finder and the library name an artifact by.
///
/// The recorded title when it says anything; otherwise the attached file's name, so a row is
/// never blank.
pub fn shown(artifact: &Artifact) -> String {
    let filename = artifact
        .path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let title = artifact.title().trim().to_owned();
    if title.is_empty() {
        return format!(\"{filename} (untitled)\");
    }
    title
}
";

const TITLE_LIVE: &str = "//! An artifact's shown title.

use crate::artifact::Artifact;

/// What the finder and the library name an artifact by.
pub fn shown(artifact: &Artifact) -> String {
    // Work in progress: the run is still editing this file.
    artifact.title().trim().to_owned()
}
";

enum Sample {
    Text(&'static str),
    Binary,
    Large,
}

fn file(source: &FileSource, path: &str) -> Option<Sample> {
    let live = matches!(source, FileSource::Worktree { .. });
    match path {
        TITLE => Some(Sample::Text(match source {
            FileSource::Commit { sha } if sha == LINKED => TITLE_LINKED,
            FileSource::Commit { .. } => TITLE_HEAD,
            FileSource::Worktree { .. } => TITLE_LIVE,
        })),
        LEGACY_TITLE => Some(Sample::Text(
            "//! The old title helper, kept for the archive importer.\n\npub fn title() {}\n",
        )),
        "README.md" => Some(Sample::Text(
            "# corral\n\nA control plane for agentic coding.\n",
        )),
        "NOTES.md" if live => Some(Sample::Text("Untracked notes from the run.\n")),
        "assets/logo.png" => Some(Sample::Binary),
        "data/events.json" => Some(Sample::Large),
        _ => None,
    }
}

/// Serves `target` when it is a versioned file read.
pub(super) fn serve(feed: &mut Feed, target: &DetailRef) -> Option<Result<(), String>> {
    let body = match target {
        DetailRef::FileVersion { project, selection } => resolve(feed, project, selection),
        DetailRef::VersionedFile {
            target: file,
            operation: VersionedFileOperation::Search { query, limit },
        } => search(file, query, *limit),
        DetailRef::VersionedFile { target: file, .. } => read(file),
        _ => return None,
    };
    put(feed, target.clone(), DetailBody::VersionedFile(body));
    Some(Ok(()))
}

fn unavailable(reason: FileUnavailable) -> VersionedFileDetail {
    VersionedFileDetail::Unavailable { reason }
}

fn resolve(feed: &Feed, project: &str, selection: &FileVersionSelection) -> VersionedFileDetail {
    if !feed.projects.contains_key(project) {
        return unavailable(FileUnavailable::AccessRefused);
    }
    let source = match selection {
        FileVersionSelection::Branch { branch: None } => FileSource::Commit { sha: HEAD.into() },
        FileVersionSelection::Branch { branch: Some(name) } if name == "main" => {
            FileSource::Commit { sha: HEAD.into() }
        }
        FileVersionSelection::Worktree { session }
            if feed.agents.contains_key(session.as_str()) =>
        {
            FileSource::Worktree {
                session: session.clone(),
                identity: format!("preview-{session}"),
            }
        }
        FileVersionSelection::Branch { .. } | FileVersionSelection::Worktree { .. } => {
            return unavailable(FileUnavailable::MissingVersion);
        }
    };
    VersionedFileDetail::Resolved {
        project: project.to_owned(),
        source,
    }
}

/// The paths at the source whose path holds `query`, case aside, as corrald's bounded search.
fn search(target: &VersionedFileTarget, query: &str, limit: u16) -> VersionedFileDetail {
    if target.project != PROJECT {
        return unavailable(FileUnavailable::MissingPath);
    }
    let query = query.to_lowercase();
    let mut paths: Vec<String> = PATHS
        .iter()
        .filter(|path| file(&target.source, path).is_some())
        .filter(|path| path.to_lowercase().contains(&query))
        .map(|path| (*path).to_owned())
        .collect();
    let truncated = paths.len() > usize::from(limit);
    paths.truncate(usize::from(limit));
    VersionedFileDetail::Search {
        target: target.clone(),
        matches: SessionFileSearch { paths, truncated },
    }
}

fn read(target: &VersionedFileTarget) -> VersionedFileDetail {
    if target.project != PROJECT {
        return unavailable(FileUnavailable::MissingPath);
    }
    let known = match &target.source {
        FileSource::Commit { sha } => sha == LINKED || sha == HEAD,
        FileSource::Worktree { session, identity } => *identity == format!("preview-{session}"),
    };
    if !known {
        return unavailable(FileUnavailable::MissingVersion);
    }
    match file(&target.source, &target.path) {
        None => unavailable(FileUnavailable::MissingPath),
        Some(Sample::Binary) => unavailable(FileUnavailable::UnsupportedPreview),
        Some(Sample::Large) => unavailable(FileUnavailable::TooLarge),
        Some(Sample::Text(text)) => match lines(text, target.lines) {
            Ok(preview) => VersionedFileDetail::Preview {
                target: target.clone(),
                preview,
            },
            Err(reason) => unavailable(reason),
        },
    }
}

/// The requested whole lines, as corrald cuts them: the end clamped to the file, a start past
/// it refused.
fn lines(text: &str, requested: Option<FileLineRange>) -> Result<TextFilePreview, FileUnavailable> {
    let all: Vec<&str> = text.split_inclusive('\n').collect();
    let total_lines = all.len() as u32;
    let FileLineRange { start, end } = requested.unwrap_or(FileLineRange {
        start: 1,
        end: FILE_PREVIEW_LINES_MAX,
    });
    if start == 0 || start > total_lines {
        return Err(FileUnavailable::RangeOutsideFile);
    }
    let end = end.min(total_lines);
    Ok(TextFilePreview {
        text: all[(start - 1) as usize..end as usize].concat(),
        lines: Some(FileLineRange { start, end }),
        total_lines,
    })
}
