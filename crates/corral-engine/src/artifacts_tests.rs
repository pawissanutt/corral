use std::fs;

use super::scan::scan_globs;
use crate::{
    ArtifactKind, Engine,
    artifacts::{ArtifactFilter, ArtifactNote},
    as_refusal,
    events::EventKind,
    tasks::NewTask,
};

#[test]
fn stored_artifacts_with_unclassified_kinds_decode_as_legacy() {
    let root = crate::tests::tempdir();
    let engine = Engine::init(root.path(), None).unwrap();
    let task = "T-001";
    engine.store.insert_task(&crate::tests::task(task)).unwrap();
    for (id, stored_kind) in
        (1u32..).zip([None, Some(serde_json::Value::Null), Some("design".into())])
    {
        let mut document = serde_json::json!({
            "task": task, "id": id, "sha256": "unused", "bytes": 0,
            "title": "Old artifact", "at": "2026-01-01T00:00:00Z", "by": "owner"
        });
        if let Some(kind) = stored_kind {
            document["kind"] = kind;
        }
        engine
            .store
            .connection
            .execute(
                "INSERT INTO artifacts(task,ordinal,sha256,document) VALUES(?1,?2,'unused',?3)",
                rusqlite::params![task, id, document.to_string()],
            )
            .unwrap();
    }
    // Simulate a store last opened by a writer without project libraries.
    engine
        .store
        .connection
        .execute_batch("DROP VIEW artifact_catalog; DROP TABLE project_artifacts;")
        .unwrap();
    let store = crate::Store::open_read_only(&engine.state_dir.join("corral.db")).unwrap();
    let artifacts = store.list_artifacts(Some(task)).unwrap();
    assert_eq!(artifacts.len(), 3);
    for artifact in &artifacts {
        assert_eq!(artifact.kind, ArtifactKind::Legacy);
    }
    assert_eq!(
        store.get_artifact("T-001:1").unwrap().as_ref(),
        artifacts.first()
    );
    assert_eq!(
        store
            .artifacts_before(
                ArtifactFilter {
                    all: true,
                    ..Default::default()
                },
                None,
                1
            )
            .unwrap()[0]
            .reference(),
        "T-001:3"
    );
}

#[test]
fn artifact_deliverables_filter_before_limiting_and_accept_older_rows() {
    let root = crate::tests::tempdir();
    let engine = Engine::init(root.path(), None).unwrap();
    let task = "T-001";
    let store = &engine.store;
    store.insert_task(&crate::tests::task(task)).unwrap();
    for (id, kind) in [(1, "reference"), (2, "report")] {
        let document = serde_json::json!({
            "task": task, "id": id, "sha256": "unused", "bytes": 0, "kind": kind,
            "title": kind, "at": "2026-01-01T00:00:00Z", "by": "owner"
        });
        store
            .connection
            .execute(
                "INSERT INTO artifacts(task,ordinal,sha256,document) VALUES(?1,?2,'unused',?3)",
                rusqlite::params![task, id, document.to_string()],
            )
            .unwrap();
    }
    let limit = 3;
    for _ in 0..=limit {
        engine
            .add_artifact_bytes(task, b"log", ArtifactKind::Evidence, "Routine evidence")
            .unwrap();
    }
    let file = root.path().join("comparison.png");
    fs::write(&file, b"comparison").unwrap();
    let featured = engine
        .add_artifact_noted(
            task,
            &file,
            ArtifactKind::Evidence,
            None,
            None,
            ArtifactNote {
                description: Some("  Side-by-side comparison  "),
                featured: true,
            },
        )
        .unwrap();

    let filter = ArtifactFilter {
        deliverables: true,
        ..Default::default()
    };
    let page = store.artifacts_before(filter, None, limit).unwrap();
    assert_eq!(
        page.iter().map(|row| row.id).collect::<Vec<_>>(),
        [featured.id, 2, 1]
    );
    assert!(page[0].featured);
    assert_eq!(
        page[0].description.as_deref(),
        Some("Side-by-side comparison")
    );
    assert!(
        page[1..]
            .iter()
            .all(|row| !row.featured && row.description.is_none())
    );

    let evidence = ArtifactFilter {
        kind: Some("evidence"),
        ..filter
    };
    let page = store.artifacts_before(evidence, None, limit).unwrap();
    assert_eq!(
        page.iter().map(|row| row.id).collect::<Vec<_>>(),
        [featured.id]
    );
    let page = store
        .artifacts_before(
            ArtifactFilter {
                all: true,
                ..evidence
            },
            None,
            limit,
        )
        .unwrap();
    assert_eq!(page.len(), limit);

    let events = store.list_events(task).unwrap();
    assert!(events[0].detail.get("featured").is_none());
    assert!(events[0].detail.get("description").is_none());
    let detail = &events.last().unwrap().detail;
    assert_eq!(detail["description"], "Side-by-side comparison");
    assert_eq!(detail["featured"], true);
}

#[test]
fn tool_output_is_recorded_once_per_run_and_name() {
    let root = crate::tests::tempdir();
    let engine = Engine::init(root.path(), None).unwrap();
    engine
        .store
        .insert_task(&crate::tests::task("T-001"))
        .unwrap();
    engine
        .store
        .insert_run(&crate::tests::run("T-001", "R1"))
        .unwrap();
    engine
        .store
        .insert_run(&crate::tests::run("T-001", "R2"))
        .unwrap();
    engine
        .record_tool_output("T-001", "R1", "context", b"first")
        .unwrap();
    engine
        .record_tool_output("T-001", "R1", "context", b"second")
        .unwrap();
    engine
        .record_tool_output("T-001", "R2", "context", b"other run")
        .unwrap();
    let artifacts = engine.list_artifacts(Some("T-001")).unwrap();
    assert_eq!(artifacts.len(), 2);
    assert_eq!(
        engine.show_artifact(&artifacts[0].reference()).unwrap(),
        b"first"
    );
    let catalog = engine
        .store
        .artifacts_before(
            ArtifactFilter {
                all: true,
                ..Default::default()
            },
            None,
            10,
        )
        .unwrap();
    assert!(catalog.iter().any(|a| a.run.as_deref() == Some("R1")));
    assert!(catalog.iter().any(|a| a.run.as_deref() == Some("R2")));
}

#[test]
fn markdown_sections_return_exact_source_and_explain_missing_sections() {
    let root = crate::tests::tempdir();
    let engine = Engine::init(root.path(), None).unwrap();
    let task = "T-012";
    engine.store.insert_task(&crate::tests::task(task)).unwrap();
    let fact = "## 4. Fact model\r\n\r\n```md\r\n# Not a heading\r\n```\r\n\r\n### *Detail*\r\nmore\r\n\r\n";
    let quote = "> ## Quoted section\r\n>\r\n> quoted text\r\n>\r\n> ```md\r\n> # Not a heading either\r\n> ```\r\n\r\n";
    let item = "- ## List section\r\n\r\n  list text\r\n\r\n";
    let last = "Last topic\r\n----------\r\nend\r\n";
    let markdown = format!("# Start\r\n\r\n{fact}{quote}{item}{last}");
    let artifact = engine
        .add_artifact_bytes(
            task,
            markdown.as_bytes(),
            ArtifactKind::Reference,
            "Custom title",
        )
        .unwrap();
    let reference = artifact.reference();
    for (section, expected) in [
        ("4-fact-model", fact),
        ("quoted-section", quote),
        ("list-section", item),
        ("last-topic", last),
    ] {
        assert_eq!(
            engine
                .show_artifact(&format!("{reference}#{section}"))
                .unwrap(),
            expected.as_bytes()
        );
    }
    assert_eq!(
        engine.show_artifact(&reference).unwrap(),
        markdown.as_bytes()
    );
    let unknown = engine
        .show_artifact(&format!("{reference}#missing"))
        .unwrap_err()
        .to_string();
    assert!(
        unknown.contains("start, 4-fact-model, detail, quoted-section, list-section, last-topic"),
        "{unknown}"
    );
    for (title, kind, bytes) in [
        (
            "gate output",
            ArtifactKind::Log,
            b"# Setup\ncommand failed\n".as_slice(),
        ),
        (
            "setup.sh",
            ArtifactKind::Reference,
            b"# Setup\necho hello\n",
        ),
        (
            "Setup script",
            ArtifactKind::Reference,
            b"#!/bin/sh\n# Setup\necho hello\n",
        ),
    ] {
        let artifact = engine.add_artifact_bytes(task, bytes, kind, title).unwrap();
        let error = engine
            .show_artifact(&format!("{}#setup", artifact.reference()))
            .unwrap_err()
            .to_string();
        assert!(error.contains("not Markdown"), "{error}");
    }
}

#[test]
fn markdown_sections_use_the_attached_source_format_after_reopen() {
    let root = crate::tests::tempdir();
    let engine = Engine::init(root.path(), None).unwrap();
    let task = "T-012";
    engine.store.insert_task(&crate::tests::task(task)).unwrap();
    // Identical bytes can be Markdown or a configuration file; format belongs to
    // the attachment, not the content hash or the chosen display title.
    let bytes = b"# Configuration\nsetting = true\n";
    let attach = |filename, title| {
        let path = root.path().join(filename);
        fs::write(&path, bytes).unwrap();
        engine
            .add_artifact(task, &path, ArtifactKind::Reference, Some(title))
            .unwrap()
    };
    let design = attach("design.md", "Design.rev");
    let settings = attach("settings.toml", "Runtime settings");
    attach("settings.toml", "design.md"); // Same display title and bytes as the upcoming scan.
    assert_eq!(design.sha256, settings.sha256);
    drop(engine);
    let engine = Engine::open(root.path()).unwrap();
    let section = |artifact: &crate::Artifact| format!("{}#configuration", artifact.reference());
    assert_eq!(engine.show_artifact(&section(&design)).unwrap(), bytes);
    let error = engine
        .show_artifact(&section(&settings))
        .unwrap_err()
        .to_string();
    assert!(error.contains("not Markdown"), "{error}");
    // The served hint is the attachment's, whatever its display title says.
    assert_eq!(
        engine.artifact_source_format(&design).unwrap(),
        Some("markdown")
    );
    assert_eq!(
        engine.artifact_source_format(&settings).unwrap(),
        Some("other")
    );

    let path = root.path().join("design.md");
    for _ in 0..2 {
        engine
            .store
            .transaction(|store| {
                engine.add_scanned_artifact_in(store, engine.artifact_target(task, None), &path)
            })
            .unwrap();
    }
    let artifacts = engine.list_artifacts(Some(task)).unwrap();
    assert_eq!(artifacts.len(), 4, "scan adds the Markdown record once");
    assert_eq!(
        engine.show_artifact(&section(&artifacts[3])).unwrap(),
        bytes
    );
}

#[test]
fn artifact_replacement_refuses_stale_reference_and_names_chain_tip() {
    let root = crate::tests::tempdir();
    let engine = Engine::init(root.path(), None).unwrap();
    let store = &engine.store;
    let task = "T-001";
    let other = "T-002";
    for id in [task, other] {
        store.insert_task(&crate::tests::task(id)).unwrap();
    }
    let file = root.path().join("report.md");
    fs::write(&file, b"report").unwrap();
    let add = |owner: &str, replaces: Option<&str>| {
        engine.add_artifact_with_replacement(owner, &file, ArtifactKind::Report, None, replaces)
    };
    let first = add(task, None).unwrap();
    let middle = add(task, Some("T-001:01")).unwrap();
    let newest = add(task, Some(&middle.reference())).unwrap();
    assert_eq!(middle.replaces, Some(first.reference()));
    assert_eq!((first.id, middle.id, newest.id), (1, 2, 3));

    let error = add(task, Some(&first.reference())).unwrap_err();
    assert!(
        as_refusal(&error)
            .unwrap()
            .reason
            .contains(&newest.reference())
    );
    assert!(as_refusal(&add(task, Some("T-001:42")).unwrap_err()).is_some());
    assert!(as_refusal(&add(other, Some(&newest.reference())).unwrap_err()).is_some());

    let events = store.list_events(task).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[2].kind, EventKind::Artifact);
    assert_eq!(events[2].detail["replaces"], middle.reference());
    let catalog = store
        .artifacts_before(
            ArtifactFilter {
                all: true,
                ..Default::default()
            },
            None,
            3,
        )
        .unwrap();
    let original = catalog.iter().find(|a| a.id == first.id).unwrap();
    assert_eq!(original.replaced_by, Some(middle.reference()));
}

#[test]
fn artifact_add_list_show_size_and_glob_scan() {
    let root = crate::tests::tempdir();
    let mut engine = Engine::init(root.path(), None).unwrap();
    let task = engine
        .new_task(NewTask {
            title: "artifact".to_owned(),
            ..Default::default()
        })
        .unwrap();
    let file = root.path().join("report.html");
    fs::write(&file, b"report").unwrap();
    let artifact = engine
        .add_artifact(&task.id, &file, ArtifactKind::Report, None)
        .unwrap();
    assert_eq!(artifact.reference(), "T-001:1");
    assert_eq!(
        engine.show_artifact(&artifact.reference()).unwrap(),
        b"report"
    );
    let blob = engine
        .state_dir
        .join("blobs/sha256")
        .join(&artifact.sha256[..2])
        .join(&artifact.sha256[2..]);
    assert_eq!(fs::read(blob).unwrap(), b"report");
    assert_eq!(
        engine.list_artifacts(Some(&task.id)).unwrap(),
        std::slice::from_ref(&artifact)
    );
    assert_eq!(
        engine.list_artifacts(None).unwrap(),
        std::slice::from_ref(&artifact)
    );
    let second = engine
        .add_artifact_bytes(&task.id, b"report", ArtifactKind::Reference, "same bytes")
        .unwrap();
    assert_eq!(second.id, 2);
    assert_eq!(artifact.sha256, second.sha256);
    assert_eq!(
        engine
            .store
            .list_events(&task.id)
            .unwrap()
            .last()
            .unwrap()
            .kind,
        EventKind::Artifact
    );
    engine.config.artifacts.max_bytes = 3;
    assert!(
        as_refusal(
            &engine
                .add_artifact(&task.id, &file, ArtifactKind::Report, None)
                .unwrap_err()
        )
        .is_some()
    );
    assert!(
        as_refusal(
            &engine
                .add_artifact_bytes(&task.id, b"four", ArtifactKind::Report, "big")
                .unwrap_err()
        )
        .is_some()
    );
    fs::create_dir_all(root.path().join("docs/a/records")).unwrap();
    let record = root.path().join("docs/a/records/note.txt");
    fs::write(&record, b"note").unwrap();
    let scan = scan_globs(
        root.path(),
        &[
            "**/*report*.html".to_owned(),
            "docs/**/records/*".to_owned(),
            "./report.html".to_owned(),
        ],
        [
            "report.html".to_owned(),
            "docs/a/records/note.txt".to_owned(),
        ],
    )
    .unwrap();
    assert_eq!(scan, vec![record, file]);
    assert!(scan_globs(root.path(), &["../*".to_owned()], []).is_err());
    assert!(engine.show_artifact("T-001:999").is_err());
}
