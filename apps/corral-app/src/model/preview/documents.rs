//! Insight › Documents in the sample: each project's folders and documents, kept in
//! `feed.details` (the sample's store) exactly as corrald serves them under
//! `DetailRef::Documents` and `DetailRef::Document`, and changed by `Op::Document` with the
//! engine's refusals in its words, lightly: unknown projects, folders, documents and
//! artifacts, a folder moved into itself, a sibling name taken, a stale revision base.
//!
//! IDs (`F-<n>`, `D-<n>`) are never reused: nothing is ever deleted, so the next is one past
//! the highest.

use std::collections::BTreeMap;

use corral_protocol::detail::{DetailBody, DetailRef};
use corral_types::{
    Actor, Document, DocumentDetail, DocumentFolder, DocumentLinks, DocumentOp, DocumentRevision,
    DocumentTree,
};

use super::sample::{DAY, HOUR, MINUTE};
use super::{ago, put, record};
use crate::model::daemon::{DetailCache, Feed};

/// One project's tree with every document's revisions, oldest first.
struct Store {
    tree: DocumentTree,
    revisions: BTreeMap<String, Vec<DocumentRevision>>,
}

/// Seed the sample project's tree: `F-1 Task routing` with `F-2 Archive` inside it, the report
/// `D-1` in F-1 with two revisions, and the root guide `D-2` with one. Every revision names an
/// artifact the sample already holds, so opening one reads its content.
pub(super) fn populate(feed: &mut Feed) {
    let Some(source) = record(feed, "T-2") else {
        return;
    };
    let Some(project) = source.task.project.clone() else {
        return;
    };
    let find = |title: &str| {
        source
            .artifacts
            .iter()
            .find(|row| row.title == title)
            .map(|row| row.reference())
    };
    let (Some(draft), Some(report)) = (
        find("actions-menu-report-draft.md"),
        find("actions-menu-report.md"),
    ) else {
        return;
    };
    let guide = super::artifacts::library(feed)
        .into_iter()
        .find(|row| {
            row.project.as_deref() == Some(project.as_str()) && row.title == "architecture-notes.md"
        })
        .map(|row| row.reference())
        .or_else(|| find("actions-menu-brief.md"));
    let Some(guide) = guide else {
        return;
    };
    let folder = |id: &str, parent: Option<&str>, name: &str, at: u64| DocumentFolder {
        id: id.into(),
        project: project.clone(),
        parent: parent.map(str::to_owned),
        name: name.into(),
        created: ago(feed, at),
    };
    let revision = |document: &str, number: u32, artifact: &str, at: u64| DocumentRevision {
        document: document.into(),
        number,
        artifact: artifact.into(),
        withheld: false,
        withheld_links: 0,
        note: None,
        at: ago(feed, at),
        by: Actor::Owner,
        links: DocumentLinks::default(),
    };
    let findings = vec![
        revision("D-1", 1, &draft, 3 * HOUR - 10 * MINUTE),
        DocumentRevision {
            note: Some("Adds the keyboard path and the checks it passed.".into()),
            links: DocumentLinks {
                tasks: vec![source.task.id.clone()],
                ..DocumentLinks::default()
            },
            ..revision("D-1", 2, &report, 2 * HOUR)
        },
    ];
    let notes = vec![revision("D-2", 1, &guide, 6 * DAY - HOUR)];
    let document = |id: &str, folder: Option<&str>, title: &str, doc_type: &str| Document {
        id: id.into(),
        project: project.clone(),
        folder: folder.map(str::to_owned),
        title: title.into(),
        doc_type: doc_type.into(),
        description: None,
        created: ago(feed, 0),
        updated: ago(feed, 0),
        revision: 0,
        artifact: String::new(),
        withheld: false,
    };
    let mut store = Store {
        tree: DocumentTree {
            project: project.clone(),
            folders: vec![
                folder("F-1", None, "Task routing", 7 * DAY),
                folder("F-2", Some("F-1"), "Archive", 5 * DAY),
            ],
            documents: vec![
                Document {
                    description: Some(
                        "What the session actions rollout found, kept current as the report is revised."
                            .into(),
                    ),
                    ..document("D-1", Some("F-1"), "Rollout findings", "report")
                },
                Document {
                    description: Some("How the app reaches corrald, for every task.".into()),
                    ..document("D-2", None, "Architecture notes", "guide")
                },
            ],
        },
        revisions: BTreeMap::from([("D-1".into(), findings), ("D-2".into(), notes)]),
    };
    store.settle();
    save(feed, store);
}

/// Serve the tree or one document from the store, as corrald answers: a project the sample
/// does not know, or a document it does not hold, is not found.
pub(super) fn serve(feed: &mut Feed, target: &DetailRef) -> Result<(), String> {
    match target {
        DetailRef::Documents { project } => {
            if !feed.projects.contains_key(project.as_str()) {
                return Err(format!("not_found: project {project}"));
            }
            // A project the owner never curated has an empty tree.
            if !matches!(body(feed, target), Some(DetailBody::Documents(_))) {
                let store = load(feed, project);
                save(feed, store);
            }
            Ok(())
        }
        DetailRef::Document { project, id } => match body(feed, target) {
            Some(DetailBody::Document(_)) => Ok(()),
            _ => Err(format!("not_found: project {project} has no document {id}")),
        },
        DetailRef::DocumentSource {
            project,
            id,
            revision,
        } => {
            let reference = opens(feed, project, id, *revision, None)
                .ok_or_else(|| "not_found: document source not found".to_owned())?;
            let page = super::artifacts::content(feed, &reference)?;
            put(feed, target.clone(), DetailBody::Artifact(page));
            Ok(())
        }
        DetailRef::DocumentOpen {
            project,
            id,
            revision,
            reference,
            ..
        } => {
            let reference = opens(feed, project, id, *revision, Some(reference))
                .ok_or_else(|| "not_found: document link not found".to_owned())?;
            // As corrald does: an artifact's catalog row with the check, by exact reference.
            let artifact = super::artifacts::citation(feed, &reference)
                .ok()
                .map(|cited| corral_types::Artifact {
                    project: Some(project.clone()),
                    ..cited.artifact
                });
            let opened = corral_protocol::detail::DocumentOpened {
                reference,
                artifact,
            };
            put(feed, target.clone(), DetailBody::DocumentOpen(opened));
            Ok(())
        }
        _ => Err(format!("Preview has no sample of {target:?}")),
    }
}

/// What a revision of the sample's document may open, as corrald answers it.
fn opens(
    feed: &Feed,
    project: &str,
    id: &str,
    revision: u32,
    reference: Option<&str>,
) -> Option<String> {
    let target = DetailRef::Document {
        project: project.into(),
        id: id.into(),
    };
    match body(feed, &target)? {
        DetailBody::Document(detail) => detail.opens(revision, reference),
        _ => None,
    }
}

/// Apply one curation step to the sample's store; Err with the engine's reason for a refusal.
pub fn apply(feed: &mut Feed, op: &DocumentOp) -> Result<(), String> {
    let project = op.project().to_owned();
    if !feed.projects.contains_key(project.as_str()) {
        return Err(format!(
            "unknown project {project:?}; use corral config to list projects"
        ));
    }
    let mut store = load(feed, &project);
    let at = ago(feed, 0);
    match op.clone() {
        DocumentOp::FolderCreate { parent, name, .. } => {
            let name = text("folder name", &name)?;
            if let Some(parent) = &parent {
                store.folder(parent)?;
            }
            store.sibling(parent.as_deref(), &name, None)?;
            let id = format!(
                "F-{}",
                next(store.tree.folders.iter().map(|f| f.id.as_str()))
            );
            store.tree.folders.push(DocumentFolder {
                id,
                project: project.clone(),
                parent,
                name,
                created: at,
            });
        }
        DocumentOp::FolderRename { folder, name, .. } => {
            let name = text("folder name", &name)?;
            let parent = store.folder(&folder)?.parent.clone();
            store.sibling(parent.as_deref(), &name, Some(&folder))?;
            store.folder_mut(&folder)?.name = name;
        }
        DocumentOp::FolderMove { folder, parent, .. } => {
            let name = store.folder(&folder)?.name.clone();
            if let Some(parent) = &parent {
                store.folder(parent)?;
                if store.within(parent, &folder) {
                    return Err(format!(
                        "cannot move {folder} into itself or one of its own folders"
                    ));
                }
            }
            store.sibling(parent.as_deref(), &name, Some(&folder))?;
            store.folder_mut(&folder)?.parent = parent;
        }
        DocumentOp::Publish {
            folder,
            title,
            doc_type,
            artifact,
            description,
            links,
            ..
        } => {
            if let Some(folder) = &folder {
                store.folder(folder)?;
            }
            let title = text("document title", &title)?;
            let doc_type = text("document type", &doc_type)?.to_lowercase();
            require_artifact(feed, &project, &artifact)?;
            require_links(feed, &project, &links)?;
            if let Some(existing) = store.tree.documents.iter().find(|d| d.artifact == artifact) {
                return Err(format!(
                    "artifact {artifact} is already published as {}; revise or move that document",
                    existing.id
                ));
            }
            let id = format!(
                "D-{}",
                next(store.tree.documents.iter().map(|d| d.id.as_str()))
            );
            store.revisions.insert(
                id.clone(),
                vec![DocumentRevision {
                    document: id.clone(),
                    number: 1,
                    artifact: artifact.clone(),
                    withheld: false,
                    withheld_links: 0,
                    note: None,
                    at,
                    by: Actor::Owner,
                    links,
                }],
            );
            store.tree.documents.push(Document {
                id,
                project: project.clone(),
                folder,
                title,
                doc_type,
                description: description.filter(|text| !text.trim().is_empty()),
                created: at,
                updated: at,
                revision: 1,
                artifact,
                withheld: false,
            });
        }
        DocumentOp::Revise {
            document,
            artifact,
            note,
            base,
            links,
            ..
        } => {
            let current = store.document(&document)?;
            let (number, published) = (current.revision, current.artifact.clone());
            if base.is_some_and(|base| base != number) {
                return Err(format!(
                    "{document} is now at revision {number}; review it before revising again"
                ));
            }
            if published == artifact {
                return Err(format!(
                    "{document} revision {number} already publishes {artifact}"
                ));
            }
            require_artifact(feed, &project, &artifact)?;
            require_links(feed, &project, &links)?;
            store
                .revisions
                .entry(document.clone())
                .or_default()
                .push(DocumentRevision {
                    document: document.clone(),
                    number: number + 1,
                    artifact,
                    withheld: false,
                    withheld_links: 0,
                    note: note.filter(|text| !text.trim().is_empty()),
                    at,
                    by: Actor::Owner,
                    links,
                });
            store.document_mut(&document)?.updated = at;
        }
        DocumentOp::Move {
            document, folder, ..
        } => {
            store.document(&document)?;
            if let Some(folder) = &folder {
                store.folder(folder)?;
            }
            let row = store.document_mut(&document)?;
            row.folder = folder;
            row.updated = at;
        }
        DocumentOp::Rename {
            document,
            title,
            doc_type,
            description,
            ..
        } => {
            store.document(&document)?;
            if title.is_none() && doc_type.is_none() && description.is_none() {
                return Err("nothing to change; give a title, type or description".into());
            }
            let title = title
                .map(|title| text("document title", &title))
                .transpose()?;
            let doc_type = doc_type
                .map(|doc_type| text("document type", &doc_type).map(|t| t.to_lowercase()))
                .transpose()?;
            let row = store.document_mut(&document)?;
            if let Some(title) = title {
                row.title = title;
            }
            if let Some(doc_type) = doc_type {
                row.doc_type = doc_type;
            }
            if let Some(description) = description {
                row.description = Some(description).filter(|text| !text.trim().is_empty());
            }
            row.updated = at;
        }
    }
    store.settle();
    save(feed, store);
    Ok(())
}

impl Store {
    fn folder(&self, id: &str) -> Result<&DocumentFolder, String> {
        self.tree
            .folders
            .iter()
            .find(|folder| folder.id == id)
            .ok_or_else(|| format!("project {} has no folder {id}", self.tree.project))
    }

    fn folder_mut(&mut self, id: &str) -> Result<&mut DocumentFolder, String> {
        let project = self.tree.project.clone();
        self.tree
            .folders
            .iter_mut()
            .find(|folder| folder.id == id)
            .ok_or_else(|| format!("project {project} has no folder {id}"))
    }

    fn document(&self, id: &str) -> Result<&Document, String> {
        self.tree
            .documents
            .iter()
            .find(|document| document.id == id)
            .ok_or_else(|| format!("project {} has no document {id}", self.tree.project))
    }

    fn document_mut(&mut self, id: &str) -> Result<&mut Document, String> {
        let project = self.tree.project.clone();
        self.tree
            .documents
            .iter_mut()
            .find(|document| document.id == id)
            .ok_or_else(|| format!("project {project} has no document {id}"))
    }

    /// Refuse a folder name another folder under the same parent already has.
    fn sibling(
        &self,
        parent: Option<&str>,
        name: &str,
        except: Option<&str>,
    ) -> Result<(), String> {
        let taken = self.tree.folders.iter().any(|folder| {
            folder.parent.as_deref() == parent
                && Some(folder.id.as_str()) != except
                && folder.name.eq_ignore_ascii_case(name)
        });
        if taken {
            return Err(format!("a folder named {name:?} already exists there"));
        }
        Ok(())
    }

    /// Whether `candidate` is `folder` or lies anywhere below it.
    fn within(&self, candidate: &str, folder: &str) -> bool {
        let mut at = Some(candidate.to_owned());
        for _ in 0..=self.tree.folders.len() {
            let Some(id) = at else {
                return false;
            };
            if id == folder {
                return true;
            }
            at = self.folder(&id).ok().and_then(|row| row.parent.clone());
        }
        false
    }

    /// Each document's current revision and artifact from its newest revision.
    fn settle(&mut self) {
        for document in &mut self.tree.documents {
            let all = self.revisions.get(&document.id);
            if let (Some(first), Some(newest)) = (
                all.and_then(|all| all.first()),
                all.and_then(|all| all.last()),
            ) {
                document.revision = newest.number;
                document.artifact = newest.artifact.clone();
                document.updated = document.updated.max(newest.at);
                document.created = document.created.min(first.at);
            }
        }
    }
}

fn body<'a>(feed: &'a Feed, target: &DetailRef) -> Option<&'a DetailBody> {
    feed.detail(target).and_then(DetailCache::body)
}

fn load(feed: &Feed, project: &str) -> Store {
    let tree = match body(
        feed,
        &DetailRef::Documents {
            project: project.into(),
        },
    ) {
        Some(DetailBody::Documents(tree)) => tree.clone(),
        _ => DocumentTree {
            project: project.into(),
            ..DocumentTree::default()
        },
    };
    let revisions = tree
        .documents
        .iter()
        .map(|document| {
            let target = DetailRef::Document {
                project: project.into(),
                id: document.id.clone(),
            };
            let mut revisions = match body(feed, &target) {
                Some(DetailBody::Document(detail)) => detail.revisions.clone(),
                _ => Vec::new(),
            };
            revisions.reverse();
            (document.id.clone(), revisions)
        })
        .collect();
    Store { tree, revisions }
}

/// Write the tree (folders and documents by name, then ID) and every document's detail (its
/// folder path from the root, revisions newest first).
fn save(feed: &mut Feed, mut store: Store) {
    let project = store.tree.project.clone();
    store.tree.folders.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| number(&a.id).cmp(&number(&b.id)))
    });
    store.tree.documents.sort_by(|a, b| {
        a.title
            .cmp(&b.title)
            .then_with(|| number(&a.id).cmp(&number(&b.id)))
    });
    for document in &store.tree.documents {
        let mut revisions = store
            .revisions
            .get(&document.id)
            .cloned()
            .unwrap_or_default();
        revisions.reverse();
        let detail = DocumentDetail {
            document: document.clone(),
            path: path(&store, document.folder.as_deref()),
            revisions,
        };
        put(
            feed,
            DetailRef::Document {
                project: project.clone(),
                id: document.id.clone(),
            },
            DetailBody::Document(detail),
        );
    }
    put(
        feed,
        DetailRef::Documents { project },
        DetailBody::Documents(store.tree),
    );
}

/// The folders from the root down to `folder`.
fn path(store: &Store, folder: Option<&str>) -> Vec<DocumentFolder> {
    let mut chain = Vec::new();
    let mut at = folder.map(str::to_owned);
    while let Some(id) = at {
        if chain.len() > store.tree.folders.len() {
            break;
        }
        let Ok(row) = store.folder(&id) else {
            break;
        };
        at = row.parent.clone();
        chain.push(row.clone());
    }
    chain.reverse();
    chain
}

/// One trimmed line, as the engine takes a name, title or type.
fn text(what: &str, value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("{what} must not be empty"));
    }
    if value.contains('\n') {
        return Err(format!("{what} must be one line"));
    }
    Ok(value.to_owned())
}

/// An artifact the sample holds, owned by the project or one of its tasks.
fn require_artifact(feed: &Feed, project: &str, reference: &str) -> Result<(), String> {
    super::artifacts::content(feed, reference)
        .map_err(|_| format!("artifact {reference} does not exist; use corral artifact list"))?;
    let owner = reference
        .rsplit_once(':')
        .map_or(reference, |(owner, _)| owner);
    let owned = owner == project
        || record(feed, owner)
            .and_then(|record| record.task.project)
            .as_deref()
            == Some(project);
    if !owned {
        return Err(format!(
            "artifact {reference} does not belong to project {project}"
        ));
    }
    Ok(())
}

fn require_links(feed: &Feed, project: &str, links: &DocumentLinks) -> Result<(), String> {
    for task in &links.tasks {
        let theirs = record(feed, task).and_then(|record| record.task.project);
        if theirs.as_deref() != Some(project) {
            return Err(format!("task {task} is not a task of project {project}"));
        }
    }
    for evidence in &links.evidence {
        require_artifact(feed, project, evidence)?;
    }
    Ok(())
}

fn number(id: &str) -> u64 {
    id.split_once('-')
        .and_then(|(_, n)| n.parse().ok())
        .unwrap_or(u64::MAX)
}

/// One past the highest allocated number.
fn next<'a>(ids: impl Iterator<Item = &'a str>) -> u64 {
    ids.map(number)
        .filter(|n| *n != u64::MAX)
        .max()
        .unwrap_or(0)
        + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Feed {
        super::super::feed(
            1_800_000_000,
            "2027-01-15".into(),
            "2027-01-15T08:00:00Z".into(),
            None,
        )
    }

    fn tree(feed: &mut Feed, project: &str) -> DocumentTree {
        let target = DetailRef::Documents {
            project: project.into(),
        };
        serve(feed, &target).unwrap();
        match body(feed, &target) {
            Some(DetailBody::Documents(tree)) => tree.clone(),
            other => panic!("no tree: {other:?}"),
        }
    }

    fn detail(feed: &mut Feed, project: &str, id: &str) -> DocumentDetail {
        let target = DetailRef::Document {
            project: project.into(),
            id: id.into(),
        };
        serve(feed, &target).unwrap();
        match body(feed, &target) {
            Some(DetailBody::Document(detail)) => detail.clone(),
            other => panic!("no document: {other:?}"),
        }
    }

    fn project(feed: &Feed) -> String {
        record(feed, "T-2").and_then(|r| r.task.project).unwrap()
    }

    #[test]
    fn the_sample_tree_opens_with_readable_revisions() {
        let mut feed = sample();
        let project = project(&feed);
        let tree = tree(&mut feed, &project);
        assert_eq!(tree.folders.len(), 2);
        assert_eq!(tree.documents.len(), 2);
        let findings = detail(&mut feed, &project, "D-1");
        assert_eq!(findings.document.revision, 2);
        assert_eq!(
            findings
                .path
                .iter()
                .map(|f| f.id.as_str())
                .collect::<Vec<_>>(),
            ["F-1"]
        );
        assert_eq!(findings.revisions[0].number, 2);
        assert!(findings.revisions[0].note.is_some());
        assert_eq!(findings.revisions[0].links.tasks, ["T-2"]);
        for revision in &findings.revisions {
            let page = super::super::artifacts::content(&feed, &revision.artifact).unwrap();
            assert!(page.content.starts_with('#'), "{}", page.content);
        }
        let notes = detail(&mut feed, &project, "D-2");
        assert!(notes.path.is_empty());
        assert!(super::super::artifacts::content(&feed, &notes.document.artifact).is_ok());
        let missing = DetailRef::Document {
            project: project.clone(),
            id: "D-9".into(),
        };
        assert!(
            serve(&mut feed, &missing)
                .unwrap_err()
                .starts_with("not_found")
        );
    }

    #[test]
    fn operations_follow_the_engine_rules() {
        let mut feed = sample();
        let project = project(&feed);
        let cycle = DocumentOp::FolderMove {
            project: project.clone(),
            folder: "F-1".into(),
            parent: Some("F-2".into()),
        };
        assert!(
            apply(&mut feed, &cycle)
                .unwrap_err()
                .contains("into itself")
        );
        let unknown = DocumentOp::Move {
            project: project.clone(),
            document: "D-1".into(),
            folder: Some("F-9".into()),
        };
        assert!(
            apply(&mut feed, &unknown)
                .unwrap_err()
                .contains("no folder F-9")
        );
        let brief = record(&feed, "T-2")
            .and_then(|r| {
                r.artifacts
                    .iter()
                    .find(|a| a.title == "actions-menu-brief.md")
                    .map(|a| a.reference())
            })
            .unwrap();
        let publish = DocumentOp::Publish {
            project: project.clone(),
            folder: Some("F-2".into()),
            title: "Menu brief".into(),
            doc_type: "Design".into(),
            artifact: brief.clone(),
            description: None,
            links: DocumentLinks::default(),
        };
        apply(&mut feed, &publish).unwrap();
        let made = detail(&mut feed, &project, "D-3");
        assert_eq!(made.document.revision, 1);
        assert_eq!(made.document.doc_type, "design");
        assert_eq!(
            made.path.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["F-1", "F-2"]
        );
        let stale = DocumentOp::Revise {
            project: project.clone(),
            document: "D-1".into(),
            artifact: brief.clone(),
            note: None,
            base: Some(1),
            links: DocumentLinks::default(),
        };
        assert!(apply(&mut feed, &stale).unwrap_err().contains("revision 2"));
        let draft = detail(&mut feed, &project, "D-1").revisions[1]
            .artifact
            .clone();
        let revise = DocumentOp::Revise {
            project: project.clone(),
            document: "D-1".into(),
            artifact: draft,
            note: Some("Back to the draft.".into()),
            base: Some(2),
            links: DocumentLinks::default(),
        };
        apply(&mut feed, &revise).unwrap();
        let revised = detail(&mut feed, &project, "D-1");
        assert_eq!(revised.document.revision, 3);
        assert_eq!(revised.revisions.len(), 3);
        apply(
            &mut feed,
            &DocumentOp::FolderMove {
                project: project.clone(),
                folder: "F-2".into(),
                parent: None,
            },
        )
        .unwrap();
        apply(
            &mut feed,
            &DocumentOp::Rename {
                project: project.clone(),
                document: "D-3".into(),
                title: Some("Actions menu brief".into()),
                doc_type: None,
                description: None,
            },
        )
        .unwrap();
        let moved = detail(&mut feed, &project, "D-3");
        assert_eq!(moved.document.title, "Actions menu brief");
        assert_eq!(
            moved.path.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["F-2"]
        );
    }
}
