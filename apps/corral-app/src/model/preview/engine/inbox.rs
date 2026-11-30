//! The Inbox operations on the sample's items, as corrald applies them: reading never changes
//! an outcome; a handoff is acknowledged; a question is refused with its task's next steps; a
//! document placement is accepted, redirected or dismissed (`decide`).

use corral_types::inbox::{InboxItem, InboxKind, InboxOutcome, InboxResolution};
use corral_types::placement::{
    PlacementDecision, PlacementDestination, PlacementResult, PlacementTarget,
};
use corral_types::{Actor, DocumentLinks, DocumentOp, Op};

use super::super::inbox::{items, keep};
use super::super::{ago, record};
use super::{Applied, Fail, refuse};
use crate::model::daemon::Feed;
use crate::model::documents::{served_tree, tree};

/// Applies an Inbox operation; None for any other.
pub(super) fn apply(feed: &mut Feed, op: &Op) -> Option<Applied> {
    Some(match op {
        Op::InboxRead { id, read } => read_item(feed, id, *read),
        Op::InboxAcknowledge { id } => acknowledge(feed, id),
        Op::InboxHandoff { .. } => Err(Fail::Unsupported(
            "Preview handoffs come from its sample; nothing was handed off".into(),
        )),
        Op::InboxProposePlacement { .. } => Err(Fail::Unsupported(
            "Preview proposals come from its sample; nothing was proposed".into(),
        )),
        Op::InboxDecidePlacement { id, decision } => decide(feed, id, decision),
        _ => return None,
    })
}

fn missing(id: &str) -> Fail {
    Fail::Missing(format!("inbox item {id} not found"))
}

fn read_item(feed: &mut Feed, id: &str, read: bool) -> Applied {
    let mut rows = items(feed);
    let now = ago(feed, 0);
    let item = rows
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| missing(id))?;
    item.read = if read { item.read.or(Some(now)) } else { None };
    keep(feed, rows);
    Ok(None)
}

fn acknowledge(feed: &mut Feed, id: &str) -> Applied {
    let mut rows = items(feed);
    let now = ago(feed, 0);
    let item = rows
        .iter_mut()
        .find(|item| item.id == id)
        .ok_or_else(|| missing(id))?;
    if item.kind != InboxKind::Handoff {
        let next = item
            .task
            .as_deref()
            .and_then(|task| record(feed, task))
            .and_then(|record| record.task.blocked)
            .map(|blocked| blocked.next)
            .unwrap_or_default();
        return Err(refuse(
            format!(
                "{id} is a required action: answer it through its task, not by acknowledging it"
            ),
            next,
        ));
    }
    if item.open() {
        item.outcome = Some(InboxOutcome {
            placement: None,
            resolution: InboxResolution::Acknowledged,
            at: now,
            by: Actor::Owner,
            seq: None,
            note: None,
        });
        keep(feed, rows);
    }
    Ok(None)
}

/// Decides a placement as the engine does, in one step: Dismiss records only the outcome;
/// Accept places the proposed target and Redirect the reviewed one, each refused unless the
/// library still holds that target exactly as it was seen. A refusal changes nothing.
fn decide(feed: &mut Feed, id: &str, decision: &PlacementDecision) -> Applied {
    let mut rows = items(feed);
    let now = ago(feed, 0);
    let at = rows
        .iter()
        .position(|item| item.id == id)
        .ok_or_else(|| missing(id))?;
    let item = rows[at].clone();
    if item.kind != InboxKind::DocumentPlacement {
        return Err(refuse(
            format!("{id} is not a document placement"),
            Vec::new(),
        ));
    }
    if !item.open() {
        return Err(refuse(format!("{id} was already decided"), Vec::new()));
    }
    let (resolution, target) = match decision {
        PlacementDecision::Dismiss => (InboxResolution::Dismissed, None),
        PlacementDecision::Accept => (InboxResolution::Accepted, item.placement.clone()),
        PlacementDecision::Redirect { target } => {
            (InboxResolution::Redirected, Some(target.clone()))
        }
    };
    let placement = match (resolution, target) {
        (InboxResolution::Dismissed, _) => None,
        (_, None) => {
            return Err(refuse(format!("{id} names no destination"), Vec::new()));
        }
        (_, Some(target)) => {
            let before = feed.details.clone();
            match place(feed, &item, &target) {
                Ok(placed) => Some(placed),
                Err(why) => {
                    feed.details = before;
                    return Err(refuse(why, Vec::new()));
                }
            }
        }
    };
    rows[at].outcome = Some(InboxOutcome {
        resolution,
        at: now,
        by: Actor::Owner,
        seq: None,
        note: None,
        placement,
    });
    keep(feed, rows);
    Ok(None)
}

/// Publishes or revises as `target` says, after checking it against the library now.
fn place(
    feed: &mut Feed,
    item: &InboxItem,
    target: &PlacementTarget,
) -> Result<PlacementResult, String> {
    let project = item
        .project
        .clone()
        .ok_or("the proposal names no project")?;
    let artifact = item
        .artifacts
        .first()
        .cloned()
        .ok_or("the proposal names no source artifact")?;
    let seen = served_tree(feed, &project)
        .cloned()
        .ok_or_else(|| format!("project {project} has no library"))?;
    if PlacementTarget::from_tree(&seen, target.destination.clone()).as_ref() != Some(target) {
        return Err(
            "the destination changed since it was reviewed; nothing was placed. Review it again and redirect"
                .into(),
        );
    }
    let (folders, documents) = tree::highest(&seen);
    let document = match &target.destination {
        PlacementDestination::Update { document, revision } => {
            super::super::documents::apply(
                feed,
                &DocumentOp::Revise {
                    project: project.clone(),
                    document: document.clone(),
                    artifact,
                    note: item.summary.clone(),
                    base: Some(*revision),
                    links: DocumentLinks::default(),
                },
            )?;
            document.clone()
        }
        PlacementDestination::Create { folder, new_folder } => {
            let folder = match new_folder {
                Some(name) => {
                    super::super::documents::apply(
                        feed,
                        &DocumentOp::FolderCreate {
                            project: project.clone(),
                            parent: folder.clone(),
                            name: name.clone(),
                        },
                    )?;
                    let made = served_tree(feed, &project).and_then(|now| {
                        now.folders
                            .iter()
                            .find(|held| tree::number(&held.id) > folders && held.parent == *folder)
                            .map(|held| held.id.clone())
                    });
                    Some(made.ok_or("the new folder was not made")?)
                }
                None => folder.clone(),
            };
            super::super::documents::apply(
                feed,
                &DocumentOp::Publish {
                    project: project.clone(),
                    folder,
                    title: item.title.clone(),
                    doc_type: "document".into(),
                    artifact: artifact.clone(),
                    description: None,
                    links: DocumentLinks::default(),
                },
            )?;
            served_tree(feed, &project)
                .and_then(|now| {
                    now.documents
                        .iter()
                        .find(|held| {
                            tree::number(&held.id) > documents && held.artifact == artifact
                        })
                        .map(|held| held.id.clone())
                })
                .ok_or("the new document was not made")?
        }
    };
    let now = served_tree(feed, &project).ok_or("the library was not kept")?;
    let held = tree::document(now, &document).ok_or("the placed document was not kept")?;
    Ok(PlacementResult {
        document: held.id.clone(),
        revision: held.revision,
        title: held.title.clone(),
        path: tree::chain(now, held.folder.as_deref())
            .into_iter()
            .cloned()
            .collect(),
    })
}
