use std::{
    fs,
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use corral_engine::{Engine, testing::FakeRunner};
use corral_protocol::{
    self as wire,
    config::ConfigDocument,
    frame::{Frame, FrameKind, read_frame, read_frame_until, write_frame, write_frame_until},
    op::{OpReply, OpSubmit},
    rpc,
    subscription::{SubAck, SubDelta, SubOpen, Topic},
};
use corral_types::{Actor, EventKind, NewTask, Op, Refusal, Status};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{server, state::Shared};

mod acp_launch;
mod activity;
mod attachments;
mod config_proposals;
mod diagram;
mod diagram_compare;
pub(crate) mod fake_host;
#[path = "conn/pending_op_tests.rs"]
mod pending_op;
mod pi_build;
mod pi_chat;
mod pi_chat_start;
mod project_registration;
mod system;

const FIXTURE_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct Fixture {
    dir: tempfile::TempDir,
    shared: Arc<Shared>,
    shutdown_timeout: Duration,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let runner = FakeRunner::new();
        Self::with_runner(Arc::new(move || Box::new(runner.clone())))
    }

    fn with_runner(runner: crate::state::RunnerFactory) -> Self {
        // Leave headroom under sockaddr_un's path limit and clean up on unwind.
        let dir = tempfile::Builder::new()
            .prefix("corral-d-")
            .tempdir_in("/tmp")
            .unwrap();
        Engine::init(dir.path(), None).unwrap();
        let shared = Arc::new(Shared::new(dir.path().to_path_buf(), Some(runner)).unwrap());
        Self {
            dir,
            shared,
            shutdown_timeout: FIXTURE_SHUTDOWN_TIMEOUT,
        }
    }

    pub(super) fn root(&self) -> &Path {
        self.dir.path()
    }
    pub(super) fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    pub(super) fn with_repository() -> Self {
        let fixture = Self::new();
        Self::init_repository(&fixture);
        fixture
    }

    fn init_repository(fixture: &Self) {
        let repo = fixture.root().join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Corral Test"),
            ("user.email", "corral@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            git(&repo, &["config", key, value]);
        }
        fs::write(repo.join(".gitignore"), "/.worktrees/\n").unwrap();
        fs::write(repo.join("note"), "base\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "base"]);
        fs::write(
            fixture.root().join(".corral-next/corral.toml"),
            "[projects.demo]\npath = 'repo'\nprofile = 'generic'\ngate = ['test -s note']\n",
        )
        .unwrap();
    }

    pub(super) fn unix_server(&self) -> PathBuf {
        let path = crate::socket_path(self.root());
        let listener = UnixListener::bind(&path)
            .unwrap_or_else(|error| panic!("binding daemon fixture socket {path:?}: {error}"));
        server::start(listener, Arc::clone(&self.shared))
            .expect("starting daemon fixture listener");
        path
    }

    fn join_session_live(&self) -> anyhow::Result<()> {
        let Some(worker) = self.shared.session_live.take_thread() else {
            return Ok(());
        };
        // A blocked live read must not pin the test thread in JoinHandle::join. The worker
        // has already been asked to stop; the joiner can reap it when the read returns.
        let (done, joined) = mpsc::channel();
        thread::Builder::new()
            .name("corral-fixture-join".into())
            .spawn(move || {
                let _ = done.send(worker.join().is_ok());
            })
            .context("starting daemon fixture session-live joiner")?;
        match joined.recv_timeout(self.shutdown_timeout) {
            Ok(true) => Ok(()),
            Ok(false) => anyhow::bail!("joining daemon session-live worker: worker panicked"),
            Err(error) => anyhow::bail!("joining daemon session-live worker: {error}"),
        }
    }

    fn wait_drained(
        &self,
        phase: &str,
        active: impl Fn(&crate::state::State) -> usize,
    ) -> anyhow::Result<()> {
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), self.shutdown_timeout, |state| {
                active(state) != 0
            })
            .unwrap_or_else(|error| error.into_inner());
        let remaining = active(&state);
        anyhow::ensure!(remaining == 0, "{phase}: {remaining} still active");
        Ok(())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.shared.close();
        let live = self.join_session_live();
        let ops = self.wait_drained("draining daemon operations", |state| state.op_workers);
        let clients = self.wait_drained("draining daemon connections", |state| state.workers);
        // Report the earliest failed phase, without masking a test body panic on unwind.
        if let Err(error) = live.and(ops).and(clients) {
            let message = format!("daemon fixture teardown at {:?}: {error}", self.root());
            if thread::panicking() {
                eprintln!("{message}");
            } else {
                panic!("{message}");
            }
        }
    }
}

#[test]
fn fixture_teardown_reports_a_held_operation_and_removes_its_root() {
    let mut fixture = Fixture::new();
    // A synthetic worker holds the same permit that a daemon operation would hold. The
    // deadline expires while the permit is held, regardless of which thread is scheduled.
    fixture.shutdown_timeout = Duration::ZERO;
    let root = fixture.root().to_path_buf();
    let shared = Arc::clone(fixture.shared());
    shared.lock().op_workers = 1;
    let (done, outcome) = mpsc::channel();
    let teardown = thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(fixture)));
        let _ = done.send(result);
    });
    let result = outcome.recv_timeout(crate::conn::IO_TIMEOUT);
    // Release before asserting so even the old, unbounded teardown can exit on the red path.
    shared.lock().op_workers = 0;
    shared.changed.notify_all();
    if result.is_err() {
        drop(
            outcome
                .recv_timeout(crate::conn::IO_TIMEOUT)
                .expect("fixture teardown did not finish after releasing the held operation"),
        );
    }
    teardown.join().unwrap();

    let panic = result
        .expect("fixture teardown did not return while the operation was held")
        .expect_err("fixture silently left an operation running");
    let message = panic.downcast_ref::<String>().unwrap();
    assert!(
        message.contains("draining daemon operations: 1 still active"),
        "{message}"
    );
    assert!(shared.lock().closed);
    assert!(!root.exists(), "fixture root still exists: {root:?}");
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const REPLY_TIMEOUT: Duration = Duration::from_secs(8);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

struct Client(UnixStream);
impl Client {
    fn connect(path: &Path) -> Self {
        Self::connect_with(path, vec![wire::TASKS_V1.into()])
    }

    fn connect_with(path: &Path, caps: Vec<String>) -> Self {
        Self::connect_welcome(path, caps).0
    }

    fn connect_welcome(path: &Path, caps: Vec<String>) -> (Self, wire::Welcome) {
        let stream = UnixStream::connect(path)
            .unwrap_or_else(|error| panic!("connecting to daemon fixture {path:?}: {error}"));
        stream.set_read_timeout(Some(REPLY_TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(WRITE_TIMEOUT)).unwrap();
        let mut client = Self(stream);
        let welcome = client.ok(
            wire::HELLO,
            wire::Hello {
                proto: wire::Proto {
                    major: wire::PROTO_MAJOR,
                    minor: wire::PROTO_MINOR,
                },
                caps,
                client: wire::ClientInfo {
                    kind: "cli".into(),
                    version: "test".into(),
                },
            },
        );
        (client, welcome)
    }

    fn call(&mut self, method: &str, params: impl Serialize) -> Result<Value, rpc::Error> {
        self.call_before(
            method,
            params,
            Instant::now() + WRITE_TIMEOUT + REPLY_TIMEOUT,
        )
    }

    fn call_before(
        &mut self,
        method: &str,
        params: impl Serialize,
        deadline: Instant,
    ) -> Result<Value, rpc::Error> {
        let payload = serde_json::to_vec(&rpc::Request {
            jsonrpc: rpc::JSONRPC.into(),
            id: json!(1),
            method: method.into(),
            params,
        })
        .unwrap();
        write_frame_until(
            &mut self.0,
            &Frame {
                kind: FrameKind::Control,
                stream: 0,
                payload,
            },
            deadline.min(Instant::now() + WRITE_TIMEOUT),
        )
        .unwrap_or_else(|error| panic!("sending daemon fixture {method} request: {error}"));
        let frame = read_frame_until(&mut self.0, deadline.min(Instant::now() + REPLY_TIMEOUT))
            .unwrap_or_else(|error| panic!("waiting for daemon fixture {method} reply: {error}"))
            .unwrap_or_else(|| panic!("daemon fixture disconnected before {method} reply"));
        let reply: rpc::Response = serde_json::from_slice(&frame.payload).unwrap();
        assert_eq!(reply.id, json!(1));
        match reply.outcome {
            rpc::ResponseOutcome::Result { result } => Ok(result),
            rpc::ResponseOutcome::Error { error } => Err(error),
        }
    }

    fn ok<T: DeserializeOwned>(&mut self, method: &str, params: impl Serialize) -> T {
        serde_json::from_value(self.call(method, params).unwrap()).unwrap()
    }

    fn op(&mut self, op: Op, force: bool) -> OpReply {
        self.ok(wire::op::OP_SUBMIT, OpSubmit { op, force })
    }

    fn new_task(&mut self, title: &str, depends_on: Vec<String>) -> String {
        let OpReply::Done { task: Some(id), .. } = self.op(
            Op::New {
                task: NewTask {
                    title: title.into(),
                    project: Some("demo".into()),
                    depends_on,
                    ..NewTask::default()
                },
            },
            false,
        ) else {
            panic!("new operation didn't return a task")
        };
        id
    }
}

fn dispatch(id: &str) -> Op {
    Op::Dispatch {
        id: id.into(),
        profile: None,
        base: None,
        acp_mode: None,
    }
}

#[test]
fn socket_dispatch_done_and_approve_land_a_git_change() {
    let fixture = Fixture::with_repository();
    let mut client = Client::connect(&fixture.unix_server());
    let id = client.new_task("land a change", Vec::new());
    assert!(matches!(
        client.op(dispatch(&id), false),
        OpReply::Done { .. }
    ));
    let engine = fixture.shared.engine().unwrap();
    let run = engine.store.list_runs(&id).unwrap().pop().unwrap();
    fs::write(run.worktree.join("note"), "work landed\n").unwrap();
    assert!(matches!(
        client.op(
            Op::Done {
                id: id.clone(),
                summary: "finished".into()
            },
            false
        ),
        OpReply::Done { .. }
    ));
    assert!(matches!(
        client.op(
            Op::Approve {
                id: id.clone(),
                onto: None
            },
            false
        ),
        OpReply::Done { .. }
    ));
    assert_eq!(engine.store.require_task(&id).unwrap().status, Status::Done);
    assert_eq!(
        fs::read_to_string(fixture.root().join("repo/note")).unwrap(),
        "work landed\n"
    );
    assert!(!run.worktree.exists());
}

#[test]
fn socket_review_before_done_is_not_found() {
    use wire::detail::{DetailGet, DetailRef};

    let fixture = Fixture::new();
    let mut client = Client::connect(&fixture.unix_server());
    let id = client.new_task("not submitted for review", Vec::new());
    let error = client
        .call(
            wire::app::DETAIL_GET,
            DetailGet {
                target: DetailRef::Review { task: id },
                page: None,
                etag: None,
            },
        )
        .unwrap_err();
    assert_eq!(error.code, rpc::ErrorCode::NotFound);
}

#[test]
fn socket_usage_add_preserves_harness_and_token_evidence() {
    use corral_types::{UsageBy, UsageToken};
    use wire::detail::{DetailBody, DetailGet, DetailRef, DetailReply};

    let fixture = Fixture::new();
    let mut client = Client::connect(&fixture.unix_server());
    for usage in [
        json!({
            "model": "anthropic-api/claude-sonnet-4-6", "at": "2026-02-03T00:00:00Z",
            "harness": "reported-harness", "billing": "api", "usd": 0.125,
        }),
        json!({
            "model": "openai-codex/gpt-6.2-sol", "at": "2026-02-03T01:00:00Z",
            "billing": "subscription", "input": 1, "output": 0,
            "cache_read": 0, "cache_write": 0,
        }),
        json!({
            "model": "openai-codex/gpt-6.2-sol", "at": "2026-02-03T02:00:00Z",
            "billing": "subscription", "input": 1, "output": 0, "cache_read": 0,
        }),
        json!({
            "model": "openai-codex/gpt-6.2-sol", "at": "2026-02-03T03:00:00Z",
            "billing": "subscription", "input": 0, "output": 0,
            "cache_read": 0, "cache_write": 0,
            "explicit_zero_tokens": ["input", "output", "cache_read", "cache_write"],
        }),
    ] {
        let reply: OpReply = client.ok(
            wire::op::OP_SUBMIT,
            json!({ "op": { "usage_add": { "usage": usage } } }),
        );
        assert_eq!(reply, OpReply::Done { seq: 0, task: None });
    }
    let engine = fixture.shared.engine().unwrap();
    let rows = engine.store.list_usage().unwrap();
    assert_eq!(rows[0].harness.as_deref(), Some("reported-harness"));
    assert_eq!(rows[0].token_count(UsageToken::Input), None);
    assert_eq!(rows[1].token_count(UsageToken::Output), None);
    assert_eq!(rows[2].token_count(UsageToken::Output), Some(0));
    assert_eq!(rows[2].token_count(UsageToken::CacheRead), Some(0));
    assert_eq!(rows[2].token_count(UsageToken::CacheWrite), None);
    assert_eq!(rows[3].token_count(UsageToken::Output), Some(0));

    let reply: DetailReply = client.ok(
        wire::app::DETAIL_GET,
        DetailGet {
            target: DetailRef::UsageSeries {
                from: "2026-02-03".into(),
                to: "2026-02-04".into(),
                by: Some(UsageBy::Model),
                utc_offset_minutes: 0,
                time_zone: None,
            },
            etag: None,
            page: None,
        },
    );
    let Some(DetailBody::UsageSeries(series)) = reply.body else {
        panic!("expected usage series");
    };
    let summary = &series.days[0].summary;
    let total = &summary.total;
    assert_eq!(
        (total.requests, total.estimate_missing_token_requests),
        (4, 3)
    );
    assert_eq!((total.input, total.input_requests), (2, Some(3)));
    assert_eq!((total.output, total.output_requests), (0, Some(2)));
    assert_eq!((total.cache_read, total.cache_read_requests), (0, Some(2)));
    assert_eq!(
        (total.cache_write, total.cache_write_requests),
        (0, Some(1))
    );
    let [omitted, mixed] = summary.groups.as_slice() else {
        panic!("expected two models");
    };
    assert_eq!(
        omitted.key.as_deref(),
        Some("anthropic-api/claude-sonnet-4-6")
    );
    assert_eq!(
        (omitted.total.output, omitted.total.output_requests),
        (0, Some(0))
    );
    assert_eq!(mixed.key.as_deref(), Some("openai-codex/gpt-6.2-sol"));
    assert_eq!(
        (mixed.total.output, mixed.total.output_requests),
        (0, Some(2))
    );
    assert_eq!(
        (total.estimate_usd, total.estimated_requests),
        (Some(0.0), 1)
    );
    assert_eq!((total.usd, total.priced_requests), (Some(0.125), 1));
}

#[test]
fn socket_refusal_offers_the_force_that_records_what_it_skipped() {
    let fixture = Fixture::with_repository();
    let mut client = Client::connect(&fixture.unix_server());
    let dependency = client.new_task("dependency", Vec::new());
    let id = client.new_task("card with an open dependency", vec![dependency]);
    let op = dispatch(&id);
    let error = client
        .call(
            wire::op::OP_SUBMIT,
            OpSubmit {
                op: op.clone(),
                force: false,
            },
        )
        .unwrap_err();
    assert_eq!(error.code, rpc::ErrorCode::Refused);
    let refusal: Refusal = serde_json::from_value(error.data.unwrap()).unwrap();
    let forced = refusal.next.into_iter().find(|next| next.force).unwrap();
    assert_eq!(forced.op, op);
    client.op(forced.op, forced.force);
    let engine = fixture.shared.engine().unwrap();
    let task = engine.store.require_task(&id).unwrap();
    assert_eq!(task.status, Status::Running);
    let events = engine.store.list_events(&id).unwrap();
    let forced = events
        .iter()
        .find(|event| event.kind == EventKind::Forced)
        .unwrap();
    assert_eq!(forced.actor, Actor::Owner);
    assert_eq!(forced.detail["operation"], "dispatch");
    assert!(!forced.detail["skipped"].as_array().unwrap().is_empty());
}

#[test]
fn config_put_refuses_with_keys_or_syntax_location_without_replacing_file() {
    let fixture = Fixture::new();
    let mut client = Client::connect(&fixture.unix_server());
    let before: ConfigDocument = client.ok(wire::config::CONFIG_GET, wire::config::ConfigGet {});
    let rejected = |client: &mut Client, toml| {
        let error = client
            .call(wire::config::CONFIG_PUT, json!({"toml": toml}))
            .unwrap_err();
        assert_eq!(error.code, rpc::ErrorCode::Refused);
        let refusal: Refusal = serde_json::from_value(error.data.unwrap()).unwrap();
        refusal.problems.unwrap()
    };
    let problems = rejected(
        &mut client,
        "
[limits]
running = 0
[projects.site]
path = '.'
profile = 'absent'
[[routing]]
profile = 'also-absent'
",
    );
    assert_eq!(
        problems
            .iter()
            .map(|problem| problem.key.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("limits.running"),
            Some("projects.site.profile"),
            Some("routing[0].profile")
        ]
    );
    let bad_type = rejected(&mut client, "[[routing]]\nprofile = 1\n");
    assert_eq!(bad_type[0].key.as_deref(), Some("routing[0].profile"));
    let unknown = rejected(&mut client, "[projects.site]\nwrong = 1\n");
    assert_eq!(unknown[0].key.as_deref(), Some("projects.site.wrong"));
    let syntax = rejected(&mut client, "[limits]\nrunning = @\n");
    assert_eq!(
        (syntax[0].key.as_deref(), syntax[0].line, syntax[0].column),
        (None, Some(2), Some(11))
    );
    assert_eq!(
        client.ok::<ConfigDocument>(wire::config::CONFIG_GET, wire::config::ConfigGet {}),
        before
    );
}

#[test]
fn config_put_checks_the_saved_revision_without_probing_acp() {
    let fixture = Fixture::new();
    let mut client = Client::connect(&fixture.unix_server());
    let before: ConfigDocument = client.ok(wire::config::CONFIG_GET, wire::config::ConfigGet {});
    let updated: ConfigDocument = client.ok(wire::config::CONFIG_PUT, ConfigDocument {
        revision: before.revision.clone(),
        files: vec![],
        toml: format!("{}\n[harnesses.probe_fixture]\nacp_argv = ['not-an-installed-provider']\n[profiles.probe_fixture]\nharness = 'probe_fixture'\n", before.toml),
    });
    assert!(
        fixture
            .shared
            .acp_probes
            .matching(&corral_engine::Config::parse(&updated.toml).unwrap())
            .is_empty()
    );
    assert_eq!(
        client
            .call(wire::config::CONFIG_PUT, before)
            .unwrap_err()
            .code,
        rpc::ErrorCode::Conflict
    );
    assert_eq!(
        client.ok::<ConfigDocument>(wire::config::CONFIG_GET, wire::config::ConfigGet {}),
        updated
    );
}

fn read_delta(client: &mut Client) -> SubDelta {
    let frame = read_frame(&mut client.0).unwrap().unwrap();
    let notification: rpc::Notification<SubDelta> = serde_json::from_slice(&frame.payload).unwrap();
    assert_eq!(notification.method, wire::SUB_DELTA);
    notification.params
}

fn subscribe(client: &mut Client, topic: Topic) -> SubDelta {
    client.ok::<()>(
        wire::SUB_OPEN,
        SubOpen {
            topic,
            since: None,
            scope: None,
        },
    );
    read_delta(client)
}

#[test]
fn external_config_edit_reloads_engine_and_notifies_settings_and_projects() {
    let fixture = Fixture::new();
    let path = fixture.unix_server();
    let mut settings = Client::connect(&path);
    let mut projects = Client::connect(&path);
    let SubDelta::Settings { delta: old } = subscribe(&mut settings, Topic::Settings) else {
        panic!("expected settings delta");
    };
    let SubDelta::Projects {
        delta: old_projects,
    } = subscribe(&mut projects, Topic::Projects)
    else {
        panic!("expected projects delta");
    };
    settings.ok::<()>(
        wire::SUB_ACK,
        SubAck {
            topic: Topic::Settings,
            scope: None,
            cursor: old.cursor,
        },
    );
    projects.ok::<()>(
        wire::SUB_ACK,
        SubAck {
            topic: Topic::Projects,
            scope: None,
            cursor: old_projects.cursor,
        },
    );

    let shared = Arc::clone(fixture.shared());
    let observer = std::thread::spawn(move || {
        let engine = shared.engine().unwrap();
        let seq = engine.store.latest_seq().unwrap();
        let version = engine.store.data_version().unwrap();
        crate::poll_loop(&shared, &engine.store, seq, version);
    });
    let edit = "[defaults]\nmax_rounds = 7\n[projects.site]\npath = '.'\n";
    fs::write(fixture.root().join(".corral-next/corral.toml"), edit).unwrap();

    let SubDelta::Settings { delta } = read_delta(&mut settings) else {
        panic!("expected settings delta");
    };
    let SubDelta::Projects {
        delta: projects_delta,
    } = read_delta(&mut projects)
    else {
        panic!("expected projects delta");
    };
    let document: ConfigDocument =
        settings.ok(wire::config::CONFIG_GET, wire::config::ConfigGet {});
    assert_ne!(delta.rows[0].revision, old.rows[0].revision);
    assert_eq!(delta.rows[0].revision, document.revision);
    assert_eq!(document.toml, edit);
    assert_eq!(delta.rows[0].config["defaults"]["max_rounds"], 7);
    assert_eq!(projects_delta.rows[0].id, "site");
    assert_eq!(
        projects_delta.rows[0]
            .effective
            .as_ref()
            .unwrap()
            .max_rounds,
        7
    );
    assert_eq!(
        fixture.shared.engine().unwrap().config.defaults.max_rounds,
        7
    );

    fixture.shared.stop();
    observer.join().unwrap();
}

#[test]
fn settings_snapshot_distinguishes_builtin_defaults_from_workspace_values() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root().join(".corral-next/corral.toml"),
        "[limits]\nrunning = 9\n[defaults]\nprofile = 'generic'\n",
    )
    .unwrap();
    let mut client = Client::connect(&fixture.unix_server());
    let SubDelta::Settings { delta } = subscribe(&mut client, Topic::Settings) else {
        panic!("expected settings delta");
    };
    let row = &delta.rows[0];
    assert_eq!(row.config["limits"]["running"], 9);
    assert_eq!(row.config["defaults"]["profile"], "generic");
    let built_in = row.built_in_defaults.as_ref().unwrap();
    assert_eq!(built_in["limits"], json!({"running": 4}));
    assert_eq!(
        built_in["defaults"],
        json!({"base": null, "profile": "omp-sol", "branch_prefix": "corral/",
               "max_rounds": 2, "auto_dispatch": false, "auto_land": false})
    );
    assert_eq!(
        serde_json::to_value(row.project_defaults.as_ref().unwrap()).unwrap(),
        json!({"path": "", "base": null, "gate": [], "gate_timeout_seconds": 1800,
               "reviewer": null, "profile": "omp-sol", "running": null, "env": {},
               "max_rounds": 2, "branch_prefix": "corral/", "auto_dispatch": false, "auto_land": false})
    );
}

#[test]
fn a_nudge_during_sync_requires_a_later_pass() {
    let fixture = Fixture::new();
    let shared = fixture.shared();
    assert!(shared.begin_sync(Duration::ZERO));
    assert!(!shared.nudge(None).completed);
    shared.finish_sync(true, None);
    let ack = shared.nudge(Some(Duration::ZERO));
    assert_eq!((ack.pass_seq, ack.completed), (1, false));
    assert!(shared.begin_sync(Duration::ZERO));
    shared.finish_sync(true, None);
    assert_eq!(shared.nudge(None).pass_seq, 2);
}

#[test]
fn external_engine_commits_reach_socket_subscribers() {
    let fixture = Fixture::new();
    let mut client = Client::connect(&fixture.unix_server());
    let shared = Arc::clone(fixture.shared());
    let (ready, wait) = std::sync::mpsc::sync_channel(0);
    let observer = std::thread::spawn(move || {
        let observer = shared.engine().unwrap();
        let version = observer.store.data_version().unwrap();
        ready.send(()).unwrap();
        crate::poll_loop(&shared, &observer.store, 0, version);
    });
    wait.recv_timeout(Duration::from_secs(3)).unwrap();
    let recv_delta = |client: &mut Client| {
        let SubDelta::Tasks { delta } = read_delta(client) else {
            panic!("expected tasks delta")
        };
        delta
    };
    client.ok::<()>(
        wire::SUB_OPEN,
        SubOpen {
            topic: Topic::Tasks,
            since: None,
            scope: None,
        },
    );
    let first = recv_delta(&mut client);
    assert!(first.rows.is_empty());
    client.ok::<()>(
        wire::SUB_ACK,
        SubAck {
            topic: Topic::Tasks,
            scope: None,
            cursor: first.cursor,
        },
    );
    let task = fixture
        .shared()
        .engine()
        .unwrap()
        .apply(
            Op::New {
                task: NewTask {
                    title: "external edit".into(),
                    ..NewTask::default()
                },
            },
            false,
        )
        .unwrap()
        .task
        .unwrap();
    assert_eq!(recv_delta(&mut client).rows[0].task, task);
    fixture.shared().stop();
    observer.join().unwrap();
}

/// A lens draft or repair that outlasts the reply used to leave the client at "running" with
/// no task. The client follows the same submission to the task it filed, as often as it asks.
#[test]
fn socket_op_result_returns_the_task_of_an_operation_that_outlasted_its_reply() {
    let fixture = Fixture::with_repository();
    let mut client = Client::connect(&fixture.unix_server());
    fixture.shared.late_ops.set_wait(std::time::Duration::ZERO);
    let reply = client.op(
        Op::New {
            task: NewTask {
                title: "late".into(),
                project: Some("demo".into()),
                ..NewTask::default()
            },
        },
        false,
    );
    let OpReply::Running {
        operation: Some(operation),
        ..
    } = reply
    else {
        panic!("expected a running operation, got {reply:?}");
    };
    fixture
        .shared
        .late_ops
        .set_wait(std::time::Duration::from_secs(30));
    let result = wire::op::OpResult {
        operation: operation.clone(),
    };
    let reply: OpReply = client.ok(wire::op::OP_RESULT, result.clone());
    let OpReply::Done {
        task: Some(task), ..
    } = reply
    else {
        panic!("expected the filed task, got {reply:?}");
    };
    let engine = fixture.shared.engine().unwrap();
    assert!(engine.store.get_task(&task).unwrap().is_some());
    // A reply lost with the connection is asked for again and given again.
    let again: OpReply = client.ok(wire::op::OP_RESULT, result);
    assert!(matches!(again, OpReply::Done { task: Some(t), .. } if t == task));
}
