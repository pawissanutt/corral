//! Insight › Documents: a project's owner-curated tree of folders and documents.
//!
//! Folder and document IDs (`F-<n>`, `D-<n>`) are allocated once and never reused, so a
//! document's link survives renames and moves. Every revision names one exact artifact
//! reference; the document never copies artifact bytes, and related tasks, evidence and
//! lenses are linked by reference only.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::Actor;

/// One owner curation step. Every operation names the project that owns the tree; the
/// engine refuses any folder, document, artifact, task or evidence outside that project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentOp {
    /// Create a folder at the root (`parent` absent) or under another folder.
    FolderCreate {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        name: String,
    },
    FolderRename {
        project: String,
        folder: String,
        name: String,
    },
    /// Move a folder (and everything below it) to the root or under another folder.
    FolderMove {
        project: String,
        folder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    /// Publish a new document whose first revision is `artifact`.
    Publish {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        title: String,
        /// Free-form type such as report, guide, decision or design; never a location.
        doc_type: String,
        artifact: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "DocumentLinks::is_empty")]
        links: DocumentLinks,
    },
    /// Add a revision pointing at another exact artifact reference.
    Revise {
        project: String,
        document: String,
        artifact: String,
        /// What changed, shown in the revision list.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        /// The revision the caller saw; a newer one refuses instead of overwriting it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<u32>,
        #[serde(default, skip_serializing_if = "DocumentLinks::is_empty")]
        links: DocumentLinks,
    },
    /// Move a document to the root or another folder; its ID and link are unchanged.
    Move {
        project: String,
        document: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
    },
    /// Change a document's title, type or description; its ID and link are unchanged.
    Rename {
        project: String,
        document: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        doc_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
}

impl DocumentOp {
    pub fn project(&self) -> &str {
        match self {
            Self::FolderCreate { project, .. }
            | Self::FolderRename { project, .. }
            | Self::FolderMove { project, .. }
            | Self::Publish { project, .. }
            | Self::Revise { project, .. }
            | Self::Move { project, .. }
            | Self::Rename { project, .. } => project,
        }
    }
}

/// Related records, linked by reference and never copied.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentLinks {
    /// Task IDs in the same project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<String>,
    /// Exact supporting artifact references owned by the project or its tasks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    /// Lens IDs of the project's Insight › Lenses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lenses: Vec<String>,
}

impl DocumentLinks {
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.evidence.is_empty() && self.lenses.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentFolder {
    pub id: String,
    pub project: String,
    /// Absent at the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub name: String,
    pub created: Timestamp,
}

/// A document's current state. `revision` and `artifact` name its newest revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub project: String,
    /// Absent at the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub title: String,
    pub doc_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub created: Timestamp,
    pub updated: Timestamp,
    pub revision: u32,
    /// Empty when `withheld`.
    pub artifact: String,
    /// The current source no longer belongs to this project (its task moved to another one),
    /// so it is neither served nor opened here. The stored revision keeps its reference.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withheld: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentRevision {
    pub document: String,
    pub number: u32,
    /// The exact artifact reference this revision publishes; empty when `withheld`.
    pub artifact: String,
    /// The source no longer belongs to this project; see `Document::withheld`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withheld: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at: Timestamp,
    pub by: Actor,
    #[serde(default, skip_serializing_if = "DocumentLinks::is_empty")]
    pub links: DocumentLinks,
    /// Linked tasks and evidence left out of `links` because they now belong elsewhere.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub withheld_links: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// One project's whole tree, folders and documents each ordered by name then ID.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentTree {
    pub project: String,
    pub folders: Vec<DocumentFolder>,
    pub documents: Vec<Document>,
}

/// One document with its revisions, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentDetail {
    pub document: Document,
    /// Folder names from the root down to the document's folder.
    pub path: Vec<DocumentFolder>,
    pub revisions: Vec<DocumentRevision>,
}

impl DocumentDetail {
    /// What revision `number` may open from this detail, as read for its project (withheld
    /// sources and links already left out): its source without `reference`, else `reference`
    /// when it is that source or one of the revision's linked tasks or evidence.
    pub fn opens(&self, number: u32, reference: Option<&str>) -> Option<String> {
        let revision = self
            .revisions
            .iter()
            .find(|revision| revision.number == number)?;
        let source = (!revision.withheld && !revision.artifact.is_empty())
            .then_some(revision.artifact.as_str());
        match reference {
            None => source.map(str::to_owned),
            Some(reference) => (source == Some(reference)
                || revision.links.tasks.iter().any(|task| task == reference)
                || revision.links.evidence.iter().any(|link| link == reference))
            .then(|| reference.to_owned()),
        }
    }
}
