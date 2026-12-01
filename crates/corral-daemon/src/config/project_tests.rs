use super::*;
use crate::tests::Fixture;
use corral_engine::{NewTask, Op, Status};

#[test]
fn stale_project_registration_cannot_replace_a_newer_settings_save() {
    let fixture = Fixture::with_repository();
    let shared = fixture.shared();
    let path = shared.root().join(".corral-next/corral.toml");
    std::fs::write(path, "# initial board\n[limits]\nrunning = 4\n").unwrap();
    let snapshot = super::super::get(shared).unwrap();
    let (_, candidate) = prepare(
        shared.root(),
        snapshot.clone(),
        ProjectAdd {
            key: "site".into(),
            path: "repo".into(),
            base: None,
            gate: vec![],
            reviewer: None,
            profile: None,
        },
    )
    .unwrap();
    let newer = super::super::put(
        shared,
        ConfigDocument {
            toml: "# concurrent owner edit\n[limits]\nrunning = 9\n".into(),
            revision: snapshot.revision,
            files: vec![],
        },
    )
    .unwrap();
    let error = super::super::save(shared, candidate.unwrap(), Some("site")).unwrap_err();
    assert!(error.is::<super::super::StaleRevision>());
    assert_eq!(super::super::get(shared).unwrap(), newer);
}

#[test]
fn project_registration_cannot_reactivate_ready_tasks_on_an_orphaned_key() {
    let fixture = Fixture::with_repository();
    let shared = fixture.shared();
    let engine = shared.engine().unwrap();
    let task = engine
        .apply(
            Op::New {
                task: NewTask {
                    title: "Waiting for a project".into(),
                    project: Some("demo".into()),
                    status: Status::Ready,
                    ..NewTask::default()
                },
            },
            false,
        )
        .unwrap()
        .task
        .unwrap();
    let old = super::super::get(shared).unwrap();
    let without_project = super::super::put(
        shared,
        ConfigDocument {
            toml: "[defaults]\nauto_dispatch = true\n".into(),
            revision: old.revision,
            files: vec![],
        },
    )
    .unwrap();
    let error = add(
        shared,
        ProjectAdd {
            key: "demo".into(),
            path: "repo".into(),
            base: None,
            gate: vec![],
            reviewer: None,
            profile: None,
        },
    )
    .unwrap_err();
    assert!(
        corral_engine::as_refusal(&error)
            .unwrap()
            .reason
            .contains("open tasks")
    );
    assert_eq!(super::super::get(shared).unwrap(), without_project);
    assert_eq!(
        engine.store.require_task(&task.id).unwrap().status,
        Status::Ready
    );
}

#[test]
fn project_registration_refuses_to_trigger_facts_provider_rebuilds() {
    let fixture = Fixture::with_repository();
    let shared = fixture.shared();
    let path = shared.root().join(".corral-next/corral.toml");
    // A provider for all projects could run in the new checkout, and a scoped one
    // could be restarted for an existing map when the config fingerprint changes.
    for scope in ["", "projects = ['existing']\n"] {
        let before = format!(
            "[projects.existing]\npath = '.'\n[extensions.probe]\nfacts = './facts.sh'\n{scope}"
        );
        std::fs::write(&path, &before).unwrap();
        let error = add(
            shared,
            ProjectAdd {
                key: "site".into(),
                path: "repo".into(),
                base: None,
                gate: vec![],
                reviewer: None,
                profile: None,
            },
        )
        .unwrap_err();
        assert!(
            corral_engine::as_refusal(&error)
                .unwrap()
                .reason
                .contains("Facts provider")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }
}
