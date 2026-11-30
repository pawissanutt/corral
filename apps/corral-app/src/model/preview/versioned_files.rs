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

/// `site`'s HEAD: another project whose tree differs from `corral`'s.
pub const SITE_HEAD: &str = "5e1d7c0b9a8f6e4d3c2b1a0f9e8d7c6b5a4f3e2d";

/// Every file at a source, for listings and searches.
fn paths(project: &str, source: &FileSource) -> Vec<&'static str> {
    if project != PROJECT {
        return vec!["README.md", "pages/index.md"];
    }
    let mut paths = vec![
        "README.md",
        "assets/logo.png",
        "data/events.json",
        "src/lib.rs",
        "src/artifacts/mod.rs",
        TITLE,
        LEGACY_TITLE,
    ];
    if matches!(source, FileSource::Worktree { .. }) {
        paths.push("NOTES.md");
    }
    paths
}

fn file(project: &str, source: &FileSource, path: &str) -> Option<Sample> {
    if project != PROJECT {
        return match path {
            "README.md" => Some(Sample::Text("# site\n\nThe project's website.\n")),
            "pages/index.md" => Some(Sample::Text("# Welcome\n")),
            _ => None,
        };
    }
    let live = matches!(source, FileSource::Worktree { .. });
    match path {
        "src/lib.rs" => Some(Sample::Text("pub mod artifacts;\n")),
        "src/artifacts/mod.rs" => Some(Sample::Text("pub mod title;\n")),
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
            operation,
        } => read(file, operation),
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
        FileVersionSelection::Branch { branch: None } if project != PROJECT => FileSource::Commit {
            sha: SITE_HEAD.into(),
        },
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

fn read(target: &VersionedFileTarget, operation: &VersionedFileOperation) -> VersionedFileDetail {
    let corral = target.project == PROJECT;
    let known = match &target.source {
        FileSource::Commit { sha } if corral => sha == LINKED || sha == HEAD,
        FileSource::Commit { sha } => sha == SITE_HEAD,
        FileSource::Worktree { session, identity } => {
            corral && *identity == format!("preview-{session}")
        }
    };
    if !known {
        return unavailable(FileUnavailable::MissingVersion);
    }
    let all = paths(&target.project, &target.source);
    match operation {
        VersionedFileOperation::List => return list(target, &all),
        VersionedFileOperation::Search { query, limit } => {
            let query = query.to_lowercase();
            let found: Vec<String> = all
                .iter()
                .filter(|path| path.to_lowercase().contains(&query))
                .map(|path| (*path).to_owned())
                .collect();
            let limit = usize::from(*limit);
            return VersionedFileDetail::Search {
                target: target.clone(),
                matches: SessionFileSearch {
                    truncated: found.len() > limit,
                    paths: found.into_iter().take(limit).collect(),
                },
            };
        }
        VersionedFileOperation::Preview => {}
    }
    match file(&target.project, &target.source, &target.path) {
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

/// A folder's entries, as corrald lists them: names only, each once.
fn list(target: &VersionedFileTarget, all: &[&str]) -> VersionedFileDetail {
    let prefix = if target.path.is_empty() {
        String::new()
    } else {
        format!("{}/", target.path)
    };
    let mut entries: Vec<SessionFileEntry> = Vec::new();
    for path in all {
        let Some(rest) = path.strip_prefix(&prefix) else {
            continue;
        };
        let (name, directory) = rest
            .split_once('/')
            .map_or((rest, false), |(name, _)| (name, true));
        if !entries.iter().any(|entry| entry.name == name) {
            entries.push(SessionFileEntry {
                name: name.to_owned(),
                directory,
            });
        }
    }
    if entries.is_empty() && !target.path.is_empty() {
        return unavailable(FileUnavailable::MissingPath);
    }
    VersionedFileDetail::Directory {
        target: target.clone(),
        listing: SessionFiles {
            entries,
            truncated: false,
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
