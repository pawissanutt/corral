use corral_types::{Actor, DocumentLinks, DocumentOp};

use crate::{ArtifactKind, Engine, as_refusal, config::Project};

#[path = "project_placement_tests.rs"]
mod placement;

fn engine() -> (tempfile::TempDir, Engine) {
    let root = crate::tests::tempdir();
    let mut engine = Engine::init(root.path(), None).unwrap();
    engine.actor = Actor::Owner;
    for name in ["project", "other"] {
        engine.config.projects.insert(
            name.into(),
            Project {
                path: name.into(),
                ..Default::default()
            },
        );
    }
    let mut a = crate::tests::task("T-001");
    a.project = Some("project".into());
    engine.store.insert_task(&a).unwrap();
    let mut b = crate::tests::task("T-002");
    b.project = Some("other".into());
    engine.store.insert_task(&b).unwrap();
    (root, engine)
}

fn attach(engine: &Engine, owner: &str, text: &str) -> String {
    let path = engine.root.join(format!("{text}.md"));
    std::fs::write(&path, text).unwrap();
    engine
        .add_artifact(owner, &path, ArtifactKind::Report, None)
        .unwrap()
        .reference()
}

fn apply(engine: &Engine, op: DocumentOp) -> String {
    engine.apply_document(op).unwrap()
}

fn refused(engine: &Engine, op: DocumentOp) -> String {
    let error = engine.apply_document(op).unwrap_err();
    as_refusal(&error)
        .unwrap_or_else(|| panic!("not a refusal: {error:?}"))
        .reason
        .clone()
}

fn folder(engine: &Engine, project: &str, parent: Option<&str>, name: &str) -> String {
    apply(
        engine,
        DocumentOp::FolderCreate {
            project: project.into(),
            parent: parent.map(Into::into),
            name: name.into(),
        },
    )
}

fn publish(project: &str, folder: Option<&str>, artifact: &str) -> DocumentOp {
    DocumentOp::Publish {
        project: project.into(),
        folder: folder.map(Into::into),
        title: "Rollout findings".into(),
        doc_type: "Report".into(),
        artifact: artifact.into(),
        description: Some("What the routing audit found".into()),
        links: DocumentLinks {
            tasks: vec!["T-001".into()],
            evidence: Vec::new(),
            lenses: vec!["submit-work".into()],
        },
    }
}

#[test]
fn moving_and_renaming_keep_the_document_link_and_each_revision_its_exact_source() {
    let (_root, engine) = engine();
    let first = attach(&engine, "T-001", "first");
    // Attaching an artifact alone publishes nothing.
    assert!(
        engine
            .document_tree("project")
            .unwrap()
            .documents
            .is_empty()
    );
    let routing = folder(&engine, "project", None, "Task routing");
    let id = apply(&engine, publish("project", Some(&routing), &first));
    let second = attach(&engine, "project", "second");
    apply(
        &engine,
        DocumentOp::Revise {
            project: "project".into(),
            document: id.clone(),
            artifact: second.clone(),
            note: Some("Rollout complete".into()),
            base: Some(1),
            links: DocumentLinks::default(),
        },
    );
    let archive = folder(&engine, "project", None, "Archive");
    apply(
        &engine,
        DocumentOp::Move {
            project: "project".into(),
            document: id.clone(),
            folder: Some(archive.clone()),
        },
    );
    apply(
        &engine,
        DocumentOp::Rename {
            project: "project".into(),
            document: id.clone(),
            title: Some("Routing audit".into()),
            doc_type: None,
            description: None,
        },
    );
    apply(
        &engine,
        DocumentOp::FolderMove {
            project: "project".into(),
            folder: archive.clone(),
            parent: Some(routing.clone()),
        },
    );
    let detail = engine.document_detail("project", &id).unwrap().unwrap();
    assert_eq!(detail.document.title, "Routing audit");
    assert_eq!(detail.document.doc_type, "report");
    assert_eq!(detail.document.folder.as_deref(), Some(archive.as_str()));
    assert_eq!(
        detail
            .path
            .iter()
            .map(|f| f.id.as_str())
            .collect::<Vec<_>>(),
        [routing.as_str(), archive.as_str()]
    );
    assert_eq!(
        detail
            .revisions
            .iter()
            .map(|r| (r.number, r.artifact.as_str()))
            .collect::<Vec<_>>(),
        [(2, second.as_str()), (1, first.as_str())]
    );
    assert_eq!(detail.revisions[1].links.tasks, ["T-001"]);
    assert_eq!(detail.document.artifact, second);
    // A retried revision or a stale base never adds a revision.
    let stale = DocumentOp::Revise {
        project: "project".into(),
        document: id.clone(),
        artifact: attach(&engine, "project", "third"),
        note: None,
        base: Some(1),
        links: DocumentLinks::default(),
    };
    assert!(refused(&engine, stale).contains("revision 2"));
    assert!(refused(&engine, publish("project", None, &first)).contains(&id));
    // A zero-padded spelling names the same artifact and is refused the same way.
    let padded = first.replace(':', ":0");
    assert!(refused(&engine, publish("project", None, &padded)).contains(&id));
}

#[test]
fn folder_moves_refuse_cycles() {
    let (_root, engine) = engine();
    let top = folder(&engine, "project", None, "Top");
    let child = folder(&engine, "project", Some(&top), "Child");
    for parent in [&top, &child] {
        let reason = refused(
            &engine,
            DocumentOp::FolderMove {
                project: "project".into(),
                folder: top.clone(),
                parent: Some(parent.clone()),
            },
        );
        assert!(reason.contains("into itself"), "{reason}");
    }
}

#[test]
fn documents_never_cross_project_boundaries() {
    let (_root, engine) = engine();
    let theirs = folder(&engine, "other", None, "Theirs");
    let mut theirs_published = publish("other", None, &attach(&engine, "T-002", "b"));
    if let DocumentOp::Publish { links, .. } = &mut theirs_published {
        *links = DocumentLinks::default();
    }
    let their_doc = apply(&engine, theirs_published);
    let ours = attach(&engine, "T-001", "a");
    // Another project's artifact, folder, task, document and evidence are refused.
    refused(
        &engine,
        publish("project", None, &attach(&engine, "other", "c")),
    );
    refused(&engine, publish("project", Some(&theirs), &ours));
    let mut linked = publish("project", None, &ours);
    if let DocumentOp::Publish { links, .. } = &mut linked {
        links.tasks = vec!["T-002".into()];
    }
    refused(&engine, linked);
    refused(
        &engine,
        DocumentOp::Move {
            project: "project".into(),
            document: their_doc.clone(),
            folder: None,
        },
    );
    assert!(
        engine
            .document_detail("project", &their_doc)
            .unwrap()
            .is_none()
    );
    assert!(engine.document_tree("project").unwrap().folders.is_empty());
    assert!(
        engine
            .document_detail("other", &their_doc)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_task_moved_to_another_project_takes_its_sources_and_links_out_of_documents() {
    let (_root, engine) = engine();
    let source = attach(&engine, "T-001", "moving");
    let kept = attach(&engine, "project", "kept");
    let mut op = publish("project", None, &source);
    if let DocumentOp::Publish { links, .. } = &mut op {
        links.evidence = vec![source.clone(), kept.clone()];
    }
    let id = apply(&engine, op);
    engine
        .edit_task(
            "T-001",
            crate::TaskEdit {
                project: Some(Some("other".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let tree = engine.document_tree("project").unwrap();
    assert!(tree.documents[0].withheld && tree.documents[0].artifact.is_empty());
    let detail = engine.document_detail("project", &id).unwrap().unwrap();
    assert!(detail.document.withheld && detail.document.artifact.is_empty());
    let revision = &detail.revisions[0];
    assert!(revision.withheld && revision.artifact.is_empty());
    assert!(revision.links.tasks.is_empty());
    assert_eq!(revision.links.evidence, [kept]);
    assert_eq!(revision.withheld_links, 2);
    // The stored revision keeps its exact reference: moving the task back restores it.
    engine
        .edit_task(
            "T-001",
            crate::TaskEdit {
                project: Some(Some("project".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let detail = engine.document_detail("project", &id).unwrap().unwrap();
    assert_eq!(detail.revisions[0].artifact, source);
    assert_eq!(detail.revisions[0].withheld_links, 0);
}

#[test]
fn only_the_owner_curates_documents() {
    let (_root, mut engine) = engine();
    engine.actor = Actor::Agent;
    let reason = refused(
        &engine,
        DocumentOp::FolderCreate {
            project: "project".into(),
            parent: None,
            name: "Reports".into(),
        },
    );
    assert!(reason.contains("owner"), "{reason}");
}
