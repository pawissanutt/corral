//! Insight › Files: one project's tree at one exact version, reachable without a session. The
//! version starts as a selection (the checkout's HEAD or a local branch) that corrald resolves
//! once and the page then pins to, so every listing and search after it reads the same commit
//! (or the same live worktree checkout) the label names. Every read is keyed by its project,
//! source and path, and a served listing counts only when its own target is the one asked for:
//! another project's or another version's rows never show here, however late they arrive.
//! Its address is `insight/files/<project>/<version>[/<folder>][?file=<path>]`.

use std::collections::BTreeSet;

use corral_protocol::app::VERSIONED_FILES_V1;
use corral_protocol::detail::{
    DetailBody, DetailRef, FILE_SEARCH_LIMIT_MAX, FILE_SEARCH_QUERY_MAX_BYTES, FileUnavailable,
    SessionFileSearch, SessionFiles, VersionedFileDetail, VersionedFileOperation,
    VersionedFileTarget,
};

use super::{FileTarget, Version, valid_segment};
use crate::model::address::{escape_part, unescape};
use crate::model::daemon::Feed;

pub const TITLE: &str = "Files";
/// The search field's test id: Open file brings the keyboard to it.
pub const SEARCH_FIELD: &str = "field-files-search";
pub const SEARCH_LABEL: &str = "Find a file by name or path";
pub const ASK_HEADING: &str = "Pick a project";
pub const ASK_WORDS: &str = "Files browses one project's tree at one version. Choose a project.";
pub const LOADING: &str = "Reading the folder from corrald…";
pub const RESOLVING: &str = "Resolving the version…";
pub const EMPTY_FOLDER: &str = "This folder is empty at this version.";
pub const HINT: &str = "Select a file to preview it beside the tree.";
pub const ROOT: &str = "root";
/// The local branches offered as versions besides HEAD.
const BRANCHES: usize = 6;

/// The page's own state: the project and exact version it browses, the folder in view with
/// those unfolded under it, the search typed and the file selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub project: Option<String>,
    pub version: Version,
    /// Repository-relative, `/`-separated; empty at the root.
    pub folder: String,
    pub expanded: BTreeSet<String>,
    pub search: String,
    pub selected: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            project: None,
            version: Version::Head,
            folder: String::new(),
            expanded: BTreeSet::new(),
            search: String::new(),
            selected: None,
        }
    }
}

/// Where the page stands, as its address names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub project: String,
    pub version: Version,
    pub folder: String,
    pub selected: Option<String>,
}

impl At {
    /// A file's folder at the file's exact version, the file selected.
    pub fn of_file(target: &FileTarget) -> At {
        At {
            project: target.project.clone(),
            version: target.version.clone(),
            folder: target.folder().to_owned(),
            selected: Some(target.path.clone()),
        }
    }

    /// The address's path, without a leading slash.
    pub fn path(&self) -> String {
        let mut path = format!(
            "insight/files/{}/{}",
            escape_part(&self.project),
            self.version.segments()
        );
        for part in self.folder.split('/').filter(|part| !part.is_empty()) {
            path.push('/');
            path.push_str(&escape_part(part));
        }
        if let Some(file) = &self.selected {
            path.push_str("?file=");
            path.push_str(&escape_part(file));
        }
        path
    }

    /// What follows `insight/files/` in an address.
    pub fn parse(rest: &str, query: &str) -> Option<At> {
        let (project, rest) = rest.split_once('/')?;
        let project = unescape(project).filter(|project| !project.is_empty())?;
        // The version's segments each end in a slash; a folderless address ends with them.
        let rest = format!("{}/", rest.trim_end_matches('/'));
        let (version, rest) = Version::parse(&rest)?;
        let folder = rest
            .trim_end_matches('/')
            .split('/')
            .filter(|part| !part.is_empty())
            .map(|part| unescape(part).filter(|part| valid_segment(part)))
            .collect::<Option<Vec<_>>>()?
            .join("/");
        let selected = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("file="))
            .and_then(unescape)
            .filter(|path| path.split('/').all(valid_segment));
        Some(At {
            project,
            version,
            folder,
            selected,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// The project browsed; another one forgets the version, folder, search and selection.
    Follow(String),
    /// Stand where an address or Show in folder names, nothing unfolded or searched.
    At(At),
    /// Read another version of the same project; the folder stays, its unfolded folders go.
    Version(Version),
    /// The selection `from` resolved to `to`, while the page still browses that selection of
    /// that project.
    Pin {
        project: String,
        from: Version,
        to: Version,
    },
    /// Show a folder's contents (empty: the root).
    Open(String),
    /// Unfold or fold a folder in place under the repository root.
    Toggle(String),
    /// Collapse every expanded folder back to the repository root.
    CollapseAll,
    Search(String),
    Select(Option<String>),
}

/// Inserts every non-empty ancestor prefix of `folder` into `expanded`.
fn expand_ancestors(expanded: &mut BTreeSet<String>, folder: &str) {
    let mut at = String::new();
    for part in folder.split('/').filter(|part| !part.is_empty()) {
        if !at.is_empty() {
            at.push('/');
        }
        at.push_str(part);
        expanded.insert(at.clone());
    }
}

impl State {
    pub fn at(at: At) -> State {
        let mut state = State::default();
        state.act(Action::At(at));
        state
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Follow(project) => {
                if self.project.as_deref() != Some(project.as_str()) {
                    *self = State {
                        project: Some(project),
                        ..State::default()
                    };
                }
            }
            Action::At(at) => {
                let mut expanded = BTreeSet::new();
                expand_ancestors(&mut expanded, &at.folder);
                if let Some((parent, _)) = at.selected.as_deref().and_then(|p| p.rsplit_once('/')) {
                    expand_ancestors(&mut expanded, parent);
                }
                *self = State {
                    project: Some(at.project),
                    version: at.version,
                    folder: at.folder,
                    expanded,
                    selected: at.selected,
                    ..State::default()
                };
            }
            Action::Version(version) => {
                if self.version != version {
                    self.version = version;
                    self.expanded.clear();
                }
            }
            Action::Pin { project, from, to } => {
                if self.project.as_deref() == Some(project.as_str()) && self.version == from {
                    self.version = to;
                }
            }
            Action::Open(folder) => {
                let folder = folder.trim_matches('/').to_owned();
                self.folder = folder.clone();
                self.search.clear();
                if folder.is_empty() {
                    self.expanded.clear();
                } else {
                    expand_ancestors(&mut self.expanded, &folder);
                }
            }
            Action::Toggle(folder) => {
                let folder = folder.trim_matches('/').to_owned();
                if folder.is_empty() {
                    return;
                }
                if self.expanded.remove(&folder) {
                    if self.folder == folder || under(&folder, &self.folder) {
                        self.folder = folder
                            .rsplit_once('/')
                            .map_or_else(String::new, |(parent, _)| parent.to_owned());
                    }
                } else {
                    expand_ancestors(&mut self.expanded, &folder);
                    self.folder = folder;
                }
            }
            Action::CollapseAll => {
                self.expanded.clear();
                self.folder.clear();
            }
            Action::Search(words) => self.search = words,
            Action::Select(path) => {
                self.selected = path.clone();
                if let Some(path) = path {
                    if let Some((parent, _)) = path.rsplit_once('/') {
                        expand_ancestors(&mut self.expanded, parent);
                        self.folder = parent.to_owned();
                    } else {
                        self.folder.clear();
                    }
                }
            }
        }
    }

    /// Where the page stands, for its address.
    pub fn place(&self) -> Option<At> {
        Some(At {
            project: self.project.clone()?,
            version: self.version.clone(),
            folder: self.folder.clone(),
            selected: self.selected.clone(),
        })
    }

    /// The file a row opens, at the page's exact version.
    pub fn target(&self, path: &str) -> Option<FileTarget> {
        self.version.source()?;
        Some(FileTarget::new(
            self.project.as_deref()?,
            self.version.clone(),
            path,
            None,
        ))
    }

    /// The search as corrald takes it: trimmed, without controls, within its byte bound.
    pub fn query(&self) -> Option<String> {
        let mut query: String = self
            .search
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if query.is_empty() {
            return None;
        }
        let end = query.floor_char_boundary(FILE_SEARCH_QUERY_MAX_BYTES);
        query.truncate(end);
        Some(query)
    }
}

/// The resolution of the page's selection, while it has one to resolve.
pub fn resolve_read(state: &State) -> Option<DetailRef> {
    Some(DetailRef::FileVersion {
        project: state.project.clone()?,
        selection: state.version.selection()?,
    })
}

fn exact(state: &State, path: &str) -> Option<VersionedFileTarget> {
    Some(VersionedFileTarget {
        project: state.project.clone()?,
        source: state.version.source()?,
        path: path.to_owned(),
        lines: None,
    })
}

/// One folder's listing at the page's exact version.
pub fn list_read(state: &State, folder: &str) -> Option<DetailRef> {
    Some(DetailRef::VersionedFile {
        target: exact(state, folder)?,
        operation: VersionedFileOperation::List,
    })
}

/// The bounded search for what is typed, at the page's exact version.
pub fn search_read(state: &State) -> Option<DetailRef> {
    Some(DetailRef::VersionedFile {
        target: exact(state, "")?,
        operation: VersionedFileOperation::Search {
            query: state.query()?,
            limit: FILE_SEARCH_LIMIT_MAX,
        },
    })
}

/// Every read the page shows now: the resolution while unpinned, else the search or the
/// repository root with each unfolded folder under it.
pub fn reads(state: &State) -> Vec<DetailRef> {
    if let Some(resolve) = resolve_read(state) {
        return vec![resolve];
    }
    if let Some(search) = search_read(state) {
        return vec![search];
    }
    let mut reads: Vec<DetailRef> = list_read(state, "").into_iter().collect();
    reads.extend(
        state
            .expanded
            .iter()
            .filter(|folder| shown(state, folder))
            .take(UNFOLDED)
            .filter_map(|folder| list_read(state, folder)),
    );
    reads
}

/// The unfolded folders whose listings a tree reads at once, besides the repository root.
const UNFOLDED: usize = 64;

/// Whether an unfolded folder's entries show: every ancestor folder back to root is unfolded.
fn shown(state: &State, path: &str) -> bool {
    let mut at = path;
    while let Some((parent, _)) = at.rsplit_once('/') {
        if !state.expanded.contains(parent) {
            return false;
        }
        at = parent;
    }
    !path.is_empty()
}

fn under(folder: &str, path: &str) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|r| r.starts_with('/'))
}

/// The exact version the page's selection resolved to, once corrald answered on the open
/// connection for this project.
pub fn resolved(feed: &Feed, state: &State) -> Option<Version> {
    let cache = feed.detail(&resolve_read(state)?)?;
    if cache.loading || cache.stale || cache.error.is_some() {
        return None;
    }
    match cache.body()? {
        DetailBody::VersionedFile(VersionedFileDetail::Resolved { project, source })
            if state.project.as_deref() == Some(project.as_str()) =>
        {
            Some(Version::of(source))
        }
        _ => None,
    }
}

/// How a read stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Ready,
    Loading,
    /// What corrald could not do, in words, and the read to try again.
    Unavailable(String, Option<DetailRef>),
}

/// Whether a tree row is an actual entry or an inline folder status placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    Entry,
    Loading,
    Empty,
    Note(String),
}

/// One row of the tree or of what the search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub name: String,
    /// The folder it is in, shown beside a search match.
    pub folder: String,
    pub depth: usize,
    pub directory: bool,
    pub expanded: bool,
    pub selected: bool,
    pub kind: RowKind,
}

/// A step of the breadcrumbs: the folder it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub folder: String,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub project: Option<String>,
    pub projects: Vec<String>,
    /// `8b32c4a`, `live worktree T-12_R1`, or the selection still resolving.
    pub version: String,
    pub live: bool,
    /// The version is a selection corrald has not resolved yet.
    pub resolving: bool,
    pub version_hint: String,
    /// The versions offered: HEAD and the newest local branches.
    pub versions: Vec<(String, Version)>,
    pub crumbs: Vec<Crumb>,
    pub searching: bool,
    pub expanded_count: usize,
    pub rows: Vec<Row>,
    pub status: Status,
    /// What the rows may leave out (a bound reached), or that a folder is empty.
    pub note: Option<String>,
}

pub fn page(state: &State, feed: &Feed) -> Page {
    let projects = crate::model::projects::known_projects(feed)
        .into_iter()
        .map(|id| id.to_string())
        .collect();
    let version = &state.version;
    let mut versions = vec![("HEAD".to_owned(), Version::Head)];
    versions.extend(
        crate::model::projects::branches(feed, state.project.as_deref())
            .into_iter()
            .take(BRANCHES)
            .map(|name| (name.clone(), Version::Branch(name))),
    );
    let mut page = Page {
        project: state.project.clone(),
        projects,
        version: version.label(),
        live: matches!(version, Version::Live { .. } | Version::Worktree(_)),
        resolving: version.selection().is_some(),
        version_hint: hint(version),
        versions,
        crumbs: crumbs(state),
        searching: state.query().is_some(),
        expanded_count: state.expanded.len(),
        rows: Vec::new(),
        status: Status::Loading,
        note: None,
    };
    if state.project.is_none() {
        page.status = Status::Ready;
        return page;
    }
    if !feed.capable(VERSIONED_FILES_V1) {
        page.status = Status::Unavailable(
            "This corrald cannot browse project files (files.versioned.v1 is not offered).".into(),
            None,
        );
        return page;
    }
    if let Some(read) = resolve_read(state) {
        page.status = match feed.detail(&read) {
            Some(cache) if !cache.loading => match (cache.body(), &cache.error) {
                (
                    Some(DetailBody::VersionedFile(VersionedFileDetail::Unavailable { reason })),
                    _,
                ) => Status::Unavailable(words(*reason, version), Some(read.clone())),
                (_, Some(error)) => Status::Unavailable(
                    format!("The version could not be resolved: {}.", error.message),
                    Some(read.clone()),
                ),
                _ => Status::Loading,
            },
            _ => Status::Loading,
        };
        return page;
    }
    if let Some(read) = search_read(state) {
        match served(feed, &read, state, "") {
            Served::Found(Found::Search(found)) => {
                page.rows = found
                    .paths
                    .iter()
                    .map(|path| {
                        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                        Row {
                            path: path.clone(),
                            name: name.to_owned(),
                            folder: folder.to_owned(),
                            depth: 0,
                            directory: false,
                            expanded: false,
                            selected: state.selected.as_deref() == Some(path.as_str()),
                            kind: RowKind::Entry,
                        }
                    })
                    .collect();
                page.note = if found.truncated {
                    Some("More files may match: type more of the name or path to narrow it.".into())
                } else if found.paths.is_empty() {
                    Some(format!("No file matches “{}”.", state.search.trim()))
                } else {
                    None
                };
                page.status = Status::Ready;
            }
            Served::Found(Found::Listing(_)) | Served::Loading => {}
            Served::Unavailable(words) => page.status = Status::Unavailable(words, Some(read)),
        }
        return page;
    }
    let Some(read) = list_read(state, "") else {
        return page;
    };
    let stale = feed.detail(&read).is_some_and(|cache| cache.stale);
    match served(feed, &read, state, "") {
        Served::Found(Found::Listing(listing)) => {
            let mut truncated = listing.truncated;
            tree(feed, state, listing, "", 0, &mut page.rows, &mut truncated);
            page.note = if truncated {
                Some("This folder has more entries than one read lists.".into())
            } else if listing.entries.is_empty() {
                Some(EMPTY_FOLDER.into())
            } else {
                None
            };
            page.status = Status::Ready;
        }
        Served::Found(Found::Search(_)) | Served::Loading => {}
        Served::Unavailable(words) => page.status = Status::Unavailable(words, Some(read)),
    }
    // A live worktree's listing kept across a disconnect is not shown as current.
    if page.live && stale && !page.rows.is_empty() {
        let words = "Read before the connection dropped: the worktree may have changed since.";
        page.note = Some(
            page.note
                .map_or_else(|| words.to_owned(), |n| format!("{words} {n}")),
        );
    }
    page
}

/// A folder's entries, folders first, each unfolded folder's own under it once read.
fn tree(
    feed: &Feed,
    state: &State,
    listing: &SessionFiles,
    parent: &str,
    depth: usize,
    rows: &mut Vec<Row>,
    truncated: &mut bool,
) {
    let mut entries: Vec<_> = listing.entries.iter().collect();
    entries.sort_by(|a, b| b.directory.cmp(&a.directory).then(a.name.cmp(&b.name)));
    let parent = parent.to_owned();
    for entry in entries {
        let path = if parent.is_empty() {
            entry.name.clone()
        } else {
            format!("{parent}/{}", entry.name)
        };
        let expanded = entry.directory && state.expanded.contains(&path);
        rows.push(Row {
            path: path.clone(),
            name: entry.name.clone(),
            folder: parent.clone(),
            depth,
            directory: entry.directory,
            expanded,
            selected: state.selected.as_deref() == Some(path.as_str()),
            kind: RowKind::Entry,
        });
        if !expanded {
            continue;
        }
        let Some(read) = list_read(state, &path) else {
            continue;
        };
        match served(feed, &read, state, &path) {
            Served::Found(Found::Listing(inner)) => {
                *truncated |= inner.truncated;
                if inner.entries.is_empty() {
                    rows.push(placeholder_row(&path, "(empty)", depth + 1, RowKind::Empty));
                } else {
                    tree(feed, state, inner, &path, depth + 1, rows, truncated);
                }
            }
            Served::Found(Found::Search(_)) | Served::Loading => {
                rows.push(placeholder_row(
                    &path,
                    "Loading…",
                    depth + 1,
                    RowKind::Loading,
                ));
            }
            Served::Unavailable(words) => {
                rows.push(placeholder_row(
                    &path,
                    &words,
                    depth + 1,
                    RowKind::Note(words.clone()),
                ));
            }
        }
    }
}

fn placeholder_row(parent: &str, label: &str, depth: usize, kind: RowKind) -> Row {
    let suffix = match &kind {
        RowKind::Loading => "__loading",
        RowKind::Empty => "__empty",
        RowKind::Note(_) => "__note",
        RowKind::Entry => "__entry",
    };
    Row {
        path: format!("{parent}/{suffix}"),
        name: label.to_owned(),
        folder: parent.to_owned(),
        depth,
        directory: false,
        expanded: false,
        selected: false,
        kind,
    }
}

enum Found<'a> {
    Listing(&'a SessionFiles),
    Search(&'a SessionFileSearch),
}

enum Served<'a> {
    Found(Found<'a>),
    Loading,
    Unavailable(String),
}

/// What corrald served for `read`, only when it answers this exact project, version and path.
fn served<'a>(feed: &'a Feed, read: &DetailRef, state: &State, path: &str) -> Served<'a> {
    let Some(cache) = feed.detail(read) else {
        return Served::Loading;
    };
    let ours = |target: &VersionedFileTarget| {
        state.project.as_deref() == Some(target.project.as_str())
            && state.version.source().as_ref() == Some(&target.source)
            && target.path == path
    };
    match cache.body() {
        Some(DetailBody::VersionedFile(VersionedFileDetail::Directory { target, listing }))
            if ours(target) =>
        {
            Served::Found(Found::Listing(listing))
        }
        Some(DetailBody::VersionedFile(VersionedFileDetail::Search { target, matches }))
            if ours(target) =>
        {
            Served::Found(Found::Search(matches))
        }
        Some(DetailBody::VersionedFile(VersionedFileDetail::Unavailable { reason }))
            if !cache.loading =>
        {
            Served::Unavailable(words(*reason, &state.version))
        }
        _ => match &cache.error {
            Some(error) if !cache.loading => {
                Served::Unavailable(format!("corrald could not read this: {}.", error.message))
            }
            _ => Served::Loading,
        },
    }
}

fn words(reason: FileUnavailable, version: &Version) -> String {
    let label = version.label();
    match reason {
        FileUnavailable::MissingVersion => match version {
            Version::Live { session, .. } | Version::Worktree(session) => format!(
                "{session}'s worktree is gone or was replaced. Corral shows no other version in \
                 its place."
            ),
            _ => format!("Version {label} is not in this project."),
        },
        FileUnavailable::VersionBusy => {
            "The worktree is changing hands between runs. Try this exact version again.".into()
        }
        FileUnavailable::MissingPath => format!("This folder does not exist at {label}."),
        FileUnavailable::AccessRefused => {
            "corrald refused to read this: it is outside the project or not readable here.".into()
        }
        _ => "corrald could not read this now.".into(),
    }
}

fn hint(version: &Version) -> String {
    match version {
        Version::Commit(sha) => format!("Commit {sha}: the tree does not change."),
        Version::Live { session, .. } => {
            format!("{session}'s worktree as it is now: its files may change while the run works.")
        }
        Version::Head => "The project's checkout HEAD, pinned to its commit once read.".into(),
        Version::Branch(name) => format!("Branch {name}, pinned to its tip commit once read."),
        Version::Worktree(session) => {
            format!("{session}'s worktree, pinned to this checkout once read.")
        }
    }
}

fn crumbs(state: &State) -> Vec<Crumb> {
    let mut crumbs = vec![Crumb {
        label: state.project.clone().unwrap_or_else(|| ROOT.into()),
        folder: String::new(),
        current: state.folder.is_empty(),
    }];
    let mut at = String::new();
    for part in state.folder.split('/').filter(|part| !part.is_empty()) {
        if !at.is_empty() {
            at.push('/');
        }
        at.push_str(part);
        crumbs.push(Crumb {
            label: part.to_owned(),
            folder: at.clone(),
            current: at == state.folder,
        });
    }
    crumbs
}

/// The project and version a global Open file starts at: the open file's, else the task's or
/// run's on the page in view (a run at its own worktree), else the scoped project's HEAD.
pub fn caller(
    feed: &Feed,
    nav: &crate::model::NavState,
    scope: Option<&str>,
) -> Option<(String, Version)> {
    use crate::model::Live;
    if let Some(file) = nav.file() {
        return Some((file.project.clone(), file.version.clone()));
    }
    let task_project = |task: &str| {
        feed.board
            .task(task)
            .and_then(|task| task.project())
            .map(str::to_owned)
    };
    match nav.live() {
        Some(Live::Task(id) | Live::Plan(id) | Live::Review(id)) => {
            if let Some(project) = task_project(id.as_str()) {
                return Some((project, Version::Head));
            }
        }
        Some(Live::Session(id)) => {
            if let Some(row) = feed.agents.get(id)
                && let Some(project) = task_project(&row.run.task)
            {
                return Some((project, Version::Worktree(id.to_string())));
            }
        }
        None => {}
    }
    scope.map(|project| (project.to_owned(), Version::Head))
}

#[cfg(test)]
#[path = "browse_tests.rs"]
mod tests;
