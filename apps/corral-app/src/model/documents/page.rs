//! The page as it shows now: where the read stands, the breadcrumbs, the rows of the folder in
//! view (or what the search finds), the open folder and the open document with the revision
//! shown, its content and its links. Every word and branch the screen draws is decided here.

use corral_protocol::detail::{DetailBody, DetailRef};
use corral_types::{Actor, Artifact, ArtifactKind, DocumentDetail, DocumentTree, Reference};

use super::tree;
use super::{EMPTY_FOLDER, Item, ROOT, State, document_target, no_match, tree_target};
use crate::model::artifacts::content::{self, Content};
use crate::model::daemon::Feed;
use crate::model::projects::{Scope, known_projects};
use crate::model::work as when;
use crate::model::{Form, Id};

/// A source whose task moved to another project: kept on the revision, not shown here.
pub const WITHHELD_SOURCE: &str = "source moved to another project";

/// Where a read stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Loading,
    Ready,
    /// corrald could not read it (an unknown project, an older corrald): why.
    Unavailable(String),
    /// Shown as last read; reading again failed.
    Stale(String),
}

/// One step of the breadcrumbs: the root, a folder, or the open document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    /// What a press opens; none for the root.
    pub to: Option<Item>,
    /// The last step: where the owner is.
    pub current: bool,
}

/// A folder or a document in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub item: Item,
    pub id: String,
    pub title: String,
    /// "folder", or the document's type.
    pub kind: String,
    /// A document's description, a folder's counts; while searching, where it stands too.
    pub words: String,
    pub label: String,
    pub depth: usize,
    pub expanded: bool,
    pub has_children: bool,
    pub count: usize,
}

/// The open folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderView {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub words: String,
    pub children: Vec<Row>,
}

/// One revision in the list, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionRow {
    pub number: u32,
    pub id: String,
    pub artifact: String,
    pub words: String,
    pub note: Option<String>,
    pub current: bool,
    pub shown: bool,
}

/// The open document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocView {
    pub id: String,
    pub title: String,
    pub doc_type: String,
    pub description: Option<String>,
    pub folder: Option<String>,
    pub target: DetailRef,
    pub status: Status,
    /// The newest revision's number: what a Revise sends as its base.
    pub current: u32,
    /// The revision shown and its exact artifact reference.
    pub revision: u32,
    pub artifact: String,
    /// Whether an older revision shows rather than the current one.
    pub older: bool,
    pub facts: Vec<(&'static str, String)>,
    pub revisions: Vec<RevisionRow>,
    pub tasks: Vec<String>,
    pub evidence: Vec<String>,
    pub lenses: Vec<String>,
    /// The read the shown revision's content comes from: `DocumentSource`, which corrald
    /// checks against the project every time, never the unscoped `Artifact`.
    pub content_target: DetailRef,
    pub content: Content,
    /// The document's address, which survives moves and renames.
    pub link: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Page {
    /// None while All projects is in scope: the page asks for one.
    pub project: Option<String>,
    pub projects: Vec<Id>,
    pub target: Option<DetailRef>,
    pub status: Option<Status>,
    /// Whether the library holds nothing at all: the page says how to start.
    pub empty: bool,
    pub crumbs: Vec<Crumb>,
    /// The folder whose contents show (none for the root): where a new item goes.
    pub here: Option<String>,
    pub rows: Vec<Row>,
    /// What the list says when it has no rows.
    pub none: Option<String>,
    pub searching: bool,
    pub folder: Option<FolderView>,
    pub document: Option<DocView>,
    /// Total folders and documents in the project's tree, plus collapsible folder IDs.
    pub folder_count: usize,
    pub doc_count: usize,
    pub collapsible: Vec<String>,
    /// Where a form can put something: the root, then every folder by its path.
    pub places: Vec<(Option<String>, String)>,
    pub types: Vec<String>,
}

fn status_of(feed: &Feed, target: &DetailRef, held: bool) -> Status {
    let cache = feed.detail(target);
    let error = cache.and_then(|cache| cache.error.as_ref().map(|e| e.message.clone()));
    match (held, error) {
        (false, Some(why)) => Status::Unavailable(why),
        (false, None) => Status::Loading,
        (true, Some(why)) => Status::Stale(why),
        (true, None) => Status::Ready,
    }
}

/// The reads the page keeps: the tree, the open document, and the content of its shown
/// revision through the project-checked `DocumentSource` once the detail names a source.
pub fn reads(page: &Page) -> Vec<DetailRef> {
    let mut targets: Vec<_> = page.target.clone().into_iter().collect();
    if let Some(document) = &page.document {
        targets.push(document.target.clone());
        if !document.artifact.is_empty() {
            targets.push(document.content_target.clone());
        }
    }
    targets
}

/// The tree corrald served for `project`, when it has.
pub fn served_tree<'a>(feed: &'a Feed, project: &str) -> Option<&'a DocumentTree> {
    match feed.detail(&tree_target(project))?.body() {
        Some(DetailBody::Documents(tree)) => Some(tree),
        _ => None,
    }
}

fn served_document<'a>(feed: &'a Feed, project: &str, id: &str) -> Option<&'a DocumentDetail> {
    match feed.detail(&document_target(project, id))?.body() {
        Some(DetailBody::Document(detail)) => Some(detail),
        _ => None,
    }
}

/// The page for the project `scope` names.
pub fn page(state: &State, feed: &Feed, scope: &Scope, form: Form) -> Page {
    let Scope::Project(project) = scope.resolved(feed) else {
        return Page {
            projects: known_projects(feed),
            ..Page::default()
        };
    };
    let project = project.to_string();
    let target = tree_target(&project);
    let empty_tree = DocumentTree::default();
    let served = served_tree(feed, &project);
    let status = status_of(feed, &target, served.is_some());
    let tree = served.unwrap_or(&empty_tree);
    let here = state.here(tree);
    let searching = !state.search.trim().is_empty();
    let rows: Vec<Row> = state
        .visible_nodes(tree)
        .into_iter()
        .filter_map(|node| {
            let mut built = row(tree, node.item, searching)?;
            built.depth = node.depth;
            built.expanded = node.expanded;
            built.has_children = node.has_children;
            built.count = node.count;
            Some(built)
        })
        .collect();
    let empty = served.is_some_and(|tree| tree.folders.is_empty() && tree.documents.is_empty());
    let none = match () {
        _ if !rows.is_empty() || served.is_none() || empty => None,
        _ if searching => Some(no_match(&state.search)),
        _ => Some(EMPTY_FOLDER.to_owned()),
    };
    let folder = match &state.at {
        Some(Item::Folder(id)) => tree::folder(tree, id).map(|held| {
            let (folders, documents) = tree::counts(tree, &held.id);
            let children = tree::contents(tree, Some(&held.id))
                .into_iter()
                .filter_map(|item| row(tree, item, false))
                .collect();
            FolderView {
                id: held.id.clone(),
                name: held.name.clone(),
                parent: held.parent.clone(),
                words: counts_words(folders, documents),
                children,
            }
        }),
        _ => None,
    };
    let document = match &state.at {
        Some(Item::Document(id)) => Some(document(state, feed, tree, &project, id, form)),
        _ => None,
    };
    let crumbs = crumbs(tree, state, document.as_ref());
    let collapsible = tree::collapsible_folders(tree);
    Page {
        project: Some(project),
        target: Some(target),
        status: Some(status),
        empty,
        crumbs,
        here,
        rows,
        none,
        searching,
        folder,
        document,
        folder_count: tree.folders.len(),
        doc_count: tree.documents.len(),
        collapsible,
        places: tree::destinations(tree),
        types: tree::type_suggestions(Some(tree), ""),
        ..Page::default()
    }
}

fn counts_words(folders: usize, documents: usize) -> String {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    match (folders, documents) {
        (0, 0) => "empty".into(),
        (0, d) => plural(d, "document", "documents"),
        (f, 0) => plural(f, "folder", "folders"),
        (f, d) => format!(
            "{}, {}",
            plural(f, "folder", "folders"),
            plural(d, "document", "documents")
        ),
    }
}

fn row(tree: &DocumentTree, item: Item, searching: bool) -> Option<Row> {
    let place = |folder: Option<&str>| {
        let path = tree::path_words(tree, folder);
        if path.is_empty() {
            ROOT.to_owned()
        } else {
            format!("{ROOT} › {path}")
        }
    };
    match &item {
        Item::Folder(id) => {
            let held = tree::folder(tree, id)?;
            let (folders, documents) = tree::counts(tree, id);
            let mut words = counts_words(folders, documents);
            if searching {
                words = format!("{words} · in {}", place(held.parent.as_deref()));
            }
            Some(Row {
                id: format!("doc-folder-{id}"),
                title: held.name.clone(),
                kind: "folder".into(),
                label: format!("Folder {}, {words}", held.name),
                words,
                item,
                depth: 0,
                expanded: true,
                has_children: folders + documents > 0,
                count: folders + documents,
            })
        }
        Item::Document(id) => {
            let held = tree::document(tree, id)?;
            let mut words = held.description.clone().unwrap_or_default();
            if searching {
                let at = format!("in {}", place(held.folder.as_deref()));
                words = if words.is_empty() {
                    at
                } else {
                    format!("{words} · {at}")
                };
            }
            Some(Row {
                id: format!("doc-{id}"),
                title: held.title.clone(),
                kind: held.doc_type.clone(),
                label: format!("{} {}, {}", held.doc_type, held.title, words),
                words,
                item,
                depth: 0,
                expanded: false,
                has_children: false,
                count: held.revision as usize,
            })
        }
    }
}

/// Root › folder › subfolder (› document): the folder in view, or the open document's folder
/// (from the tree, else from the path its detail names).
fn crumbs(tree: &DocumentTree, state: &State, document: Option<&DocView>) -> Vec<Crumb> {
    let mut crumbs = vec![Crumb {
        label: ROOT.to_owned(),
        to: None,
        current: false,
    }];
    let folder = match (&state.at, document) {
        (Some(Item::Document(_)), Some(document)) => document.folder.clone(),
        _ => state.here(tree),
    };
    crumbs.extend(
        tree::chain(tree, folder.as_deref())
            .into_iter()
            .map(|held| Crumb {
                label: held.name.clone(),
                to: Some(Item::Folder(held.id.clone())),
                current: false,
            }),
    );
    if let Some(document) = document {
        crumbs.push(Crumb {
            label: document.title.clone(),
            to: Some(Item::Document(document.id.clone())),
            current: false,
        });
    }
    if let Some(last) = crumbs.last_mut() {
        last.current = true;
    }
    crumbs
}

/// The catalog row of `reference` as corrald resolved it, else one made from the reference
/// alone: the content is then told by its own bytes, as the finder tells it.
fn artifact_of(feed: &Feed, reference: &str, title: &str, at: jiff::Timestamp) -> Artifact {
    let citation = DetailRef::Citation {
        reference: reference.to_owned(),
    };
    if let Some(DetailBody::Citation(found)) = feed.detail(&citation).and_then(|c| c.body()) {
        return found.artifact.clone();
    }
    let parsed = Reference::parse(reference);
    let (task, id) = reference.split_once(':').unwrap_or((reference, ""));
    Artifact {
        task: parsed.map_or(task, Reference::task).to_owned(),
        id: id
            .split('#')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or_default(),
        sha256: String::new(),
        bytes: 0,
        kind: ArtifactKind::Report,
        title: title.to_owned(),
        at,
        by: Actor::Owner,
        project: None,
        run: None,
        replaces: None,
        replaced_by: None,
        revision: None,
        revision_project: None,
        description: None,
        featured: false,
    }
}

fn document(
    state: &State,
    feed: &Feed,
    tree: &DocumentTree,
    project: &str,
    id: &str,
    form: Form,
) -> DocView {
    let target = document_target(project, id);
    let detail = served_document(feed, project, id);
    let status = status_of(feed, &target, detail.is_some());
    // A held detail authorizes nothing by itself: corrald checks a revision's source and links
    // against the project when it serves the detail, so they open only from a reply that is
    // current (not invalidated by a task change, not being read again, not failed).
    let fresh = feed
        .detail(&target)
        .is_some_and(|cache| !cache.loading && !cache.stale && cache.error.is_none());
    let held = detail
        .map(|detail| &detail.document)
        .or_else(|| tree::document(tree, id));
    let title = held.map_or_else(|| id.to_owned(), |held| held.title.clone());
    let current = held.map_or(0, |held| held.revision);
    let revisions = detail
        .map(|detail| detail.revisions.as_slice())
        .unwrap_or_default();
    let shown_number = state.revision.unwrap_or(current);
    let shown = revisions
        .iter()
        .find(|revision| revision.number == shown_number);
    // A History receipt can name a revision newer than the cached detail. Never fall through
    // to the cached head; the address and content must continue to name the requested revision.
    let missing_pin = state.revision.is_some() && shown.is_none();
    let status = if missing_pin {
        match status {
            Status::Unavailable(why) | Status::Stale(why) => Status::Unavailable(why),
            _ if fresh && detail.is_some() => {
                Status::Unavailable(format!("revision {shown_number} was not returned"))
            }
            _ => Status::Loading,
        }
    } else {
        status
    };
    // The source comes only from the document's own detail, which corrald checks against the
    // project when it is read: a tree row (perhaps older) never opens one. A source whose
    // task moved to another project is withheld there and never read or opened from here.
    let source = match shown {
        Some(revision) => Some((revision.artifact.as_str(), revision.withheld)),
        None if !missing_pin => {
            detail.map(|detail| (detail.document.artifact.as_str(), detail.document.withheld))
        }
        None => None,
    };
    let (artifact, withheld) = source.filter(|_| fresh).unwrap_or_default();
    let artifact = if withheld { "" } else { artifact }.to_owned();
    let folder = held
        .and_then(|held| held.folder.clone())
        .or_else(|| detail.and_then(|detail| detail.path.last().map(|folder| folder.id.clone())));
    let place = match detail {
        Some(detail) if !detail.path.is_empty() => detail
            .path
            .iter()
            .map(|folder| folder.name.as_str())
            .collect::<Vec<_>>()
            .join(" › "),
        _ => tree::path_words(tree, folder.as_deref()),
    };
    let mut facts = vec![("ID", id.to_owned())];
    if let Some(held) = held {
        facts.push(("Type", held.doc_type.clone()));
        facts.push((
            super::PLACE,
            if place.is_empty() {
                ROOT.to_owned()
            } else {
                format!("{ROOT} › {place}")
            },
        ));
        facts.push(("Updated", when::when_at(held.updated, feed)));
    }
    let rows = revisions
        .iter()
        .map(|revision| RevisionRow {
            number: revision.number,
            id: format!("doc-rev-{}", revision.number),
            artifact: revision.artifact.clone(),
            words: format!(
                "Revision {} · {} · {} by {}",
                revision.number,
                if revision.withheld {
                    WITHHELD_SOURCE
                } else {
                    revision.artifact.as_str()
                },
                when::when_at(revision.at, feed),
                crate::model::review::actor(revision.by)
            ),
            note: revision.note.clone(),
            current: revision.number == current,
            shown: revision.number == shown_number,
        })
        .collect();
    let links = shown
        .filter(|_| fresh)
        .map(|revision| revision.links.clone())
        .unwrap_or_default();
    if let Some(left) = shown
        .map(|revision| revision.withheld_links)
        .filter(|n| *n > 0)
    {
        facts.push((
            "Links elsewhere",
            format!("{left} moved to another project"),
        ));
    }
    let at = held.map_or(jiff::Timestamp::UNIX_EPOCH, |held| held.updated);
    let row = artifact_of(feed, &artifact, &title, at);
    let content_target = DetailRef::DocumentSource {
        project: project.to_owned(),
        id: id.to_owned(),
        revision: shown_number,
    };
    let content = if withheld {
        Content {
            body: content::Body::Facts(WITHHELD_SOURCE),
            cut: None,
        }
    } else if missing_pin && matches!(status, Status::Unavailable(_)) {
        Content {
            body: content::Body::Facts("Source unavailable for this revision"),
            cut: None,
        }
    } else if artifact.is_empty() {
        Content {
            body: content::Body::Loading,
            cut: None,
        }
    } else {
        content::content_at(feed, &content_target, &row, &artifact, form, true)
    };
    DocView {
        id: id.to_owned(),
        doc_type: held.map(|held| held.doc_type.clone()).unwrap_or_default(),
        description: held.and_then(|held| held.description.clone()),
        folder,
        target,
        status,
        current,
        revision: shown_number,
        older: shown.is_some() && shown_number != current,
        artifact: artifact.clone(),
        facts,
        revisions: rows,
        tasks: links.tasks,
        evidence: links.evidence,
        lenses: links.lenses,
        content_target,
        content,
        link: format!("/{}", super::link(project, id, state.revision)),
        title,
    }
}
