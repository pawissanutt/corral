use super::*;
use corral_types::{GateAttemptPage, GateAttemptState};
use std::{
    process::{Child, Stdio},
    thread,
    time::{Duration, Instant},
};

#[path = "landing_validation_tests.rs"]
mod landing_validation_tests;

const ROOT: &str = "CORRAL_TEST_GATE_ATTEMPT_ROOT";
const WAIT: &str = "printf 'started-%s\\n' \"$MARKER\"; if test \"$MARKER\" = interrupted; then exec >\"$BARRIER.redirected\" 2>&1; printf 'redirected\\n'; fi; if test \"$PAUSE\" = yes; then i=0; until test -f \"$BARRIER\"; do i=$((i+1)); test \"$i\" -lt 200 || exit 1; sleep .05; done; printf 'released-%s\\n' \"$MARKER\"; fi";
const OUTPUT: &str =
    "head -c 12000 /dev/zero | tr '\\000' x; printf '\\nfinished-%s\\n' \"$MARKER\"";
const TREE: &str = "printf 'started-%s\\n' \"$MARKER\"; setsid sh -c 'echo $$ >\"$BARRIER.pid\"; exec sleep 30' & wait";

struct Runner(Child);

impl Runner {
    fn start(root: &Path, task: &str, marker: &str, pause: bool) -> Self {
        Self(Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "lifecycle_tests::gate_attempts_tests::quiet_gate_retry_and_runner_exit_are_observable", "--nocapture"])
            .env(ROOT, root)
            .env("CORRAL_TEST_GATE_ATTEMPT_TASK", task)
            .env("CORRAL_TEST_GATE_ATTEMPT_MARKER", marker)
            .env("CORRAL_TEST_GATE_ATTEMPT_PAUSE", if pause { "yes" } else { "no" })
            .stdin(Stdio::null())
            .spawn().unwrap())
    }

    #[track_caller]
    fn wait_success(&mut self) {
        let status = until(|| self.0.try_wait().unwrap());
        assert!(status.success(), "gate test runner exited with {status}");
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[track_caller]
fn until<T>(mut read: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "gate observation timed out"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

#[track_caller]
fn wait_for_start(engine: &Engine, task: &str, marker: &str) -> GateAttemptPage {
    until(|| {
        let attempt = engine.latest_gate_attempt(task).unwrap()?;
        let page = engine
            .gate_attempt_page(task, &attempt.id, None)
            .unwrap()
            .unwrap();
        (page.text.contains(&format!("started-{marker}"))).then_some(page)
    })
}

#[test]
fn quiet_gate_retry_and_runner_exit_are_observable() {
    if let Some(root) = std::env::var_os(ROOT) {
        let id = std::env::var("CORRAL_TEST_GATE_ATTEMPT_TASK").unwrap();
        let marker = std::env::var("CORRAL_TEST_GATE_ATTEMPT_MARKER").unwrap();
        let pause = std::env::var("CORRAL_TEST_GATE_ATTEMPT_PAUSE").unwrap();
        let mut engine = Engine::open(&root).unwrap();
        let timed = matches!(marker.as_str(), "timeout" | "contended");
        engine.actor = if timed { Actor::Agent } else { Actor::Owner };
        let gate = match marker.as_str() {
            "timeout" | "contended" | "cancelled" | "landing" => {
                vec![TREE.into(), "exit 97".into()]
            }
            "waiting" => vec!["true".into()],
            "stale" | "restart" => vec![WAIT.into()],
            _ => vec![WAIT.into(), OUTPUT.into()],
        };
        engine.config.projects.insert(
            "project".into(),
            Project {
                path: "project".into(),
                profile: Some("generic".into()),
                gate,
                gate_timeout_seconds: timed.then(|| 1.try_into().unwrap()),
                env: [
                    ("MARKER".into(), marker.clone()),
                    ("PAUSE".into(), pause),
                    (
                        "BARRIER".into(),
                        PathBuf::from(&root).join(&marker).to_str().unwrap().into(),
                    ),
                ]
                .into(),
                ..Default::default()
            },
        );
        engine.pipeline = PipelineMode::Off;
        match marker.as_str() {
            "landing" | "waiting" | "restart" | "stale" => {
                engine.runner = Box::new(FakeRunner::new());
                let approved = engine.approve(&id, None, false);
                if marker == "stale" {
                    match approved {
                        Ok(run) => assert_ne!(run.outcome, Some(Outcome::Landed)),
                        Err(error) => assert!(format!("{error:#}").contains("needs revalidation")),
                    }
                } else {
                    assert_eq!(approved.unwrap().outcome, Some(Outcome::Landed));
                }
            }
            "timeout" | "contended" | "cancelled" => {
                let error = engine.gate(&id).unwrap_err();
                assert!(error.is::<crate::gate_attempts::GateStopped>(), "{error:#}");
            }
            _ => assert_eq!(engine.gate(&id).unwrap().result, CheckResult::Pass),
        }
        return;
    }

    let cx = Fixture::new(&[]);
    let root = &cx.engine.root;
    let task = cx.backlog("observe a controlled gate");
    let run = cx.dispatch(&task);
    let sha = git(&run.worktree, &["rev-parse", "HEAD"]);
    let page = |id: &str, before| {
        cx.engine
            .gate_attempt_page(&task, id, before)
            .unwrap()
            .unwrap()
    };
    let mut runner = Runner::start(root, &task, "first", true);
    let first = wait_for_start(&cx.engine, &task, "first");
    let seq = cx.engine.store.latest_seq().unwrap();
    assert_eq!(first.attempt.state, GateAttemptState::Running);
    assert_eq!(first.attempt.command.as_deref(), Some(WAIT));
    assert_eq!((first.attempt.step, first.attempt.steps), (Some(1), 2));
    assert_eq!(
        (&first.attempt.sha, &first.attempt.run, first.attempt.round),
        (&sha, &run.id, 0)
    );
    let quiet = until(|| {
        let current = page(&first.attempt.id, None);
        (current.attempt.heartbeat > first.attempt.heartbeat).then_some(current)
    });
    assert_eq!(quiet.attempt.state, GateAttemptState::Running);
    assert_eq!(quiet.attempt.last_output, first.attempt.last_output);
    assert_eq!(quiet.total, first.total);
    assert_eq!(cx.engine.store.latest_seq().unwrap(), seq);
    assert!(quiet.attempt.check.is_none());

    fs::write(root.join("first"), "resume").unwrap();
    assert!(runner.0.wait().unwrap().success());
    let finished = page(&first.attempt.id, None);
    assert_eq!(finished.attempt.state, GateAttemptState::Passed);
    assert_eq!(finished.attempt.step, Some(2));
    assert_eq!(finished.end, finished.total);
    assert_eq!(finished.end - finished.start, 8 * 1024);
    assert!(finished.text.ends_with("finished-first\n"));
    let earlier = page(&first.attempt.id, Some(finished.start));
    assert_eq!(earlier.end, finished.start);
    assert!(earlier.text.contains("started-first"));
    let log = finished.attempt.check.unwrap().log.unwrap();
    let retained = cx.engine.show_artifact(&log).unwrap();
    assert_eq!(retained.len() as u64, finished.total);
    assert!(retained.ends_with(b"finished-first\n"));

    assert!(
        Runner::start(root, &task, "retry", false)
            .0
            .wait()
            .unwrap()
            .success()
    );
    let retry = cx.engine.latest_gate_attempt(&task).unwrap().unwrap();
    assert_eq!(retry.sha, sha);
    assert_ne!(retry.id, first.attempt.id);
    assert!(page(&retry.id, None).text.ends_with("finished-retry\n"));
    assert!(
        page(&first.attempt.id, None)
            .text
            .ends_with("finished-first\n")
    );
    assert!(
        cx.engine
            .gate_attempt_page("T-999", &retry.id, None)
            .unwrap()
            .is_none()
    );

    let mut runner = Runner::start(root, &task, "interrupted", true);
    let active = wait_for_start(&cx.engine, &task, "interrupted");
    let redirected = root.join("interrupted.redirected");
    until(|| {
        fs::read_to_string(&redirected)
            .ok()
            .filter(|log| log.contains("redirected"))
    });
    runner.0.kill().unwrap();
    assert!(!runner.0.wait().unwrap().success());
    // EOF on the scope's control pipe stops even a command that redirected both
    // output descriptors. Reopening Corral may briefly observe cleanup pending.
    let reader = Engine::open_read_only(root).unwrap();
    let interrupted = until(|| {
        let observed = page(&active.attempt.id, None);
        (observed.attempt.state == GateAttemptState::Interrupted).then_some(observed)
    });
    reader
        .require_previous_gate_closed_read_only(&task)
        .unwrap();
    assert!(interrupted.attempt.finished.is_some());
    assert!(interrupted.attempt.check.is_none());
    let raw = cx
        .engine
        .state_dir
        .join("runs")
        .join(&task)
        .join("gates")
        .join(&active.attempt.id)
        .join("output.log");
    assert!(
        !fs::read_to_string(&redirected)
            .unwrap()
            .contains("released-interrupted")
    );
    use std::io::Write as _;
    writeln!(
        fs::OpenOptions::new().append(true).open(raw).unwrap(),
        "late output"
    )
    .unwrap();
    assert_eq!(page(&active.attempt.id, None), interrupted);
    assert_eq!(cx.events(&task, EventKind::Gate).len(), 2);

    // A subsequent gate for another SHA must not hide the interrupted attempt
    // when selecting the older candidate, even though it had a previous pass.
    git(
        &run.worktree,
        &["commit", "--allow-empty", "-m", "another candidate"],
    );
    let mut switched = Runner::start(root, &task, "other-sha", false);
    assert!(until(|| switched.0.try_wait().unwrap()).success());
    assert!(
        cx.engine
            .check_unattended_gate(&run, &sha)
            .unwrap_err()
            .is::<crate::gate_attempts::GateStopped>()
    );
    git(&run.worktree, &["reset", "--hard", &sha]);

    for (marker, state, actor) in [
        ("timeout", GateAttemptState::TimedOut, Actor::Agent),
        ("cancelled", GateAttemptState::Cancelled, Actor::Owner),
    ] {
        let mut runner = Runner::start(root, &task, marker, true);
        let active = wait_for_start(&cx.engine, &task, marker);
        let pid = sleeper(root, marker);
        assert!(active.attempt.can_cancel);
        let start = active.attempt.command_started.unwrap();
        let deadline = active.attempt.command_deadline.unwrap();
        assert_eq!(
            deadline.duration_since(start).as_secs(),
            if marker == "timeout" { 1 } else { 1800 }
        );
        let cancel = |id: &str| Op::CancelGate {
            id: task.clone(),
            attempt: id.into(),
        };
        if marker == "cancelled" {
            assert!(as_refusal(&cx.engine.apply(cancel(&retry.id), false).unwrap_err()).is_some());
            let mut agent = Engine::open(root).unwrap();
            agent.actor = Actor::Agent;
            assert!(
                as_refusal(&agent.apply(cancel(&active.attempt.id), false).unwrap_err()).is_some()
            );
            cx.apply(cancel(&active.attempt.id), false);
            assert!(
                as_refusal(
                    &cx.engine
                        .apply(cancel(&active.attempt.id), false)
                        .unwrap_err()
                )
                .is_some()
            );
        }
        assert!(until(|| runner.0.try_wait().unwrap()).success());
        let finished = page(&active.attempt.id, None);
        assert_eq!(finished.attempt.state, state);
        assert!(!finished.attempt.cleanup_pending);
        assert!(
            !Path::new("/proc").join(pid).exists(),
            "setsid descendant survived"
        );
        let check = finished.attempt.check.unwrap();
        assert_eq!((check.result, check.by), (CheckResult::Fail, actor));
        assert!(check.log.is_some());
        assert!(finished.text.contains(&format!("started-{marker}")));
        assert!(
            !finished.text.contains("exit 97"),
            "a later step ran after stop"
        );
        assert!(
            as_refusal(
                &cx.engine
                    .apply(cancel(&active.attempt.id), false)
                    .unwrap_err()
            )
            .is_some()
        );
    }
}

fn sleeper(root: &Path, marker: &str) -> String {
    until(|| {
        let pid = fs::read_to_string(root.join(format!("{marker}.pid"))).ok()?;
        (!pid.trim().is_empty()).then(|| pid.trim().to_owned())
    })
}

#[test]
fn contended_gate_timeout_stops_before_sqlite_recovers_and_cannot_be_forced() {
    let mut cx = Fixture::new(&["true"]);
    cx.engine.pipeline = PipelineMode::Off;
    let task = cx.backlog("deadline while SQLite is busy");
    let run = cx.dispatch(&task);
    let base = git(&cx.repo, &["rev-parse", "HEAD"]);
    fs::write(run.worktree.join("file.txt"), "must not land\n").unwrap();
    git(&run.worktree, &["commit", "-am", "candidate with a change"]);
    cx.done(&task);

    let root = &cx.engine.root;
    let reader = Engine::open_read_only(root).unwrap();
    cx.engine
        .store
        .connection
        .busy_timeout(Duration::from_millis(40))
        .unwrap();
    let mut runner = Runner::start(root, &task, "contended", true);
    let pid = sleeper(root, "contended");
    let path = Path::new("/proc").join(pid);
    let mut writer = rusqlite::Connection::open(cx.engine.state_dir.join("corral.db")).unwrap();
    let writer = writer
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let held_at = Instant::now();
    until(|| {
        assert!(
            held_at.elapsed() < Duration::from_secs(4),
            "gate teardown waited for SQLite's busy timeout"
        );
        (!path.exists()).then_some(())
    });
    let active = reader.latest_gate_attempt(&task).unwrap().unwrap();
    assert!(active.cleanup_pending && active.finished.is_none());
    assert!(active.check.is_none());

    // The tree has drained, but the writer is still held and the original gate
    // runner cannot persist a result. Restart must retain the exact stop reason.
    runner.0.kill().unwrap();
    assert!(!runner.0.wait().unwrap().success());
    let pending = cx.engine.approve(&task, None, true).unwrap_err();
    assert!(
        as_refusal(&pending).is_some_and(|r| r.reason.contains("result persistence")),
        "{pending:#}"
    );
    let unattended = cx.engine.advance(&task).unwrap_err();
    assert!(
        as_refusal(&unattended).is_some_and(|r| r.reason.contains("result persistence")),
        "{unattended:#}"
    );
    assert_eq!(cx.task(&task).status, Status::Review);
    assert_eq!(git(&cx.repo, &["rev-parse", "HEAD"]), base);
    writer.rollback().unwrap();

    let stopped = cx.engine.approve(&task, None, true).unwrap_err();
    assert!(
        stopped.is::<crate::gate_attempts::GateStopped>(),
        "{stopped:#}"
    );
    let finished = cx.engine.latest_gate_attempt(&task).unwrap().unwrap();
    assert_eq!(
        (finished.id, finished.state),
        (active.id, GateAttemptState::TimedOut)
    );
    let check = finished.check.unwrap();
    assert_eq!((check.result, check.by), (CheckResult::Fail, Actor::Agent));
    let log = cx.engine.show_artifact(&check.log.unwrap()).unwrap();
    assert!(String::from_utf8_lossy(&log).contains("started-contended"));
    assert_eq!(cx.events(&task, EventKind::Gate).len(), 1);
    assert_eq!(git(&cx.repo, &["rev-parse", "HEAD"]), base);
}

#[test]
fn landing_cancel_survives_runner_loss_after_independent_landing() {
    let mut cx = Fixture::new(&[]);
    cx.engine.pipeline = PipelineMode::Off;
    let root = &cx.engine.root;
    let first = cx.backlog("interrupted landing");
    let worker = cx.dispatch(&first);
    let base = git(&worker.worktree, &["rev-parse", "HEAD"]);
    git(
        &worker.worktree,
        &["commit", "--allow-empty", "-m", "candidate to cancel"],
    );
    cx.done(&first);
    let second = cx.backlog("waiting landing");
    cx.dispatch(&second);
    cx.done(&second);

    let mut active = Runner::start(root, &first, "landing", true);
    let pid = sleeper(root, "landing");
    Runner::start(root, &second, "waiting", false).wait_success();
    assert_eq!(cx.task(&second).status, Status::Done);
    let attempt = cx.engine.latest_gate_attempt(&first).unwrap().unwrap();
    assert_eq!(attempt.state, GateAttemptState::Running);

    // Hold the runner before accepting the cancellation: it cannot record a check
    // before it is killed, so the next engine must reconcile the durable intent.
    let runner_pid = i32::try_from(active.0.id()).unwrap();
    // SAFETY: active is our unreaped child and pins the targeted PID.
    assert_eq!(unsafe { libc::kill(runner_pid, libc::SIGSTOP) }, 0);
    let mut status = 0;
    // SAFETY: wait only for the owned child's stop; it stays unreaped.
    assert_eq!(
        unsafe { libc::waitpid(runner_pid, &mut status, libc::WUNTRACED) },
        runner_pid
    );
    assert!(libc::WIFSTOPPED(status));
    cx.apply(
        Op::CancelGate {
            id: first.clone(),
            attempt: attempt.id.clone(),
        },
        false,
    );
    assert!(
        cx.engine
            .latest_gate_attempt(&first)
            .unwrap()
            .unwrap()
            .cleanup_pending
    );
    active.0.kill().unwrap();
    assert!(!active.0.wait().unwrap().success());
    // B no longer synchronizes with A's command-tree drain. Observe it directly.
    let descendant = Path::new("/proc").join(pid);
    until(|| (!descendant.exists()).then_some(()));
    assert_eq!(cx.task(&first).status, Status::Review);

    let mut reopened = Engine::open(root).unwrap();
    reopened.config = cx.engine.config.clone();
    reopened.pipeline = PipelineMode::Off;
    let settled = until(|| {
        let attempt = reopened.latest_gate_attempt(&first).unwrap()?;
        (attempt.state == GateAttemptState::Cancelled && attempt.check.is_some()).then_some(attempt)
    });
    assert_eq!(settled.id, attempt.id);
    let check = settled.check.unwrap();
    assert_eq!((check.result, check.by), (CheckResult::Fail, Actor::Owner));
    assert!(
        String::from_utf8(reopened.show_artifact(&check.log.unwrap()).unwrap())
            .unwrap()
            .contains("started-landing")
    );
    assert!(
        reopened
            .advance(&first)
            .unwrap_err()
            .is::<crate::gate_attempts::GateStopped>()
    );
    assert_eq!(cx.events(&first, EventKind::Gate).len(), 1);
    assert!(
        reopened
            .approve(&first, None, true)
            .unwrap_err()
            .is::<crate::gate_attempts::GateStopped>()
    );
    let blocked = cx.task(&first).blocked.unwrap();
    assert!(blocked.next.iter().all(|next| !next.force));

    // Even if the inspected source HEAD is clear, rebasing can recover the
    // cancelled SHA from the target. Force must check the resulting candidate.
    git(&cx.repo, &["merge", "--ff-only", &worker.branch]);
    git(&worker.worktree, &["reset", "--hard", &base]);
    assert!(
        reopened
            .approve(&first, None, true)
            .unwrap_err()
            .is::<crate::gate_attempts::GateStopped>()
    );
    assert!(cx.branch_exists(&worker.branch));
}
