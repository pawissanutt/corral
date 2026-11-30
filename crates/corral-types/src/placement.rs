//! An explicit Inbox suggestion to place an exact artifact in project Documents.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{DocumentFolder, DocumentTree};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPlacement {
    pub project: String,
    pub artifact: String,
    pub title: String,
    pub reason: String,
    pub destination: PlacementDestination,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlacementDestination {
    Create {
        /// Existing folder (the parent if `new_folder` is given), or the project root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_folder: Option<String>,
    },
    Update {
        document: String,
        revision: u32,
    },
}

/// The destination as it was seen, not just an ID pointing at whatever is there now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementTarget {
    pub destination: PlacementDestination,
    pub path: Vec<DocumentFolder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<PlacementPage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementPage {
    pub title: String,
    pub updated: Timestamp,
}

impl PlacementTarget {
    pub fn search_words(&self) -> impl Iterator<Item = &str> {
        let destination = match &self.destination {
            PlacementDestination::Create { new_folder, .. } => new_folder.as_deref(),
            PlacementDestination::Update { document, .. } => Some(document.as_str()),
        };
        self.path
            .iter()
            .flat_map(|folder| [folder.id.as_str(), folder.name.as_str()])
            .chain(destination)
            .chain(self.document.as_ref().map(|page| page.title.as_str()))
    }

    /// Capture the target from the same tree the owner reviewed. Do not refresh this value
    /// automatically when sending or retrying the decision.
    pub fn from_tree(tree: &DocumentTree, destination: PlacementDestination) -> Option<Self> {
        let (mut folder, document) = match &destination {
            PlacementDestination::Create { folder, .. } => (folder.as_deref(), None),
            PlacementDestination::Update { document, revision } => {
                let page = tree.documents.iter().find(|page| {
                    page.id == *document
                        && page.project == tree.project
                        && page.revision == *revision
                })?;
                (
                    page.folder.as_deref(),
                    Some(PlacementPage {
                        title: page.title.clone(),
                        updated: page.updated,
                    }),
                )
            }
        };
        let mut path = Vec::new();
        while let Some(id) = folder {
            // Also bound the walk if a malformed tree contains a cycle.
            if path.len() == tree.folders.len() {
                return None;
            }
            let row = tree
                .folders
                .iter()
                .find(|row| row.id == id && row.project == tree.project)?;
            path.push(row.clone());
            folder = row.parent.as_deref();
        }
        path.reverse();
        Some(Self {
            destination,
            path,
            document,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlacementDecision {
    Accept,
    Redirect { target: PlacementTarget },
    Dismiss,
}

/// The location at the time of approval, with a stable document ID and exact revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementResult {
    pub document: String,
    pub revision: u32,
    pub title: String,
    pub path: Vec<DocumentFolder>,
}
