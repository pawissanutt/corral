use std::fs::{self, File};

use crate::{Outcome, PipelineMode, SessionStatus, Status, as_refusal};

use super::{Fixture, git};

#[test]
fn takeover_checks_live_placements_even_for_ended_workers() {
    let fixture = Fixture::new(&[]);
    let task = fixture.backlog("Race a worker");
    let run = fixture.dispatch(&task);
    let engine = &fixture.engine;
    assert!(engine.takeover_probe(&task).is_err());

    // Ending the run in the board does not stop a physical writer.
    let mut ended = run.clone();
    ended.ended = Some(ended.started);
    ended.outcome = Some(Outcome::Stopped);
    engine.store.update_run(&ended).unwrap();
    let live = engine.takeover_probe(&task).unwrap_err();
    assert!(as_refusal(&live).is_some());
    assert!(fixture.runner.stops().is_empty());
    let lock = engine.takeover_writer_lock(&task, &run.worktree).unwrap();
    assert!(lock.lock.is_some());

    fixture
        .runner
        .set_status(&run.session.unwrap(), SessionStatus::Gone);
    assert_eq!(engine.takeover_probe(&task).unwrap().run, run.id);
}

#[test]
fn acp_ended_worker_keeps_checkout_fenced_when_both_socket_and_process_are_gone() {
    use crate::{SessionRef, runner::acp::UNCONFIRMED_WRITER};

    let fixture = Fixture::new(&[]);
    let task = fixture.backlog("Keep uncertain ACP writers fenced");
    let engine = &fixture.engine;
    let mut run = fixture.dispatch(&task);
    engine.stop(&task).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().to_owned();
    let inner = SessionRef::Process {
        pid: i32::MAX as u32,
        dir: dir.clone(),
    };
    fixture.runner.set_status(&inner, SessionStatus::Gone);
    run.session = Some(SessionRef::Acp {
        socket: dir.join("missing.sock"),
        inner: Box::new(inner),
        dir,
    });
    run.ended = Some(run.started);
    run.outcome = Some(Outcome::Stopped);
    engine.store.update_run(&run).unwrap();

    for error in [
        engine.takeover_probe(&task).unwrap_err(),
        engine
            .takeover_writer_lock(&task, &run.worktree)
            .unwrap_err(),
        engine
            .retry(&task, Some(&run.profile), true, None)
            .unwrap_err(),
        engine.drop_task(&task).unwrap_err(),
    ] {
        let refusal = as_refusal(&error).unwrap();
        assert_eq!(refusal.reason, UNCONFIRMED_WRITER);
        assert!(refusal.next.is_empty());
    }
    assert!(engine.relaunch_run(&run).is_err());
    assert_eq!(fixture.runner.starts().len(), 1);
}

#[test]
fn acp_explicit_owner_stop_refuses_an_unverified_worker() {
    use crate::{Actor, SessionRef};

    let mut fixture = Fixture::new(&[]);
    let task = fixture.backlog("Stop an identified ACP host");
    let mut run = fixture.dispatch(&task);
    let observer = tempfile::tempdir_in("/tmp").unwrap();
    let dir = observer.path().to_owned();
    let socket = dir.join("acp.sock");
    run.session = Some(SessionRef::Acp {
        socket,
        inner: Box::new(SessionRef::Process {
            pid: 1234,
            dir: dir.clone(),
        }),
        dir,
    });
    fixture.engine.store.update_run(&run).unwrap();
    fixture.engine.actor = Actor::Auto;
    let unauthorized = fixture.engine.stop_run(&task, &run.id).unwrap_err();
    assert!(unauthorized.to_string().contains("only the owner"));
    fixture.engine.actor = Actor::Owner;
    // No reachable socket is not proof of shutdown; owner can retry the stop.
    assert!(fixture.engine.stop_run(&task, &run.id).is_err());
    assert!(
        fixture
            .engine
            .store
            .get_run(&task, &run.id)
            .unwrap()
            .unwrap()
            .ended
            .is_none()
    );

    // Neither the missing host nor the failed stop is a release receipt.
    assert_eq!(fixture.task(&task).status, Status::Running);
    assert!(fixture.engine.takeover_probe(&task).is_err());
    assert!(fixture.engine.retry(&task, None, false, None).is_err());
    assert!(fixture.runner.stops().is_empty());
}

#[test]
fn exclusive_takeover_blocks_retry_until_descriptor_drop() {
    let mut fixture = Fixture::new(&[]);
    fixture.engine.pipeline = PipelineMode::Off;
    let task = fixture.backlog("Reserve checkout");
    let run = fixture.dispatch(&task);
    let engine = &fixture.engine;
    engine.stop(&task).unwrap();
    let preview = engine.takeover_probe(&task).unwrap();
    let writer = File::open(&preview.lock).unwrap();
    writer.try_lock_shared().unwrap();
    assert!(engine.takeover_probe(&task).is_err());
    assert!(engine.takeover_verify(&task).is_err());
    writer.unlock().unwrap();
    drop(writer);

    let host = File::open(&preview.lock).unwrap();
    host.lock().unwrap();
    assert_eq!(engine.takeover_verify(&task).unwrap(), preview);
    assert!(engine.takeover_probe(&task).is_err());
    assert!(as_refusal(&engine.retry(&task, None, true, None).unwrap_err()).is_some());
    assert!(as_refusal(&engine.done(&task, "unapproved submission").unwrap_err()).is_some());
    assert!(as_refusal(&engine.drop_task(&task).unwrap_err()).is_some());
    assert_eq!(fixture.runner.starts().len(), 1);
    assert_eq!(
        engine.store.require_task(&task).unwrap().status,
        Status::Blocked
    );
    drop(host);

    // An unrelated test's in-flight fork may briefly retain a copy before exec.
    // Synchronize on release of exclusivity without assuming close timing.
    let released = File::open(&preview.lock).unwrap();
    released.lock_shared().unwrap();
    assert!(engine.takeover_verify(&task).is_err());
    let replacement = engine.retry(&task, None, true, None).unwrap();
    assert_ne!(replacement.id, run.id);
    engine.stop(&task).unwrap();
    released.unlock().unwrap();
    let current = engine.takeover_probe(&task).unwrap();
    assert_eq!(current.lock_inode, preview.lock_inode);
    assert_ne!(current.run, preview.run);
}

#[test]
fn takeover_reserves_a_task_checkout_against_landing_from_another_board() {
    let target_board = Fixture::new(&[]);
    let target = target_board.backlog("Keep this checkout reserved");
    let target_run = target_board.dispatch(&target);
    target_board.engine.stop(&target).unwrap();

    let mut source_board = Fixture::new(&[]);
    source_board.engine.pipeline = PipelineMode::Off;
    source_board.project().path = target_board.repo.clone();
    source_board.engine.store.set_first_id(100).unwrap();
    let source = source_board.backlog("Land onto target");
    let source_run = source_board.dispatch(&source);
    fs::write(source_run.worktree.join("file.txt"), "source change\n").unwrap();
    source_board.done(&source);

    let reservation = target_board.engine.takeover_probe(&target).unwrap();
    let host = File::open(&reservation.lock).unwrap();
    let engine = &source_board.engine;
    assert!(engine.store.get_task(&target).unwrap().is_none());
    for lock in [File::lock, File::lock_shared] {
        // Test both an assistant reservation and a different board's engine writer.
        lock(&host).unwrap();
        let error = engine
            .approve(&source, Some(&target_run.branch), true)
            .unwrap_err();
        assert!(crate::takeover::is_checkout_reserved(&error));
        assert_eq!(
            fs::read_to_string(target_run.worktree.join("file.txt")).unwrap(),
            "base\n"
        );
        host.unlock().unwrap();
    }

    // During an apply rebase there may be neither an attached branch nor a
    // Git reservation marker. Another board still owns the exact source ref.
    let branch_guard =
        crate::takeover::try_landing_branch_writer(&target_board.repo, &target_run.branch)
            .unwrap()
            .unwrap();
    let before = git(&target_run.worktree, &["rev-parse", "HEAD"]);
    git(&target_run.worktree, &["checkout", "--detach"]);
    let attempted = engine
        .approve(&source, Some(&target_run.branch), true)
        .unwrap();
    assert_ne!(attempted.outcome, Some(Outcome::Landed));
    assert_eq!(source_board.task(&source).status, Status::Blocked);
    assert_eq!(
        git(&target_board.repo, &["rev-parse", &target_run.branch]),
        before
    );
    git(&target_run.worktree, &["checkout", &target_run.branch]);
    drop(branch_guard);

    engine
        .approve(&source, Some(&target_run.branch), true)
        .unwrap();
    assert_eq!(
        fs::read_to_string(target_run.worktree.join("file.txt")).unwrap(),
        "source change\n"
    );
}

#[test]
fn gate_leases_the_selected_run_even_when_admission_pinned_the_prior_repo() {
    let mut fixture = Fixture::new(&[]);
    let task = fixture.backlog("Reproject a waiting gate");
    let prior = fixture.dispatch(&task);
    fixture.engine.stop(&task).unwrap();
    // Model a gate paused between its outer admission and selecting the run.
    let _prior_writer = fixture.engine.checkout_writer(&task).unwrap();
    let replacement = Fixture::new(&[]);
    fixture.project().path = replacement.repo.clone();
    let engine = &fixture.engine;
    engine.move_task(&task, Status::Backlog, true).unwrap();
    let selected = fixture.dispatch(&task);
    assert_ne!(prior.worktree, selected.worktree);
    engine.stop(&task).unwrap();

    let preview = engine.takeover_probe(&task).unwrap();
    let host = File::open(&preview.lock).unwrap();
    host.lock().unwrap();
    let mut effects = false;
    let error = engine
        .run_gate(&selected, 0, None, crate::Actor::Owner, &mut effects)
        .unwrap_err();
    assert!(crate::takeover::is_checkout_reserved(&error));
    assert!(!effects);
}

#[test]
fn takeover_refuses_checkout_recreated_before_the_first_probe() {
    let fixture = Fixture::new(&[]);
    let task = fixture.backlog("Identify checkout");
    let run = fixture.dispatch(&task);
    let engine = &fixture.engine;
    engine.stop(&task).unwrap();

    fs::rename(&run.worktree, run.worktree.with_file_name("moved")).unwrap();
    git(&fixture.repo, &["worktree", "prune", "--expire", "now"]);
    git(
        &fixture.repo,
        &[
            "worktree",
            "add",
            run.worktree.to_str().unwrap(),
            &run.branch,
        ],
    );
    // Git accepts the replacement on the same path and branch. The old run does not.
    let error = engine.takeover_probe(&task).unwrap_err();
    assert!(
        as_refusal(&error)
            .unwrap()
            .reason
            .contains("no longer matches")
    );

    let replacement = engine.retry(&task, None, false, None).unwrap();
    engine.stop(&task).unwrap();
    let preview = engine.takeover_probe(&task).unwrap();
    assert_ne!(preview.run, run.id);
    assert_eq!(preview.run, replacement.id);
    assert_eq!(preview.checkout, run.worktree);
}

#[test]
fn takeover_does_not_adopt_a_legacy_checkout_without_run_identity() {
    let fixture = Fixture::new(&[]);
    let task = fixture.backlog("Legacy checkout");
    fixture.dispatch(&task);
    let engine = &fixture.engine;
    engine.stop(&task).unwrap();
    engine
        .store
        .connection
        .execute("DROP TABLE run_checkout_identities", [])
        .unwrap();
    let error = engine.takeover_probe(&task).unwrap_err();
    assert!(
        as_refusal(&error)
            .unwrap()
            .reason
            .contains("no registered checkout identity")
    );
}
