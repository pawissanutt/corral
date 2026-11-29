use std::{fs, path::Path, process::Command};

use crate::{
    Actor, CheckKind, Engine, NewTask, Op, PipelineMode, Role, Run, SessionRef, Status, as_refusal,
    config::{Harness, Project},
    events::EventKind,
    runner::acp::UNCONFIRMED_WRITER,
    testing::FakeRunner,
};

use super::eligibility::ACP_REVIEW_DISABLED;

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn submitted(repo: &Path) -> (Engine, FakeRunner, Run) {
    git(repo, &["init", "-b", "main"]);
    for (key, value) in [
        ("user.name", "Corral Test"),
        ("user.email", "corral@example.invalid"),
        ("core.hooksPath", "/dev/null"),
    ] {
        git(repo, &["config", key, value]);
    }
    fs::write(repo.join("candidate.txt"), "base").unwrap();
    git(repo, &["add", "candidate.txt"]);
    git(repo, &["commit", "-m", "base"]);
    let fake = FakeRunner::new();
    let mut engine = Engine::init(repo, None).unwrap();
    engine.actor = Actor::Owner;
    engine.runner = Box::new(fake.clone());
    engine.pipeline = PipelineMode::Off;
    engine.config.projects.insert(
        "project".into(),
        Project {
            path: ".".into(),
            profile: Some("generic".into()),
            auto_land: Some(true),
            ..Default::default()
        },
    );
    let task = engine
        .new_task(NewTask {
            title: "review an inert candidate".into(),
            project: Some("project".into()),
            status: Status::Backlog,
            ..Default::default()
        })
        .unwrap();
    let worker = engine.dispatch(&task.id, None, None, false).unwrap();
    fs::write(worker.worktree.join("candidate.txt"), "submitted").unwrap();
    let worker = engine.done(&task.id, "ready").unwrap().unwrap();
    (engine, fake, worker)
}

#[test]
fn acp_reviewer_named_pi_is_refused_before_direct_or_pipeline_launch_without_verdict_or_land() {
    for acp_worker in [false, true] {
        let root = crate::tests::tempdir();
        let (mut engine, runner, mut worker) = submitted(root.path());
        let id = &worker.task;
        let base = git(root.path(), &["rev-parse", "refs/heads/main"]);
        engine.config.harnesses.insert(
            "pi".into(),
            Harness {
                acp_argv: Some(vec!["inert-fixture".into(), "--sandbox".into()]),
                ..Default::default()
            },
        );
        engine.config.projects.get_mut("project").unwrap().reviewer = Some("pi".into());
        if acp_worker {
            engine.config.profiles.get_mut("pi").unwrap().acp_mode = Some("plan".into());
            // Replace only the fixture's persisted placement: test the engine's
            // post-submission authority without running a peer or contacting a pane.
            let dir = engine.state_dir.join("fake-acp-placement");
            worker.session = Some(SessionRef::Acp {
                inner: Box::new(worker.session.take().unwrap()),
                socket: dir.join("absent.sock"),
                dir,
            });
            worker.harness = "pi".into();
            worker.profile = "pi".into();
            engine.store.update_run(&worker).unwrap();
            for actor in [Actor::Agent, Actor::Auto] {
                engine.actor = actor;
                let err = engine
                    .verdict(id, true, Some("not reviewer evidence"))
                    .unwrap_err();
                assert_eq!(as_refusal(&err).unwrap().reason, UNCONFIRMED_WRITER);
            }
            let request = engine
                .store
                .pi_review_request(&engine.store.require_task(id).unwrap())
                .unwrap();
            assert!(
                engine
                    .record_review_verdict(id, &worker.id, &request.id)
                    .is_err()
            );
            assert!(engine.approve_as(id, None, false, Actor::Auto).is_err());
            engine.actor = Actor::Owner;
        }

        let err = engine.review(id, Some("pi")).unwrap_err();
        let refusal = as_refusal(&err).unwrap();
        assert!(refusal.reason.starts_with(ACP_REVIEW_DISABLED));
        for missing in [
            "read-only",
            "authentication isolation",
            "SHA/round-bound verdict receipt",
        ] {
            assert!(refusal.reason.contains(missing), "{refusal:?}");
        }
        assert_eq!(refusal.next.is_empty(), acp_worker);
        assert!(refusal.next.iter().all(
            |next| !matches!(&next.op, Op::Review { profile: Some(name), .. } if name == "pi")
        ));
        assert_eq!(
            engine.store.require_task(id).unwrap().status,
            Status::Review
        );

        engine.advance(id).unwrap();
        let task = engine.store.require_task(id).unwrap();
        assert_eq!(task.status, Status::Blocked);
        let blocked = task.blocked.unwrap();
        assert_eq!(blocked.reason, ACP_REVIEW_DISABLED);
        assert_eq!(blocked.next, refusal.next);
        assert!(refusal.reason.ends_with(&blocked.detail.unwrap()));
        assert_eq!(runner.starts().len(), 1);
        assert!(runner.sends().is_empty());
        assert!(runner.stops().is_empty());
        assert!(!engine.state_dir.join("runs").join(id).join("R2").exists());
        assert!(
            engine
                .store
                .latest_run(id, Role::Reviewer)
                .unwrap()
                .is_none()
        );
        assert!(engine.store.list_review_checks(id).unwrap().is_empty());
        let events = engine.store.list_events(id).unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == EventKind::Blocked)
                .count(),
            1
        );
        assert!(events.iter().all(|event| !matches!(
            event.kind,
            EventKind::ReviewStarted | EventKind::Verdict | EventKind::Landed
        )));
        assert_eq!(git(root.path(), &["rev-parse", "refs/heads/main"]), base);
        assert_eq!(
            fs::read_to_string(worker.worktree.join("candidate.txt")).unwrap(),
            "submitted"
        );
        if !acp_worker {
            // The refusal's suggested legacy override works on the same submission.
            let reviewer = engine.review(id, Some("generic")).unwrap();
            assert_eq!(reviewer.role, Role::Reviewer);
            assert_eq!(
                engine.store.require_task(id).unwrap().status,
                Status::Review
            );
        }
    }
}

#[test]
fn unsolicited_pi_bound_verdict_has_no_receipt_without_a_current_review_started_event() {
    let root = crate::tests::tempdir();
    let (engine, runner, worker) = submitted(root.path());
    let id = &worker.task;
    let dir = engine.state_dir.join("unasked-reviewer");
    fs::create_dir(&dir).unwrap();
    let reviewer = Run {
        id: "R2".into(),
        role: Role::Reviewer,
        profile: "pi".into(),
        harness: "pi".into(),
        session: Some(SessionRef::Pi {
            inner: Box::new(worker.session.clone().unwrap()),
            socket: dir.join("absent.sock"),
            dir: dir.clone(),
        }),
        head_sha: None,
        ..worker.clone()
    };
    engine.store.insert_run(&reviewer).unwrap();
    let task = engine.store.require_task(id).unwrap();
    let request = engine.store.pi_review_request(&task).unwrap();
    fs::write(
        dir.join(format!("verdict-R2-{}.json", request.id)),
        br#"{"verdict":"approve","notes":"not requested"}"#,
    )
    .unwrap();
    assert!(engine.pending_review_verdict(&task).unwrap().is_none());
    let err = engine
        .record_review_verdict(id, &reviewer.id, &request.id)
        .unwrap_err();
    assert!(
        as_refusal(&err)
            .unwrap()
            .reason
            .contains("authorized Pi review request")
    );
    assert!(
        !engine
            .store
            .recorded_review_verdict(&reviewer, &request.id)
            .unwrap()
    );
    assert!(
        engine
            .store
            .latest_check(id, CheckKind::Review, "0")
            .unwrap()
            .is_none()
    );
    assert!(runner.stops().is_empty());
    assert_eq!(
        engine.store.require_task(id).unwrap().status,
        Status::Review
    );
}
