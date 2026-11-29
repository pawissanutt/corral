use corral_engine::{ArtifactKind, Op};
use corral_protocol::detail::{DetailBody, DetailGet, DetailRef};
use corral_types::{DocumentLinks, DocumentOp};

use super::Fixture;
use crate::views::{NotFound, detail};

fn get(fixture: &Fixture, target: DetailRef) -> anyhow::Result<Option<DetailBody>> {
    detail(
        &fixture.shared,
        DetailGet {
            target,
            etag: None,
            page: None,
        },
    )
    .map(|reply| reply.body)
}

fn text(fixture: &Fixture, reference: &str) -> String {
    let Some(DetailBody::Artifact(page)) = get(
        fixture,
        DetailRef::Artifact {
            reference: reference.into(),
        },
    )
    .unwrap() else {
        panic!("expected artifact content");
    };
    page.content
}

/// The owner journey: publish, update, rename and move a report; its link still opens it,
/// and each revision opens its own original artifact.
#[test]
fn published_report_keeps_its_link_and_opens_each_revision_through_the_daemon() {
    let fixture = Fixture::new();
    fixture.project();
    let task = fixture.named_task("routing audit", Some("demo"));
    let engine = fixture.shared.engine().unwrap();
    let attach = |body: &str| {
        engine
            .add_artifact_bytes(&task, body.as_bytes(), ArtifactKind::Report, "audit.md")
            .unwrap()
            .reference()
    };
    let (first, second) = (attach("# Audit v1"), attach("# Audit v2"));
    let tree = |fixture: &Fixture| match get(
        fixture,
        DetailRef::Documents {
            project: "demo".into(),
        },
    )
    .unwrap()
    {
        Some(DetailBody::Documents(tree)) => tree,
        other => panic!("expected a document tree, got {other:?}"),
    };
    assert!(tree(&fixture).documents.is_empty() && tree(&fixture).folders.is_empty());

    let op = |op| fixture.apply(Op::Document(op));
    op(DocumentOp::FolderCreate {
        project: "demo".into(),
        parent: None,
        name: "Task routing".into(),
    });
    let folder = tree(&fixture).folders[0].id.clone();
    op(DocumentOp::Publish {
        project: "demo".into(),
        folder: None,
        title: "Rollout findings".into(),
        doc_type: "report".into(),
        artifact: first.clone(),
        description: None,
        links: DocumentLinks::default(),
    });
    let id = tree(&fixture).documents[0].id.clone();
    op(DocumentOp::Revise {
        project: "demo".into(),
        document: id.clone(),
        artifact: second.clone(),
        note: Some("rollout complete".into()),
        base: Some(1),
        links: DocumentLinks::default(),
    });
    op(DocumentOp::Rename {
        project: "demo".into(),
        document: id.clone(),
        title: Some("Routing audit".into()),
        doc_type: None,
        description: None,
    });
    op(DocumentOp::Move {
        project: "demo".into(),
        document: id.clone(),
        folder: Some(folder.clone()),
    });

    let Some(DetailBody::Document(document)) = get(
        &fixture,
        DetailRef::Document {
            project: "demo".into(),
            id: id.clone(),
        },
    )
    .unwrap() else {
        panic!("expected the document");
    };
    assert_eq!(document.document.folder.as_deref(), Some(folder.as_str()));
    assert_eq!(document.document.title, "Routing audit");
    let sources: Vec<_> = document
        .revisions
        .iter()
        .map(|revision| text(&fixture, &revision.artifact))
        .collect();
    assert_eq!(sources, ["# Audit v2", "# Audit v1"]);

    let elsewhere = get(
        &fixture,
        DetailRef::Document {
            project: "demo".into(),
            id: "D-999".into(),
        },
    )
    .unwrap_err();
    assert!(elsewhere.is::<NotFound>());
}
