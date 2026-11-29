use super::*;
use crate::{
    SessionRef,
    config::{Harness, Profile},
    store::acp_initial::Initial,
};

fn opt_in(fixture: &mut Fixture, executable: &str) {
    fixture.engine.config.harnesses.insert(
        "worker-acp".into(),
        Harness {
            acp_argv: Some(vec![executable.into()]),
            ..Default::default()
        },
    );
    fixture.engine.config.profiles.insert(
        "worker-acp".into(),
        Profile {
            harness: "worker-acp".into(),
            ..Default::default()
        },
    );
    fixture
        .engine
        .config
        .projects
        .get_mut("project")
        .unwrap()
        .profile = Some("worker-acp".into());
}

#[test]
fn acp_oversize_initial_rolls_back_checkout_run_and_branch_without_launch() {
    let mut fixture = Fixture::new(&[]);
    opt_in(&mut fixture, "unused");
    let id = fixture.backlog("Oversized criterion");
    let task = fixture.task(&id);
    let mut edited = task.clone();
    edited.body = format!(
        "# Acceptance\n{}\nNever silently elide this criterion",
        "x".repeat(100 * 1024)
    );
    fixture.engine.store.update_task(&edited).unwrap();
    let error = fixture.engine.dispatch(&id, None, None, false).unwrap_err();
    assert!(error.to_string().contains("48 KiB"), "{error:#}");
    assert!(!fixture.branch_exists(&format!("corral/{id}")));
    assert!(!fixture.repo.join(".worktrees").join(&id).exists());
    assert!(
        !fixture
            .engine
            .state_dir
            .join("runs")
            .join(&id)
            .join("R1")
            .exists()
    );
    assert!(fixture.engine.store.list_runs(&id).unwrap().is_empty());
    assert!(fixture.events(&id, EventKind::Dispatched).is_empty());
    assert_eq!(fixture.task(&id), edited);
    assert!(fixture.runner.starts().is_empty());
}

#[test]
fn acp_unregistered_launch_reservation_fences_legacy_retry_before_checkout_edits() {
    let fixture = Fixture::new(&[]);
    let id = fixture.backlog("Uncertain ACP rollback");
    let run = fixture.dispatch(&id);
    fixture.engine.stop(&id).unwrap();
    let dir = fixture.engine.state_dir.join("runs").join(&id).join("R2");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join(crate::runner::acp::WORKER_INTENT_FILE),
        b"retained reservation",
    )
    .unwrap();
    let edited = run.worktree.join("file.txt");
    fs::write(&edited, "retain local changes").unwrap();
    let error = fixture.engine.retry(&id, None, true, None).unwrap_err();
    assert_eq!(
        as_refusal(&error).unwrap().reason,
        crate::runner::acp::UNCONFIRMED_WRITER
    );
    assert_eq!(fs::read_to_string(edited).unwrap(), "retain local changes");
    assert_eq!(fixture.runner.starts().len(), 1);
}

#[test]
fn acp_gate_uses_frozen_commit_not_dirty_or_newer_head_and_never_lands() {
    let mut fixture =
        Fixture::new(&["test \"$(cat file.txt)\" = frozen && echo isolated > gate-scratch"]);
    fixture
        .engine
        .config
        .projects
        .get_mut("project")
        .unwrap()
        .auto_land = Some(true);
    let id = fixture.backlog("Gate pinned candidate");
    let mut run = fixture.dispatch(&id);
    let live = run.worktree.join("file.txt");
    fs::write(&live, "frozen\n").unwrap();
    git(&run.worktree, &["commit", "-am", "frozen"]);
    let sha = git(&run.worktree, &["rev-parse", "HEAD"]);
    let dir = fixture.engine.state_dir.join("mock-worker");
    run.session = Some(SessionRef::Acp {
        socket: dir.join("sock"),
        inner: Box::new(SessionRef::Process {
            pid: 1234,
            dir: dir.clone(),
        }),
        dir,
    });
    run.head_sha = Some(sha.clone());
    let mut task = fixture.task(&id);
    task.status = Status::Review;
    fixture
        .engine
        .store
        .transaction(|store| {
            store.update_run(&run)?;
            store.stage_acp_initial(&run, "initial")?;
            store.claim_acp_initial(&run)?;
            assert!(store.finish_acp_initial(&run, Initial::Delivered)?);
            store.update_task(&task)
        })
        .unwrap();
    fs::write(&live, "new commit not submitted\n").unwrap();
    git(&run.worktree, &["commit", "-am", "not submitted"]);
    fs::write(&live, "live dirty tree\n").unwrap();
    let check = fixture.engine.gate(&id).unwrap();
    assert_eq!(check.key, sha);
    assert_eq!(check.result, CheckResult::Pass);
    assert!(!run.worktree.join("gate-scratch").exists());
    assert_eq!(fs::read_to_string(live).unwrap(), "live dirty tree\n");
    assert_eq!(fixture.task(&id).status, Status::Review);
    assert!(fixture.engine.approve(&id, None, true).is_err());
    assert!(fixture.events(&id, EventKind::Landed).is_empty());
}
