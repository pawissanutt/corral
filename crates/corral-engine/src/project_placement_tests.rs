use corral_types::{
    Actor, DocumentLinks, DocumentOp, Op, TaskEdit,
    inbox::{InboxItem, InboxKind, InboxResolution, InboxView},
    placement::{NewPlacement, PlacementDecision, PlacementDestination, PlacementTarget},
};

use super::{apply, as_refusal, attach, engine, folder, publish};
use crate::Engine;

fn proposal(artifact: &str, destination: PlacementDestination) -> NewPlacement {
    NewPlacement {
        project: "project".into(),
        artifact: artifact.into(),
        title: "Routing review".into(),
        reason: "Update rollout findings".into(),
        destination,
    }
}

fn filing(engine: &Engine, proposal: NewPlacement) -> InboxItem {
    engine
        .apply(Op::InboxProposePlacement { proposal }, false)
        .unwrap()
        .inbox
        .unwrap()
}

fn decide(engine: &Engine, id: &str, decision: PlacementDecision) -> anyhow::Result<InboxItem> {
    Ok(engine
        .apply(
            Op::InboxDecidePlacement {
                id: id.to_owned(),
                decision,
            },
            false,
        )?
        .inbox
        .unwrap())
}

#[test]
fn placement_accept_creates_once_and_records_the_actual_new_folder_and_revision() {
    let (_root, mut engine) = engine();
    let parent = folder(&engine, "project", None, "Routing");
    let artifact = attach(&engine, "T-001", "audit");
    let before = engine.document_tree("project").unwrap();
    let list = |engine: &Engine, view| {
        engine
            .store
            .inbox_items(view, Some("project"), None, 10)
            .unwrap()
    };
    assert!(list(&engine, InboxView::ToReview).is_empty());

    engine.actor = Actor::Agent;
    let original = proposal(
        &artifact,
        PlacementDestination::Create {
            folder: Some(parent.clone()),
            new_folder: Some("Rollout".into()),
        },
    );
    let item = filing(&engine, original.clone());
    assert_eq!(item.kind, InboxKind::DocumentPlacement);
    assert_eq!(item.from, Actor::Agent);
    assert_eq!(item.artifacts.as_slice(), std::slice::from_ref(&artifact));
    let mut padded = original.clone();
    padded.artifact = artifact.replace(':', ":0");
    assert_eq!(filing(&engine, padded).id, item.id);
    assert_eq!(
        list(&engine, InboxView::ToReview),
        std::slice::from_ref(&item)
    );
    assert_eq!(engine.document_tree("project").unwrap(), before);
    assert!(decide(&engine, &item.id, PlacementDecision::Accept).is_err());

    engine.actor = Actor::Owner;
    assert!(engine.inbox_acknowledge(&item.id).is_err());
    let settled = decide(&engine, &item.id, PlacementDecision::Accept).unwrap();
    assert_eq!(
        decide(&engine, &item.id, PlacementDecision::Accept).unwrap(),
        settled
    );
    assert!(decide(&engine, &item.id, PlacementDecision::Dismiss).is_err());
    assert_eq!(filing(&engine, original), settled);
    assert!(list(&engine, InboxView::ToReview).is_empty());
    assert_eq!(
        list(&engine, InboxView::History),
        std::slice::from_ref(&settled)
    );
    let outcome = settled.outcome.unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Accepted);
    let result = outcome.placement.unwrap();
    assert_eq!(
        result
            .path
            .iter()
            .map(|folder| folder.name.as_str())
            .collect::<Vec<_>>(),
        ["Routing", "Rollout"]
    );
    let detail = engine
        .document_detail("project", &result.document)
        .unwrap()
        .unwrap();
    assert_eq!(detail.path, result.path);
    assert_eq!(detail.revisions.len(), 1);
    assert_eq!(detail.opens(result.revision, None), Some(artifact));
}

#[test]
fn placement_stale_update_needs_fresh_owner_redirect_to_the_reviewed_revision() {
    let (_root, engine) = engine();
    let old = attach(&engine, "T-001", "old");
    let new = attach(&engine, "project", "new");
    let between = attach(&engine, "project", "intermediate");
    let page = apply(&engine, publish("project", None, &old));
    let update = |revision| PlacementDestination::Update {
        document: page.clone(),
        revision,
    };
    let original = proposal(&new, update(1));
    let item = filing(&engine, original.clone());
    let tree = engine.document_tree("project").unwrap();
    let stale = PlacementTarget::from_tree(&tree, update(1)).unwrap();
    assert_eq!(item.placement, Some(stale.clone()));
    apply(
        &engine,
        DocumentOp::Revise {
            project: "project".into(),
            document: page.clone(),
            artifact: between.clone(),
            note: None,
            base: Some(1),
            links: DocumentLinks {
                tasks: vec!["T-001".into()],
                ..Default::default()
            },
        },
    );
    for decision in [
        PlacementDecision::Accept,
        PlacementDecision::Redirect { target: stale },
    ] {
        let error = decide(&engine, &item.id, decision).unwrap_err();
        assert!(as_refusal(&error).unwrap().reason.contains("revision 2"));
    }
    assert_eq!(filing(&engine, original), item);
    let tree = engine.document_tree("project").unwrap();
    assert_eq!(tree.documents[0].revision, 2);
    let target = PlacementTarget::from_tree(&tree, update(2)).unwrap();
    let decision = PlacementDecision::Redirect { target };
    let settled = decide(&engine, &item.id, decision.clone()).unwrap();
    assert_eq!(decide(&engine, &item.id, decision).unwrap(), settled);
    let outcome = settled.outcome.unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Redirected);
    let result = outcome.placement.unwrap();
    assert_eq!((result.document, result.revision), (page.clone(), 3));
    let detail = engine.document_detail("project", &page).unwrap().unwrap();
    assert_eq!(detail.document.title, "Rollout findings");
    assert_eq!(detail.revisions[0].links.tasks, ["T-001"]);
    assert_eq!(detail.opens(2, None), Some(between));
    assert_eq!(detail.opens(3, None), Some(new));
}

#[test]
fn placement_refuses_foreign_targets_and_moved_sources_and_dismisses_without_writing() {
    let (_root, engine) = engine();
    let artifact = attach(&engine, "T-001", "moving");
    let foreign = attach(&engine, "T-002", "foreign");
    let theirs = folder(&engine, "other", None, "Private");
    let create = |folder| PlacementDestination::Create {
        folder,
        new_folder: Some("Routed".into()),
    };
    assert!(
        engine
            .inbox_propose_placement(proposal(&foreign, create(None)))
            .is_err()
    );
    assert!(
        engine
            .inbox_propose_placement(proposal(&artifact, create(Some(theirs.clone()))))
            .is_err()
    );
    let item = filing(&engine, proposal(&artifact, create(None)));
    let before = engine.document_tree("project").unwrap();
    let other = engine.document_tree("other").unwrap();
    let target = PlacementTarget::from_tree(&other, create(Some(theirs))).unwrap();
    assert!(decide(&engine, &item.id, PlacementDecision::Redirect { target }).is_err());
    engine
        .edit_task(
            "T-001",
            TaskEdit {
                project: Some(Some("other".into())),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(decide(&engine, &item.id, PlacementDecision::Accept).is_err());
    assert_eq!(engine.store.inbox_item(&item.id).unwrap().unwrap(), item);
    let settled = decide(&engine, &item.id, PlacementDecision::Dismiss).unwrap();
    let outcome = settled.outcome.unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Dismissed);
    assert!(outcome.placement.is_none());
    assert_eq!(engine.document_tree("project").unwrap(), before);
    assert_eq!(engine.document_tree("other").unwrap(), other);
}

#[test]
fn placement_conflicts_on_changed_folder_and_rolls_back_a_failed_publish() {
    let (_root, engine) = engine();
    let parent = folder(&engine, "project", None, "Original folder");
    let artifact = attach(&engine, "T-001", "audit");
    let destination = PlacementDestination::Create {
        folder: Some(parent.clone()),
        new_folder: Some("Rollout".into()),
    };
    let item = filing(&engine, proposal(&artifact, destination.clone()));
    apply(
        &engine,
        DocumentOp::FolderRename {
            project: "project".into(),
            folder: parent,
            name: "Renamed folder".into(),
        },
    );
    let error = decide(&engine, &item.id, PlacementDecision::Accept).unwrap_err();
    assert!(
        as_refusal(&error)
            .unwrap()
            .reason
            .contains("Renamed folder")
    );
    apply(&engine, publish("project", None, &artifact));
    let before = engine.document_tree("project").unwrap();
    let target = PlacementTarget::from_tree(&before, destination).unwrap();
    let error = decide(&engine, &item.id, PlacementDecision::Redirect { target }).unwrap_err();
    assert!(
        as_refusal(&error)
            .unwrap()
            .reason
            .contains("already published")
    );
    assert_eq!(engine.document_tree("project").unwrap(), before);
    assert_eq!(engine.store.inbox_item(&item.id).unwrap().unwrap(), item);
}
