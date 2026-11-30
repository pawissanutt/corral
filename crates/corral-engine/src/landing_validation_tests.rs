use super::*;
use corral_types::GateAttempt;

fn submit_change(cx: &Fixture, title: &str, file: &str) -> Run {
    let task = cx.backlog(title);
    let run = cx.dispatch(&task);
    fs::write(run.worktree.join(file), format!("{title}\n")).unwrap();
    cx.done(&task).run.unwrap()
}

fn advance_main(cx: &Fixture, title: &str) -> String {
    fs::write(cx.repo.join("main.txt"), format!("{title}\n")).unwrap();
    git(&cx.repo, &["add", "main.txt"]);
    git(&cx.repo, &["commit", "-m", title]);
    git(&cx.repo, &["rev-parse", "main"])
}

fn landing_phase(engine: &Engine, task: &str, phase: &str) -> Option<Event> {
    engine
        .store
        .list_events(task)
        .unwrap()
        .into_iter()
        .find(|event| event.kind.as_str() == "landing" && event.detail["phase"] == phase)
}

fn assert_pass(engine: &Engine, task: &str, attempt: &GateAttempt) {
    let passed = engine.latest_gate_attempt(task).unwrap().unwrap();
    assert_eq!(passed.id, attempt.id);
    assert_eq!(passed.state, GateAttemptState::Passed);
    let check = passed.check.unwrap();
    assert_eq!(check.result, CheckResult::Pass);
    assert_eq!(check.key, attempt.sha);
}

fn retry_lands_after_fresh_pass(
    cx: &Fixture,
    engine: &Engine,
    run: &Run,
    stale: &GateAttempt,
    target: &str,
) {
    let landed = engine.approve(&run.task, None, false).unwrap();
    assert_eq!(landed.outcome, Some(Outcome::Landed));
    let head = landed.head_sha.unwrap();
    let fresh = engine.latest_gate_attempt(&run.task).unwrap().unwrap();
    assert_ne!(fresh.id, stale.id);
    assert_eq!(fresh.sha, head);
    assert_pass(engine, &run.task, &fresh);
    assert_eq!(cx.events(&run.task, EventKind::Gate).len(), 2);
    assert_eq!(git(&cx.repo, &["rev-parse", "main^"]), target);
    cx.assert_landed(run, &head);
    let [event]: [Event; 1] = cx.events(&run.task, EventKind::Landed).try_into().unwrap();
    assert_eq!(event.detail["sha"], head);
}

#[test]
fn independent_landing_invalidates_waiting_gate() {
    let mut cx = Fixture::new(&["true"]);
    cx.engine.pipeline = PipelineMode::Off;
    let root = &cx.engine.root;
    let a = submit_change(&cx, "candidate A", "a.txt");
    let submitted = a.head_sha.as_deref().unwrap();
    git(&cx.repo, &["config", "rebase.updateRefs", "true"]);
    git(&cx.repo, &["branch", "untouched", submitted]);
    let base = advance_main(&cx, "base before either approval");
    let b = submit_change(&cx, "candidate B", "b.txt");
    let b_sha = b.head_sha.as_deref().unwrap();
    let green = cx.engine.gate(&b.task).unwrap();
    assert_eq!(green.key, b_sha);
    assert_eq!(green.result, CheckResult::Pass);

    let mut a_runner = Runner::start(root, &a.task, "stale", true);
    let paused = wait_for_start(&cx.engine, &a.task, "stale").attempt;
    assert_ne!(Some(paused.sha.as_str()), a.head_sha.as_deref());
    assert_eq!(
        git(&cx.repo, &["rev-parse", &format!("{}^", paused.sha)]),
        base
    );

    // Rebase may not rewrite any branch other than the leased source.
    assert_eq!(git(&cx.repo, &["rev-parse", "untouched"]), submitted);

    // B must finish before A's barrier is released, without rerunning B's gate.
    Runner::start(root, &b.task, "waiting", false).wait_success();
    cx.assert_landed(&b, b_sha);
    assert_eq!(cx.events(&b.task, EventKind::Gate).len(), 1);
    assert_eq!(
        cx.engine
            .latest_gate_attempt(&a.task)
            .unwrap()
            .unwrap()
            .state,
        GateAttemptState::Running
    );
    assert!(landing_phase(&cx.engine, &a.task, "validating").is_some());

    fs::write(root.join("stale"), "release gate").unwrap();
    a_runner.wait_success();
    assert_pass(&cx.engine, &a.task, &paused);
    assert_eq!(git(&cx.repo, &["rev-parse", "main"]), b_sha);
    assert!(cx.events(&a.task, EventKind::Landed).is_empty());
    assert_eq!(cx.events(&a.task, EventKind::Gate).len(), 1);
    assert!(landing_phase(&cx.engine, &a.task, "needs_revalidation").is_some());
    let blocked = cx.task(&a.task);
    assert_eq!(blocked.status, Status::Blocked);
    let blocked = blocked.blocked.unwrap();
    assert_eq!(blocked.reason, "approve failed");
    assert!(blocked.detail.unwrap().contains("needs revalidation"));
    assert!(blocked.next.contains(&crate::Next::run(approve(&a.task))));

    retry_lands_after_fresh_pass(&cx, &cx.engine, &a, &paused, b_sha);
    assert_eq!(git(&cx.repo, &["show", "main:a.txt"]), "candidate A");
    assert_eq!(git(&cx.repo, &["show", "main:b.txt"]), "candidate B");
    assert_eq!(cx.events(&b.task, EventKind::Landed).len(), 1);
}

#[test]
fn landing_refuses_a_replacement_tree_without_touching_the_target() {
    let mut cx = Fixture::new(&["grep -qx tested file.txt"]);
    cx.engine.pipeline = PipelineMode::Off;
    let base = git(&cx.repo, &["rev-parse", "HEAD"]);
    let task = cx.backlog("gate a replaced candidate");
    let run = cx.dispatch(&task);
    fs::write(run.worktree.join("file.txt"), "untested\n").unwrap();
    let submitted = cx.done(&task).run.unwrap().head_sha.unwrap();

    git(&run.worktree, &["reset", "--hard", &base]);
    fs::write(run.worktree.join("file.txt"), "tested\n").unwrap();
    git(&run.worktree, &["commit", "-am", "replacement"]);
    let replacement = git(&run.worktree, &["rev-parse", "HEAD"]);
    git(&run.worktree, &["reset", "--hard", &submitted]);
    git(&cx.repo, &["replace", &submitted, &replacement]);
    // Check out the replacement's tree by name rather than through HEAD: in the full parallel
    // run under host load, resolving HEAD through the just-written replace ref intermittently
    // left the submitted tree (T-2198). The state is the same: HEAD is still `submitted`, and
    // with the replace ref its tree is the one checked out here.
    git(
        &run.worktree,
        &[
            "read-tree",
            "--reset",
            "-u",
            &format!("{replacement}^{{tree}}"),
        ],
    );
    assert_eq!(git(&run.worktree, &["rev-parse", "HEAD"]), submitted);
    assert_eq!(
        fs::read_to_string(run.worktree.join("file.txt")).unwrap(),
        "tested\n"
    );

    let result = cx.engine.approve(&task, None, false);
    assert_eq!(git(&cx.repo, &["rev-parse", "HEAD"]), base, "{result:?}");
    assert!(result.is_err());
    assert!(cx.engine.gate(&task).is_err());
    assert_eq!(
        fs::read_to_string(cx.repo.join("file.txt")).unwrap(),
        "base\n"
    );
    assert!(cx.events(&task, EventKind::Gate).is_empty());
    assert!(cx.events(&task, EventKind::Landed).is_empty());

    git(&cx.repo, &["replace", "--delete", &submitted]);
    git(&run.worktree, &["reset", "--hard", &submitted]);
    // Hiding the replacement bytes from status must not mint reusable proof.
    git(
        &run.worktree,
        &["update-index", "--assume-unchanged", "file.txt"],
    );
    fs::write(run.worktree.join("file.txt"), "tested\n").unwrap();
    assert!(git(&run.worktree, &["status", "--porcelain"]).is_empty());
    assert_eq!(cx.engine.gate(&task).unwrap().result, CheckResult::Pass);
    cx.engine.approve(&task, None, false).unwrap();
    assert_eq!(git(&cx.repo, &["rev-parse", "HEAD"]), base);
    assert_eq!(
        fs::read_to_string(cx.repo.join("file.txt")).unwrap(),
        "base\n"
    );
    git(
        &run.worktree,
        &["update-index", "--no-assume-unchanged", "file.txt"],
    );
    git(&run.worktree, &["reset", "--hard", &submitted]);

    // A legacy pass cannot vouch for the original tree after the replacement
    // has been deleted and the source restored either.
    cx.engine
        .store
        .insert_check(&crate::Check {
            task: task.clone(),
            kind: CheckKind::Gate,
            key: submitted.clone(),
            result: CheckResult::Pass,
            notes: None,
            log: None,
            by: Actor::Owner,
            at: jiff::Timestamp::now(),
            round: Some(0),
            run: Some(run.id),
        })
        .unwrap();
    cx.engine.approve(&task, None, false).unwrap();
    let check = cx
        .engine
        .store
        .latest_check(&task, CheckKind::Gate, &submitted)
        .unwrap()
        .unwrap();
    assert_eq!(check.result, CheckResult::Fail);
    assert_eq!(git(&cx.repo, &["rev-parse", "HEAD"]), base);
    assert_eq!(
        fs::read_to_string(cx.repo.join("file.txt")).unwrap(),
        "base\n"
    );
    assert!(cx.events(&task, EventKind::Landed).is_empty());
}

#[test]
fn runner_lost_waiting_for_landing_cannot_reuse_stale_pass() {
    let mut cx = Fixture::new(&["true"]);
    cx.engine.pipeline = PipelineMode::Off;
    let root = &cx.engine.root;
    let task = cx.backlog("candidate before restart");
    let run = cx.dispatch(&task);
    fs::write(run.worktree.join("main.txt"), "independently landed prefix").unwrap();
    git(&run.worktree, &["add", "main.txt"]);
    git(&run.worktree, &["commit", "-m", "prefix"]);
    let prefix = git(&run.worktree, &["rev-parse", "HEAD"]);
    fs::write(run.worktree.join("a.txt"), "candidate before restart").unwrap();
    let a = cx.done(&task).run.unwrap();
    let base = git(&cx.repo, &["rev-parse", "main"]);
    let mut runner = Runner::start(root, &a.task, "restart", true);
    let paused = wait_for_start(&cx.engine, &a.task, "restart").attempt;

    // Allow validation to complete, but prevent the runner from updating main.
    let lock = corral_git::landing_lock(&cx.repo).unwrap();
    fs::write(root.join("restart"), "release gate").unwrap();
    let reader = Engine::open_read_only(root).unwrap();
    let waiting = until(|| landing_phase(&reader, &a.task, "waiting_for_lock"));
    assert_pass(&reader, &a.task, &paused);
    let [gate]: [Event; 1] = cx.events(&a.task, EventKind::Gate).try_into().unwrap();
    assert!(gate.seq < waiting.seq);
    assert_eq!(git(&cx.repo, &["rev-parse", "main"]), base);
    runner.0.kill().unwrap();
    assert!(!runner.0.wait().unwrap().success());
    drop(lock);

    let mut reopened = Engine::open(root).unwrap();
    reopened.actor = Actor::Owner;
    reopened.config = cx.engine.config.clone();
    reopened.pipeline = PipelineMode::Off;
    reopened.runner = Box::new(cx.runner.clone());
    assert_pass(&reopened, &a.task, &paused);
    assert!(cx.events(&a.task, EventKind::Landed).is_empty());
    assert_eq!(cx.task(&a.task).status, Status::Review);
    assert_eq!(git(&cx.repo, &["rev-parse", "main"]), base);

    // Publishing a prefix can move the target without changing the candidate SHA.
    // The previous landing gate still cannot authorize the new integration base.
    git(&cx.repo, &["merge", "--ff-only", &prefix]);
    retry_lands_after_fresh_pass(&cx, &reopened, &a, &paused, &prefix);
    assert_eq!(git(&cx.repo, &["rev-parse", "main"]), paused.sha);
    assert_eq!(
        git(&cx.repo, &["show", "main:a.txt"]),
        "candidate before restart"
    );
    assert_eq!(
        git(&cx.repo, &["show", "main:main.txt"]),
        "independently landed prefix"
    );
}
