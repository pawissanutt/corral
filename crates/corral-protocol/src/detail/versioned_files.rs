//! A read-only project file navigation. Resolve moving selections before opening or sharing a target.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{SessionFileSearch, SessionFiles};

pub const FILE_PATH_MAX_BYTES: usize = 1024;
pub const FILE_SEARCH_QUERY_MAX_BYTES: usize = 128;
pub const FILE_SEARCH_LIMIT_MAX: u16 = 32;
pub const FILE_PREVIEW_LINES_MAX: u32 = 200;
pub const FILE_PREVIEW_FILE_MAX_BYTES: usize = 1024 * 1024;
pub const FILE_PREVIEW_TEXT_MAX_BYTES: usize = 8 * 1024;

/// Resolve once per navigation; subsequent selectors carry the returned source, not this selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileVersionSelection {
    Branch {
        /// A literal local branch name, or the configured project's checkout HEAD when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    Worktree {
        /// An exact task/run with a registered dedicated checkout. Ad hoc Build sessions
        /// and floating session aliases are not versioned sources.
        session: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileSource {
    Commit {
        /// A full immutable Git commit ID in this configured project. Never a branch or tag.
        sha: String,
    },
    Worktree {
        session: String,
        /// Opaque checkout lifetime identity returned by resolution. The file bytes remain live.
        identity: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VersionedFileTarget {
    pub project: String,
    pub source: FileSource,
    /// Normalized repository-relative UTF-8 path, with `/` separators. Empty only for root.
    pub path: String,
    /// Preview only. Defaults to the first `FILE_PREVIEW_LINES_MAX` lines when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<FileLineRange>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileLineRange {
    /// One-based inclusive line number.
    pub start: u32,
    /// Inclusive last line, at most `FILE_PREVIEW_LINES_MAX` lines after counting the start.
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VersionedFileOperation {
    List,
    Search {
        /// Case-insensitive filename/path query. Search requires an empty target path and is
        /// bounded, not exhaustive; live search uses the worktree's ignore-aware fuzzy matcher.
        query: String,
        #[schemars(range(min = 1, max = FILE_SEARCH_LIMIT_MAX))]
        limit: u16,
    },
    Preview,
}

/// Machine-readable, sanitized outcome; an unavailable detail never echoes a target or host path.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileUnavailable {
    MissingVersion,
    /// The task checkout may be changing run ownership. Retry this exact source, not HEAD.
    VersionBusy,
    MissingPath,
    UnsupportedPreview,
    AccessRefused,
    TooLarge,
    RangeOutsideFile,
    ReadFailed,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VersionedFileDetail {
    Resolved {
        project: String,
        source: FileSource,
    },
    Directory {
        target: VersionedFileTarget,
        listing: SessionFiles,
    },
    Search {
        target: VersionedFileTarget,
        matches: SessionFileSearch,
    },
    Preview {
        target: VersionedFileTarget,
        preview: TextFilePreview,
    },
    Unavailable {
        reason: FileUnavailable,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TextFilePreview {
    /// Exact UTF-8 bytes of the returned whole lines, including their original line endings.
    /// This is inert source, never an HTML response. NUL-containing or non-UTF-8 files are unsupported.
    pub text: String,
    /// Actual returned lines; absent for an empty file opened without an explicit range.
    pub lines: Option<FileLineRange>,
    pub total_lines: u32,
}
