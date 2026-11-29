use std::cell::Cell;

use super::*;
use crate::{
    Op,
    config::{Harness, Profile},
};

fn stage(engine: &Engine) -> Run {
    let mut task = crate::tests::task("T-001");
    task.status = Status::Running;
    engine.store.insert_task(&task).unwrap();
    let mut run = crate::tests::run(&task.id, "R1");
    let dir = engine.state_dir.join("fake-host");
    run.session = Some(SessionRef::Acp {
        socket: dir.join("sock"),
        inner: Box::new(SessionRef::Process {
            pid: 1234,
            dir: dir.clone(),
        }),
        dir,
    });
    engine
        .store
        .transaction(|store| {
            store.insert_run(&run)?;
            store.stage_acp_initial(&run, "full prompt and criteria")
        })
        .unwrap();
    run
}

#[test]
fn acp_initial_first_send_sees_committed_run_and_claim_then_loss_blocks_same_run() {
    let temp = crate::tests::tempdir();
    let engine = Engine::init(temp.path(), None).unwrap();
    let run = stage(&engine);
    assert!(engine.require_acp_worker_input_ready(&run).is_err());
    drop(engine); // Crash/exit after commit and before the first claim.
    let engine = Engine::open(temp.path()).unwrap();
    let sends = Cell::new(0);
    let send = |run: &Run, text: &str| {
        sends.set(sends.get() + 1);
        // An independent connection must see the run and durable pre-send claim.
        let other = Engine::open_read_only(temp.path()).unwrap();
        assert_eq!(
            other.store.get_run(&run.task, &run.id)?.unwrap().session,
            run.session
        );
        assert_eq!(other.store.acp_initial(run)?, Some(Initial::Claimed));
        assert_eq!(text, "full prompt and criteria");
        anyhow::bail!("lost reply")
    };
    engine
        .recover_initial_with(&run, send, |_| Ok(None))
        .unwrap();
    engine
        .recover_initial_with(&run, send, |_| Ok(Some(InitialReceipt::Unknown)))
        .unwrap();
    assert_eq!(sends.get(), 1);
    let task = engine.store.require_task(&run.task).unwrap();
    assert_eq!(task.status, Status::Blocked);
    assert_eq!(task.blocked.unwrap().reason, INITIAL_UNKNOWN);
    assert_eq!(engine.store.list_runs(&run.task).unwrap().len(), 1);
    assert!(engine.require_acp_worker_input_ready(&run).is_err());
    assert!(engine.reply(&run.task, "premature owner input").is_err());
    assert!(engine.retry(&run.task, None, false, None).is_err());
    assert!(engine.approve(&run.task, None, true).is_err());
    engine
        .recover_initial_with(&run, send, |_| Ok(Some(InitialReceipt::Delivered)))
        .unwrap();
    assert_eq!(sends.get(), 1);
    engine.require_acp_worker_input_ready(&run).unwrap();
    assert_eq!(
        engine.store.require_task(&run.task).unwrap().status,
        Status::Running
    );
}

#[test]
fn acp_initial_restart_never_resends_claimed_input_even_if_host_did_not_see_it() {
    let temp = crate::tests::tempdir();
    let engine = Engine::init(temp.path(), None).unwrap();
    let run = stage(&engine);
    assert!(
        engine
            .store
            .transaction(|store| store.claim_acp_initial(&run))
            .unwrap()
            .is_some()
    );
    drop(engine);
    let engine = Engine::open(temp.path()).unwrap();
    engine
        .recover_initial_with(&run, |_, _| panic!("must not resend"), |_| Ok(None))
        .unwrap();
    assert_eq!(
        engine.store.acp_initial(&run).unwrap(),
        Some(Initial::Unknown)
    );
    assert!(
        !engine
            .store
            .transaction(|store| store.claim_acp_initial(&run))
            .unwrap()
            .is_some()
    );
}

#[test]
fn acp_verified_rejection_is_durable_without_assuming_host_still_exists() {
    let temp = crate::tests::tempdir();
    let engine = Engine::init(temp.path(), None).unwrap();
    let run = stage(&engine);
    engine
        .recover_initial_with(
            &run,
            |_, _| Err(acp::InitialRejected.into()),
            |_| panic!("verified refusal needs no second socket read"),
        )
        .unwrap();
    assert_eq!(
        engine.store.acp_initial(&run).unwrap(),
        Some(Initial::Rejected)
    );
    assert_eq!(
        engine
            .store
            .require_task(&run.task)
            .unwrap()
            .blocked
            .unwrap()
            .reason,
        INITIAL_REJECTED
    );
    engine
        .recover_initial_with(
            &run,
            |_, _| panic!("a rejected input cannot be retried"),
            |_| Ok(None),
        )
        .unwrap();
}

#[test]
fn acp_effective_worker_mode_and_attendance_are_explicit() {
    let temp = crate::tests::tempdir();
    let mut engine = Engine::init(temp.path(), None).unwrap();
    engine.config.harnesses.insert(
        "test-acp".into(),
        Harness {
            acp_argv: Some(vec!["scripted-peer".into()]),
            ..Default::default()
        },
    );
    engine.config.profiles.insert(
        "test-acp".into(),
        Profile {
            harness: "test-acp".into(),
            acp_mode: Some("profile-default".into()),
            ..Default::default()
        },
    );
    let default = DispatchAcp {
        enabled: true,
        mode: None,
    };
    let scheduled = engine
        .acp_worker_options("test-acp", Actor::Auto, default)
        .unwrap()
        .unwrap();
    assert_eq!(scheduled.mode, Some("profile-default"));
    assert!(!scheduled.attended);
    let interactive = engine
        .acp_worker_options(
            "test-acp",
            Actor::Owner,
            DispatchAcp {
                mode: Some("override"),
                ..default
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(interactive.mode, Some("override"));
    assert!(interactive.attended);
    assert!(
        engine
            .acp_worker_options("test-acp", Actor::Reviewer, default)
            .is_err()
    );
    assert!(
        engine
            .acp_worker_options(
                "test-acp",
                Actor::Owner,
                DispatchAcp {
                    enabled: false,
                    ..default
                }
            )
            .is_err()
    );
    assert!(
        engine
            .acp_worker_options(
                "test-acp",
                Actor::Owner,
                DispatchAcp {
                    mode: Some(""),
                    ..default
                }
            )
            .is_err()
    );
}

#[test]
fn acp_mode_and_old_client_refuse_before_checkout_or_launch() {
    let temp = crate::tests::tempdir();
    let mut engine = Engine::init(temp.path(), None).unwrap();
    let task = crate::tests::task("T-001");
    engine.store.insert_task(&task).unwrap();
    engine.config.projects.insert(
        "project".into(),
        crate::config::Project {
            profile: Some("unconfigured".into()),
            path: "nonexistent repo".into(),
            ..Default::default()
        },
    );
    engine.config.profiles.insert(
        "unconfigured".into(),
        Profile {
            harness: "legacy".into(),
            ..Default::default()
        },
    );
    let request = |mode: Option<&str>| Op::Dispatch {
        id: task.id.clone(),
        profile: None,
        base: None,
        acp_mode: mode.map(str::to_owned),
    };
    let mode = engine.apply(request(Some("mode")), false).unwrap_err();
    assert!(mode.to_string().contains("requires an ACP"));
    engine.config.harnesses.insert(
        "legacy".into(),
        Harness {
            acp_argv: Some(vec!["not-run".into()]),
            ..Default::default()
        },
    );
    let old_peer = engine
        .apply_for_owner_transport(request(None), false, false)
        .unwrap_err();
    assert!(old_peer.to_string().contains("upgraded client"));
    assert!(engine.store.list_runs(&task.id).unwrap().is_empty());
    assert_eq!(
        engine.store.require_task(&task.id).unwrap().status,
        Status::Backlog
    );
}
