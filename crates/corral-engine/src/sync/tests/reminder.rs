use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    thread,
};

use super::*;
use crate::sync::reminder::claim;

struct Host {
    listener: UnixListener,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

impl Host {
    fn attach(f: &Fixture, run: &mut Run) -> Self {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("worker.sock");
        let Some(SessionRef::Pi { socket: path, .. }) = &mut run.session else {
            panic!("expected a Pi run");
        };
        path.clone_from(&socket);
        f.engine.store.update_run(run).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        Self {
            listener,
            socket,
            _dir: dir,
        }
    }

    /// Return every delivery request made during one poll. A zero-byte connection
    /// from the test ends the fixture loop after reconciliation, not on a timer.
    fn poll(
        &self,
        engine: &Engine,
        run: &Run,
        state: Value,
        before_state: impl FnOnce() + Send,
        acknowledge: bool,
    ) -> Vec<Value> {
        self.serve(state, before_state, acknowledge, || engine.reconcile(run))
    }

    fn serve(
        &self,
        state: Value,
        before_state: impl FnOnce() + Send,
        acknowledge: bool,
        reconcile: impl FnOnce() -> Result<()>,
    ) -> Vec<Value> {
        self.serve_reply(
            state,
            before_state,
            acknowledge.then(|| json!({"disposition": "pending"})),
            reconcile,
        )
    }

    fn serve_reply(
        &self,
        state: Value,
        before_state: impl FnOnce() + Send,
        reply: Option<Value>,
        reconcile: impl FnOnce() -> Result<()>,
    ) -> Vec<Value> {
        thread::scope(|scope| {
            let host = scope.spawn(|| {
                let mut before_state = Some(before_state);
                let mut inputs = vec![];
                loop {
                    let (mut connection, _) = self.listener.accept().unwrap();
                    let Some(req) = request(&connection) else {
                        break;
                    };
                    if req["command"] == "get_state" {
                        if let Some(before_state) = before_state.take() {
                            before_state();
                        }
                        respond(&mut connection, &req, state.clone());
                    } else {
                        assert_eq!(req["command"], "remind_worker");
                        let args = req["args"].clone();
                        if let Some(mut reply) = reply.clone() {
                            reply["request_id"] = req["id"].clone();
                            reply["input"] = args["input_id"].clone();
                            respond(&mut connection, &req, reply);
                        }
                        inputs.push(args);
                    }
                }
                inputs
            });
            let result = reconcile();
            drop(UnixStream::connect(&self.socket).unwrap());
            result.unwrap();
            host.join().unwrap()
        })
    }
}

fn request(connection: &UnixStream) -> Option<Value> {
    let mut line = String::new();
    (BufReader::new(connection).read_line(&mut line).unwrap() != 0)
        .then(|| serde_json::from_str(&line).unwrap())
}

fn respond(connection: &mut UnixStream, req: &Value, result: Value) {
    writeln!(
        connection,
        "{}",
        json!({
            "id": req["id"], "version": 2, "ok": true, "result": result,
        })
    )
    .unwrap();
}

fn settled(turn: u64, inputs: Value) -> Value {
    json!({
        "paused": false, "turn": {"open": false}, "owner_questions": [], "last_error": null,
        "activity": {"settled": true, "busy": false, "waiting": false, "turn": turn,
            "inputs": inputs, "reminder_epoch": "fixture-epoch"},
    })
}

#[test]
fn settled_worker_gets_one_reminder_per_submission_obligation() {
    let (mut f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    let root = f.root.path();
    let sent = host.serve(
        settled(1, json!({})),
        || {},
        true,
        || {
            let barrier = std::sync::Barrier::new(2);
            let run = &run;
            thread::scope(|scope| {
                let concurrent = scope.spawn(|| {
                    barrier.wait();
                    Engine::open(root)?.reconcile(run)
                });
                barrier.wait();
                f.engine.reconcile(run)?;
                concurrent.join().unwrap()
            })
        },
    );
    let [input] = sent.as_slice() else {
        panic!("expected one reminder, got {sent:?}")
    };
    assert_eq!(input["turn"], 1);
    assert_eq!(input["epoch"], "fixture-epoch");
    assert!(input["text"].as_str().unwrap().contains("corral_done"));
    let input_id = input["input_id"].as_str().unwrap();
    // A new host turn induced by the reminder is not a new obligation, even
    // across an engine restart.
    f.engine = Engine::open(f.root.path()).unwrap();
    assert!(
        host.poll(
            &f.engine,
            &run,
            settled(2, json!({input_id: {"state": "applied"}})),
            || {},
            true
        )
        .is_empty()
    );
    assert!(
        f.reason(&run)
            .unwrap()
            .starts_with("Worker settled without submitting")
    );
    let log = reminder_log(&f.engine, &run);
    assert_eq!(log[0].actor, Actor::Auto);
    assert_eq!(log[0].detail["state"], "attempting");
    assert_eq!(log[1].detail["state"], "admitted");
    assert_eq!(log[1].detail["attempt_seq"], log[0].seq);
    assert_eq!(log.len(), 2);

    // Reuse the run and its prior head, just like review send-back. No reminder
    // while the feedback is pending, even though the preceding turn is settled.
    submit(root, &run);
    run = f
        .engine
        .store
        .latest_run(&run.task, Role::Worker)
        .unwrap()
        .unwrap();
    f.engine.store.transaction(|store| {
        let mut task = store.require_task(&run.task)?;
        set_lifecycle(&mut task, Status::Running);
        store.update_task(&task)?;
        f.engine.event(store, Some(&run.task), Some(&run.id), EventKind::SentBack, Actor::Auto, json!({
            "round": 0, "pickup": {"input_id": "board-feedback", "rejected": false, "before_turn": 2},
        }))
    }).unwrap();
    let pending = settled(
        2,
        json!({"board-feedback": {"state": "pending", "quiet_ms": 30_000}}),
    );
    assert!(host.poll(&f.engine, &run, pending, || {}, true).is_empty());
    // A later turn isn't proof that the feedback made it into the transcript.
    let failed = settled(3, json!({"board-feedback": {"state": "failed", "turn": 2}}));
    assert!(host.poll(&f.engine, &run, failed, || {}, true).is_empty());
    let applied = settled(4, json!({"board-feedback": {"state": "applied"}}));
    let sent_back = host.poll(&f.engine, &run, applied.clone(), || {}, false);
    assert_eq!(sent_back.len(), 1);
    assert_ne!(sent_back[0]["input_id"], input_id);
    // The socket closed without acknowledging a request it had received. It
    // may have delivered; do not replay after restarting the engine.
    f.engine = Engine::open(root).unwrap();
    let advanced = settled(5, json!({"board-feedback": {"state": "applied"}}));
    assert!(host.poll(&f.engine, &run, advanced, || {}, true).is_empty());
    let log = reminder_log(&f.engine, &run);
    assert_eq!(log.len(), 4);
    assert_eq!(log[3].detail["state"], "unconfirmed");
    assert_eq!(
        f.engine.store.require_task(&run.task).unwrap().status,
        Status::Running
    );
}

#[test]
fn a_pre_reservation_veto_allows_one_attempt_on_fresh_eligibility() {
    let (mut f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    let state = |revision| {
        let mut state = settled(1, json!({}));
        state["activity"]["reminder_revision"] = json!(revision);
        state
    };
    // Pause wins between the sampled eligible turn and host reservation.
    let refused = host.serve_reply(
        state(1),
        || {},
        Some(json!({"disposition": "rejected", "reason": "paused"})),
        || f.engine.reconcile(&run),
    );
    assert_eq!(refused.len(), 1);
    assert!(host.poll(&f.engine, &run, state(1), || {}, true).is_empty());
    let mut paused = state(2);
    paused["paused"] = json!(true);
    assert!(host.poll(&f.engine, &run, paused, || {}, true).is_empty());

    // Resume exposes fresh eligibility even if no turn ran. Reopen the engine
    // to prove both the non-admission and its retry fence survive a restart.
    f.engine = Engine::open(f.root.path()).unwrap();
    let sent = host.poll(&f.engine, &run, state(3), || {}, true);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["input_id"], refused[0]["input_id"]);
    assert_eq!(sent[0]["revision"], 3);
    assert!(host.poll(&f.engine, &run, state(4), || {}, true).is_empty());
    let log = reminder_log(&f.engine, &run);
    assert_eq!(log.len(), 4);
    assert_eq!(log[1].detail["state"], "not_admitted");
    assert_eq!(log[3].detail["state"], "admitted");
}

#[test]
fn shutdown_before_reservation_allows_a_fresh_host_epoch() {
    let (f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    let state = settled(3, json!({}));
    assert_eq!(
        host.serve_reply(
            state.clone(),
            || {},
            Some(json!({"disposition": "rejected", "reason": "host_not_ready"})),
            || f.engine.reconcile(&run),
        )
        .len(),
        1
    );
    assert!(host.poll(&f.engine, &run, state, || {}, true).is_empty());
    let mut restarted = settled(1, json!({}));
    restarted["activity"]["reminder_epoch"] = json!("replacement");
    assert_eq!(host.poll(&f.engine, &run, restarted, || {}, true).len(), 1);
}

#[test]
fn reminders_require_an_idle_worker_without_unconsumed_input_or_owner_questions() {
    let (f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    for (pointer, value) in [
        ("/paused", json!(true)),
        ("/activity/settled", json!(false)),
        ("/turn/open", json!(true)),
        ("/activity/busy", json!(true)),
        ("/activity/waiting", json!(true)),
        ("/activity/reminder_epoch", Value::Null),
        (
            "/activity/inputs",
            json!({"board-other": {"state": "pending", "quiet_ms": 0}}),
        ),
        (
            "/owner_questions",
            json!([{"question": "Which option?", "approval": false}]),
        ),
    ] {
        let mut state = settled(1, json!({}));
        *state.pointer_mut(pointer).unwrap() = value;
        assert!(
            host.poll(&f.engine, &run, state, || {}, true).is_empty(),
            "{pointer}"
        );
    }
    assert!(reminder_log(&f.engine, &run).is_empty());
    let task = f.engine.store.require_task(&run.task).unwrap();
    assert_eq!(task.status, Status::Blocked);
    assert_eq!(
        task.blocked.unwrap().detail.as_deref(),
        Some("Which option?")
    );
}

#[test]
fn worker_submission_racing_reconciliation_invalidates_the_reminder() {
    let (f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    assert!(
        host.poll(
            &f.engine,
            &run,
            settled(1, json!({})),
            || {
                // Reconciliation has captured its pre-observation sequence but hasn't
                // received the settled state yet. Commit Done on a separate connection.
                submit(f.root.path(), &run);
            },
            true
        )
        .is_empty()
    );
    assert!(reminder_log(&f.engine, &run).is_empty());
    let task = f.engine.store.require_task(&run.task).unwrap();
    assert_eq!(task.status, Status::Review);
    assert_eq!(task.attention, None);
}

#[test]
fn a_committed_reminder_claim_cannot_send_after_submission() {
    let (f, run) = Fixture::new(Role::Worker, Status::Running, true);
    let activity =
        serde_json::from_value::<Activity>(settled(1, json!({}))["activity"].clone()).unwrap();
    let claimed = f
        .engine
        .store
        .transaction(|store| {
            claim(
                store,
                &store.require_task(&run.task)?,
                &run,
                None,
                Some(&activity),
            )
        })
        .unwrap()
        .unwrap();
    submit(f.root.path(), &run);
    claimed.deliver(&f.engine.store, &run).unwrap();
    let log = reminder_log(&f.engine, &run);
    assert_eq!(log[1].detail["state"], "superseded");
}

#[test]
fn a_superseded_claim_does_not_spend_the_submission() {
    let (f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    let state = settled(1, json!({}));
    let activity = serde_json::from_value::<Activity>(state["activity"].clone()).unwrap();
    let claimed = f
        .engine
        .store
        .transaction(|store| {
            claim(
                store,
                &store.require_task(&run.task)?,
                &run,
                None,
                Some(&activity),
            )
        })
        .unwrap()
        .unwrap();
    let set_status = |status| {
        let store = &f.engine.store;
        store
            .transaction(|store| {
                let mut task = store.require_task(&run.task)?;
                set_lifecycle(&mut task, status);
                if status == Status::Blocked {
                    task.blocked = Some(Blocked {
                        reason: "fixture wait".into(),
                        detail: None,
                        next: vec![],
                    });
                }
                store.update_task(&task)
            })
            .unwrap();
    };
    set_status(Status::Blocked);
    assert!(
        host.serve(
            state.clone(),
            || {},
            true,
            || claimed.deliver(&f.engine.store, &run)
        )
        .is_empty()
    );
    assert_eq!(
        reminder_log(&f.engine, &run)[1].detail["state"],
        "superseded"
    );

    set_status(Status::Running);
    assert_eq!(host.poll(&f.engine, &run, state, || {}, true).len(), 1);
}

#[test]
fn a_task_comment_does_not_invalidate_the_same_submission() {
    let (f, mut run) = Fixture::new(Role::Worker, Status::Running, true);
    let host = Host::attach(&f, &mut run);
    let state = settled(1, json!({}));
    let activity = serde_json::from_value::<Activity>(state["activity"].clone()).unwrap();
    let claimed = f
        .engine
        .store
        .transaction(|store| {
            claim(
                store,
                &store.require_task(&run.task)?,
                &run,
                None,
                Some(&activity),
            )
        })
        .unwrap()
        .unwrap();
    f.event(&run, EventKind::Commented, json!({"text": "Related notes"}));
    let requests = host.serve(
        state,
        || {},
        true,
        || claimed.deliver(&f.engine.store, &run),
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(reminder_log(&f.engine, &run)[1].detail["state"], "admitted");
}

fn submit(root: &Path, run: &Run) {
    let engine = Engine::open(root).unwrap();
    engine
        .store
        .transaction(|store| {
            let mut task = store.require_task(&run.task)?;
            set_lifecycle(&mut task, Status::Review);
            store.update_task(&task)?;
            let mut run = run.clone();
            run.head_sha = Some("prior-candidate".into());
            store.update_run(&run)?;
            engine.event(
                store,
                Some(&run.task),
                Some(&run.id),
                EventKind::Done,
                Actor::Agent,
                json!({"sha": run.head_sha}),
            )
        })
        .unwrap();
}

fn reminder_log(engine: &Engine, run: &Run) -> Vec<crate::events::Event> {
    engine
        .store
        .list_events(&run.task)
        .unwrap()
        .into_iter()
        .filter(|event| {
            event.kind == EventKind::Commented && event.detail["operation"] == "worker_reminder"
        })
        .collect()
}
