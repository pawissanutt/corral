//! Insight › Documents: a project's owner-curated library of folders and documents, read from
//! the `documents` detail (`DetailRef::Documents`, the whole tree) and one document's
//! `document` detail (`DetailRef::Document`, its revisions newest first). A document shows the
//! exact artifact its chosen revision names, read as the Artifacts page reads it
//! (`DetailRef::Artifact`); related tasks, evidence and lenses are links, never copies. The owner
//! curates through `Op::Document` from the forms (`form`), and corrald decides every one.
//! A document's address (`insight/documents/<project>/<D-n>`) survives moves and renames.

pub mod form;
pub mod open;
pub mod page;
pub mod tree;

use corral_protocol::detail::DetailRef;
use corral_types::DocumentTree;

use crate::model::Id;
pub use form::{Adding, Draft, Field, FormKind, op_label};
pub use page::{Crumb, DocView, FolderView, Page, RevisionRow, Row, Status, page, served_tree};

pub const TITLE: &str = "Documents";
/// The root's name in the breadcrumbs and among the destinations.
pub const ROOT: &str = "Documents";
/// The types a document's type field offers before any is typed; any other word is accepted.
pub const TYPES: [&str; 5] = ["report", "guide", "decision", "design", "reference"];
/// The search field's test id, which F3 brings the keyboard to (`/` stays Ask's).
pub const SEARCH_FIELD: &str = "field-documents-search";
pub const SEARCH_LABEL: &str = "Search documents";
pub const SEARCH_PLACEHOLDER: &str = "Search titles, types, descriptions, folders";
pub const ASK_HEADING: &str = "Pick a project";
pub const ASK_WORDS: &str =
    "Documents is one project's library. Choose a project, or pick one in the scope switcher.";
pub const EMPTY_HEADING: &str = "No documents yet";
pub const EMPTY_WORDS: &str = "This project's library is empty. Create a folder to organise it, or publish an artifact as a document by its exact reference (such as T-12:3): the document shows that artifact and links to it.";
pub const EMPTY_FOLDER: &str = "This folder is empty. Publish a document or create a folder in it.";
pub const LOADING: &str = "Reading the library from corrald…";
pub const LOADING_DOCUMENT: &str = "Reading the document from corrald…";
pub const UNAVAILABLE_HEADING: &str = "Documents are unavailable";
pub const STALE: &str = "Shown as last read; reading the library again failed:";
pub const REFRESH: &str = "Refresh";
pub const NEW_FOLDER: &str = "New folder";
pub const PUBLISH: &str = "Publish";
/// The artifact preview's action that opens the Add form for it.
pub const ADD_TO_DOCUMENTS: &str = "Add to Documents…";
pub const RENAME: &str = "Rename";
pub const MOVE: &str = "Move";
pub const REVISE: &str = "Revise";
pub const SOURCE: &str = "Source";
pub const OPEN_SOURCE: &str = "Open in Artifacts";
pub const REVISIONS: &str = "Revisions";
pub const RELATED: &str = "Related";
pub const TASKS: &str = "Tasks";
pub const EVIDENCE: &str = "Evidence";
pub const LENSES: &str = "Lenses";
pub const CONTENT: &str = "Content";
pub const PLACE: &str = "Folder";
pub const TYPE_CAPTION: &str = "Types";
pub const CANCEL: &str = "Cancel";
pub const SENDING: &str = "Sending to corrald…";
pub const HINT: &str =
    "Select a folder to see what it holds, or a document to read it with its revisions.";

/// Why the library cannot be shown, in corrald's words (an older corrald does not know it).
pub fn unavailable(why: &str) -> String {
    format!("corrald could not read this project's documents: {why}. Refresh tries again.")
}

pub fn no_match(typed: &str) -> String {
    format!("Nothing in this library matches “{}”.", typed.trim())
}

/// A folder or a document of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Item {
    Folder(String),
    Document(String),
}

/// What a create or a publish made, to open once the refreshed tree shows it. Each names
/// what corrald keeps unique (a folder's name among its siblings, a document's source within
/// the project), so another device's newer item is never taken for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
    Folder {
        parent: Option<String>,
        name: String,
    },
    Document {
        artifact: String,
    },
}

/// The page's own state: the project it follows, where the owner is and what is typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub project: Option<String>,
    /// The root (none), a folder whose contents show, or the open document.
    pub at: Option<Item>,
    /// An older revision of the open document; none shows the current one.
    pub revision: Option<u32>,
    pub search: String,
    /// Folder IDs collapsed in the hierarchical tree; empty means all folders expanded.
    pub collapsed: std::collections::BTreeSet<String>,
    /// The row the keyboard stands on.
    pub cursor: Option<Item>,
    pub draft: Option<Draft>,
    /// Counts the forms opened: each draft's identity, so a form drawn for one draft is rebuilt
    /// (and never sends) once another replaces it.
    pub opened: u64,
    /// The key of the operation the open form sent.
    pub sent: Option<Id>,
    /// After a create or a publish: what it made and the highest number the tree held before,
    /// until the refreshed tree shows a newer one.
    pub awaiting: Option<(Made, u64)>,
    /// An open waiting for corrald's check of it.
    pub opening: Option<open::Opening>,
    /// While the open form adds an artifact chosen in Artifacts: where Cancel returns.
    pub back: Option<Back>,
}

/// The artifact the owner came from and the scope, selection and full-size view they had
/// there, which Cancel restores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Back {
    pub reference: String,
    pub scope: crate::model::projects::Scope,
    /// The finder's selection and the artifact it showed full size, as they were.
    pub selected: Option<String>,
    pub full: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// The project shown; another one forgets where the owner was.
    Follow(String),
    /// Go to the root, a folder or a document.
    Open(Option<Item>),
    /// Go up from `from` to `to`, the keyboard standing on where it came from.
    Up {
        to: Option<Item>,
        from: Item,
    },
    /// Show another revision of the open document; none the current one.
    Revision(Option<u32>),
    Search(String),
    /// Fold or unfold a folder in the tree view without opening it.
    Toggle(String),
    /// Replace the set of collapsed folder IDs (expand/collapse all).
    SetCollapsed(std::collections::BTreeSet<String>),
    Cursor(Option<Item>),
    /// Open a form, or close it (none).
    Form(Option<Draft>),
    Edit(Field, String),
    /// The form's destination folder; none for the root.
    Place(Option<String>),
    /// The form's operation went out under `key`; a create or publish says what it makes.
    Sent {
        key: Id,
        made: Option<(Made, u64)>,
    },
    /// corrald applied the form's operation.
    Done,
    /// corrald refused or failed it: the form stays open as typed, to send again.
    Unsent,
    /// The refreshed tree shows what was made.
    Made(Item),
    /// Open what revision `revision` names once corrald confirms it is still the project's.
    Check {
        revision: u32,
        go: open::Go,
    },
    /// The waiting open was done or refused.
    Checked,
}

/// The scope and page a launch address naming a document opens.
pub fn launched(
    place: &crate::model::address::Place,
) -> Option<(crate::model::projects::Scope, State)> {
    match place {
        crate::model::address::Place::Document(project, id, revision) => Some((
            crate::model::projects::Scope::Project(project.clone()),
            State {
                revision: *revision,
                ..State::at_document(project.as_str(), id.as_str())
            },
        )),
        _ => None,
    }
}

impl State {
    /// The page opened at a document of `project`, as its address names it.
    pub fn at_document(project: &str, document: &str) -> State {
        State {
            project: Some(project.to_owned()),
            at: Some(Item::Document(document.to_owned())),
            cursor: Some(Item::Document(document.to_owned())),
            ..State::default()
        }
    }

    /// The page at the root of the artifact's project with its Add form open; Cancel returns to
    /// `back`. `opened` is the page's count of forms opened before.
    pub fn adding(adding: &Adding, back: Back, opened: u64) -> State {
        State {
            project: Some(adding.project.clone()),
            draft: Some(adding.draft()),
            opened: opened.wrapping_add(1),
            back: Some(back),
            ..State::default()
        }
    }

    pub fn act(&mut self, action: Action) {
        // Another place or project leaves a waiting open behind.
        if matches!(
            action,
            Action::Follow(_) | Action::Open(_) | Action::Up { .. }
        ) {
            self.opening = None;
        }

        match action {
            Action::Follow(project) => {
                if self.project.as_deref() != Some(project.as_str()) {
                    *self = State {
                        project: Some(project),
                        ..State::default()
                    };
                }
            }
            Action::Open(item) => {
                if let Some(Item::Folder(id)) = &item {
                    self.collapsed.remove(id);
                }
                self.cursor = match &item {
                    Some(Item::Document(_)) => item.clone(),
                    _ => None,
                };
                self.at = item;
                self.revision = None;
                self.search.clear();
            }
            Action::Up { to, from } => {
                self.at = to;
                self.cursor = Some(from);
                self.revision = None;
            }
            Action::Revision(revision) => self.revision = revision,
            Action::Check { revision, go } => self.check(revision, go),
            Action::Checked => self.opening = None,
            Action::Search(words) => {
                self.search = words;
                self.cursor = None;
            }
            Action::Toggle(id) => {
                if !self.collapsed.remove(&id) {
                    self.collapsed.insert(id);
                }
            }
            Action::SetCollapsed(set) => self.collapsed = set,
            Action::Cursor(item) => self.cursor = item,
            Action::Form(draft) => {
                if draft.is_some() {
                    self.opened = self.opened.wrapping_add(1);
                }
                // Another form, or none, is no longer the chosen artifact's.
                self.draft = draft;
                self.sent = None;
                self.back = None;
            }
            Action::Edit(field, value) => {
                if let Some(draft) = &mut self.draft {
                    draft.set(field, value);
                }
            }
            Action::Place(place) => {
                if let Some(draft) = &mut self.draft {
                    draft.place = place;
                }
            }
            Action::Sent { key, made } => {
                self.sent = Some(key);
                self.awaiting = made;
            }
            Action::Done => {
                self.draft = None;
                self.sent = None;
                self.back = None;
            }
            Action::Unsent => {
                self.sent = None;
                self.awaiting = None;
            }
            Action::Made(item) => {
                self.awaiting = None;
                self.act(Action::Open(Some(item)));
            }
        }
    }

    /// The folder whose contents the list shows: the open folder, the open document's folder,
    /// else the root.
    pub fn here(&self, tree: &DocumentTree) -> Option<String> {
        match &self.at {
            None => None,
            Some(Item::Folder(id)) => tree::folder(tree, id).map(|folder| folder.id.clone()),
            Some(item) => tree::parent_of(tree, item),
        }
    }

    /// The rows the list shows: what the search finds while one is typed, else the visible
    /// hierarchical tree of folders and documents.
    pub fn rows(&self, tree: &DocumentTree) -> Vec<Item> {
        self.visible_nodes(tree)
            .into_iter()
            .map(|node| node.item)
            .collect()
    }

    /// Visible tree nodes with depth and collapse state for rendering the explorer rail.
    pub fn visible_nodes(&self, tree: &DocumentTree) -> Vec<tree::TreeNode> {
        if self.search.trim().is_empty() {
            tree::visible(tree, &self.collapsed)
        } else {
            tree::search(tree, &self.search)
                .into_iter()
                .map(|item| tree::TreeNode {
                    item,
                    depth: 0,
                    expanded: false,
                    has_children: false,
                    count: 0,
                })
                .collect()
        }
    }

    /// What a create or a publish made, once the refreshed tree shows it: the folder or
    /// document numbered past the highest the tree held before (numbers are never reused).
    pub fn made(&self, tree: &DocumentTree) -> Option<Item> {
        let (made, before) = self.awaiting.as_ref()?;
        match made {
            Made::Folder { parent, name } => tree
                .folders
                .iter()
                .find(|held| {
                    tree::number(&held.id) > *before
                        && held.parent == *parent
                        && held.name.eq_ignore_ascii_case(name.trim())
                })
                .map(|held| Item::Folder(held.id.clone())),
            Made::Document { artifact } => tree
                .documents
                .iter()
                .find(|held| tree::number(&held.id) > *before && held.artifact == artifact.trim())
                .map(|held| Item::Document(held.id.clone())),
        }
    }

    /// What a list key does: ↑ ↓ walk the rows, Enter opens the one the keyboard stands on,
    /// Backspace and ← go up a folder (from a document, to its folder).
    pub fn key(&self, tree: &DocumentTree, key: &str) -> Option<Action> {
        let rows = self.rows(tree);
        let at = self
            .cursor
            .as_ref()
            .and_then(|cursor| rows.iter().position(|row| row == cursor));
        match key {
            "down" => {
                let next = at.map_or(0, |at| (at + 1).min(rows.len().saturating_sub(1)));
                rows.get(next).cloned().map(|row| Action::Cursor(Some(row)))
            }
            "up" => {
                let next = at.map_or(rows.len().checked_sub(1)?, |at| at.saturating_sub(1));
                rows.get(next).cloned().map(|row| Action::Cursor(Some(row)))
            }
            "enter" => at.map(|at| Action::Open(Some(rows[at].clone()))),
            "backspace" | "left" => {
                let from = self.at.clone()?;
                let to = tree::parent_of(tree, &from).map(Item::Folder);
                Some(Action::Up { to, from })
            }
            _ => None,
        }
    }
}

/// The tree of `project`.
pub fn tree_target(project: &str) -> DetailRef {
    DetailRef::Documents {
        project: project.into(),
    }
}

/// One document of `project` with its revisions.
pub fn document_target(project: &str, id: &str) -> DetailRef {
    DetailRef::Document {
        project: project.into(),
        id: id.into(),
    }
}

/// The address of a document (optionally at an exact revision), stable across moves and renames.
pub fn link(project: &str, document: &str, revision: Option<u32>) -> String {
    let mut path = format!(
        "insight/documents/{}/{}",
        crate::model::address::escape_part(project),
        crate::model::address::escape_part(document)
    );
    if let Some(revision) = revision {
        path.push_str(&format!("?revision={revision}"));
    }
    path
}

#[cfg(test)]
mod tests;
