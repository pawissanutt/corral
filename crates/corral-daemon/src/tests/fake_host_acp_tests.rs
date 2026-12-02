use super::{AT, FakeAcp, PID, private_write};
use crate::tests::{Client, Fixture};
use serde_json::{Value, json};
use std::fs;

#[test]
fn acp_owner_mutations_require_enrollment_capabilities_exact_generation_and_compare_value() {
    use corral_protocol::{acp, app, device, rpc::ErrorCode, session_host::SESSION_CARD_ANSWER};

    let fixture = Fixture::new();
    let host = FakeAcp::start_with_controls(fixture.shared(), true, FakeAcp::INSTANCE, true);
    let socket = fixture.unix_server();
    let connect = |capable: bool| {
        Client::connect_with(
            &socket,
            capable
                .then(|| app::ACP_SETTINGS_V1.to_owned())
                .into_iter()
                .collect(),
        )
    };
    let enroll = |owner: &mut Client| -> device::DeviceInfo {
        owner.ok(
            device::DEVICE_ENROL,
            json!({ "name": "Fixture", "app_version": "test" }),
        )
    };
    let change = json!({"id":FakeAcp::ID, "config_id":"mode","value":"two","expected_value":"one"});
    let answer = |generation| {
        json!({"id":FakeAcp::ID,
        "card":format!("acp-permission:{generation}:{}", FakeAcp::NONCE),
        "answers":[{"options":["allow_once"]}]})
    };
    let mut owner = connect(true);
    assert_eq!(
        owner
            .call(acp::SESSION_ACP_OPTION, &change)
            .unwrap_err()
            .code,
        ErrorCode::Unauthenticated
    );
    assert_eq!(
        owner
            .call(acp::HARNESS_ACP_PROBE, json!({"profile":"fake"}))
            .unwrap_err()
            .code,
        ErrorCode::Unauthenticated
    );
    assert_eq!(
        owner
            .call(SESSION_CARD_ANSWER, answer(FakeAcp::INSTANCE))
            .unwrap_err()
            .code,
        ErrorCode::Unauthenticated
    );
    let device = enroll(&mut owner);
    let mut old = connect(false);
    enroll(&mut old);
    assert!(old.call(acp::SESSION_ACP_OPTION, &change).is_err());
    assert!(
        old.call(SESSION_CARD_ANSWER, answer(FakeAcp::INSTANCE))
            .is_err()
    );
    assert!(
        owner
            .call(
                acp::HARNESS_ACP_PROBE,
                json!({"profile":"pi", "argv":["untrusted"]})
            )
            .is_err()
    );
    assert!(
        owner
            .call(acp::HARNESS_ACP_PROBE, json!({"profile":"pi"}))
            .is_err()
    );
    assert_eq!(
        owner
            .call(SESSION_CARD_ANSWER, answer("stale-generation"))
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    let mut invalid = answer(FakeAcp::INSTANCE);
    invalid["answers"][0]["text"] = json!("not a permission choice");
    assert_eq!(
        owner.call(SESSION_CARD_ANSWER, invalid).unwrap_err().code,
        ErrorCode::InvalidParams
    );
    assert!(host.requests.lock().unwrap().is_empty());

    let catalog: acp::AcpSessionSettings = owner.ok(acp::SESSION_ACP_OPTION, &change);
    assert_eq!(catalog.options[0].current_value, "two");
    assert_eq!(
        owner
            .call(acp::SESSION_ACP_OPTION, &change)
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    let sent: Value = owner.ok(SESSION_CARD_ANSWER, answer(FakeAcp::INSTANCE));
    assert_eq!(sent["status"], "answered");
    let mut second = connect(true);
    let second_device = enroll(&mut second);
    let duplicate: Value = second.ok(SESSION_CARD_ANSWER, answer(FakeAcp::INSTANCE));
    assert_eq!(duplicate["status"], "missing");
    let requests = host.requests.lock().unwrap();
    assert!(
        requests
            .iter()
            .filter(|r| r["command"] == "acp_option")
            .all(|r| r["args"]["device"] == device.id)
    );
    let actors: Vec<_> = requests
        .iter()
        .filter(|r| r["command"] == "card_answer")
        .map(|r| r["args"]["device"].as_str().unwrap())
        .collect();
    assert_eq!(actors, vec![device.id.as_str(), second_device.id.as_str()]);
}

#[test]
fn acp_lost_session_retains_matching_receipts_without_live_controls() {
    use crate::sessions;
    use corral_protocol::acp::AcpPermissionDecision;

    let fixture = Fixture::new();
    let host = FakeAcp::start(fixture.shared(), true, FakeAcp::INSTANCE);
    let transcript = host.dir.join(sessions::acp::TRANSCRIPT);
    drop(host);
    let entry = |generation| {
        json!({"type":"session_info", "acpPermissionReceipt": {
            "card_id":format!("acp-permission:{generation}:{}", FakeAcp::NONCE),
            "turn":1,"timestamp":AT,"decision":"denied","reason":"unattended"
        }})
    };
    fs::remove_file(&transcript).unwrap();
    private_write(
        &transcript,
        &format!(
            "{}\n{}\n{}",
            entry("other-generation"),
            entry(FakeAcp::INSTANCE),
            entry(FakeAcp::INSTANCE)
        ),
    );
    let session = sessions::resolve(fixture.shared(), FakeAcp::ID).unwrap();
    let state = session.acp.unwrap().offline_state();
    assert_eq!(state.acp_permission_receipts.len(), 1);
    assert_eq!(
        state.acp_permission_receipts[0].decision,
        AcpPermissionDecision::Denied
    );
    assert!(state.cards.is_empty());
    assert!(
        state
            .can
            .iter()
            .find(|cap| cap.id == "cards")
            .unwrap()
            .unavailable
            .is_some()
    );
}

#[test]
fn acp_mutations_are_not_sent_to_an_older_host() {
    let fixture = Fixture::new();
    let host = FakeAcp::start(fixture.shared(), true, FakeAcp::INSTANCE);
    let forward = crate::sessions::forward::acp_option(
        fixture.shared(),
        "enrolled-device",
        corral_protocol::acp::SessionAcpOption {
            id: FakeAcp::ID.into(),
            config_id: "mode".into(),
            expected_value: "one".into(),
            value: "two".into(),
        },
    );
    assert!(forward.is_err());
    let answer = crate::sessions::forward::card_answer(
        fixture.shared(),
        Some("enrolled-device"),
        false,
        serde_json::from_value(json!({"id":FakeAcp::ID,
            "card":format!("acp-permission:{}:{}", FakeAcp::INSTANCE, FakeAcp::NONCE),
            "answers":[{"options":["deny"]}]}))
        .unwrap(),
    );
    assert!(answer.is_err());
    assert!(
        host.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["command"] == "hello")
    );
}

#[test]
fn acp_build_live_cold_transcript_matches_and_unsafe_resume_refuses() {
    use crate::{builds, sessions};
    use corral_protocol::{
        build::BuildRemove,
        detail::{DetailBody, HostPresence},
        session::SessionCancel,
        session_host::{InputDisposition, SessionQueueKey, WithdrawOutcome},
    };

    let fixture = Fixture::new();
    let shared = fixture.shared();
    let host = FakeAcp::start(shared, false, FakeAcp::INSTANCE);
    let id = FakeAcp::ID;
    let detail = || {
        let reply = crate::views::detail_for_client(
            shared,
            serde_json::from_value(json!({"kind":"session", "id":id})).unwrap(),
            Default::default(),
            false,
            None,
        )
        .unwrap();
        let Some(DetailBody::Session(page)) = reply.body else {
            panic!("expected transcript")
        };
        page
    };
    let row = builds::rows(shared).unwrap().remove(0);
    assert_eq!(row.build.unwrap().harness.as_deref(), Some("acp"));
    assert!(row.cost_usd.is_none());
    assert!(
        row.model.is_none(),
        "ACP must not render the saved Pi route"
    );
    let live = detail();
    assert_eq!(live.host, HostPresence::Running);
    assert!(live.replyable);
    assert_eq!(live.messages.len(), 2);
    assert_eq!(live.messages[0].id, format!("{id}/input/cmd:1"));
    let request = || {
        serde_json::from_value(json!({
            "id":id,"cmd_id":"cmd:2","text":"queued input","policy":"follow_up"
        }))
        .unwrap()
    };
    let sent = sessions::send(shared, "device-1", false, request()).unwrap();
    assert_eq!(sent.entry, format!("{id}/input/cmd:2"));
    assert_eq!(sent.disposition, InputDisposition::Queued);
    let withdrawal = sessions::forward::queue_withdraw(
        shared,
        SessionQueueKey {
            id: id.into(),
            key: "cmd:2".into(),
        },
    )
    .unwrap();
    assert_eq!(withdrawal.outcome, WithdrawOutcome::Withdrawn);
    let cancel = sessions::cancel(
        shared,
        SessionCancel {
            id: id.into(),
            turn: Some(1),
        },
    )
    .unwrap();
    assert!(!cancel.cancelled);
    assert!(cancel.reason.unwrap().contains("confirmation"));

    let before_unsupported = host.requests.lock().unwrap().len();
    assert!(
        sessions::forward::model(
            shared,
            serde_json::from_value(json!({
                "id":id,"model":"pi-provider/change"
            }))
            .unwrap()
        )
        .is_err()
    );
    assert!(sessions::pause(shared, id).is_err());
    assert!(sessions::resolve(shared, &format!("{id}/child/x")).is_err());
    assert!(sessions::resume(shared, id).is_err());
    assert_eq!(host.requests.lock().unwrap().len(), before_unsupported);

    let transcript = host.dir.join(sessions::acp::TRANSCRIPT);
    drop(host);
    let cold = detail();
    assert_eq!(cold.host, HostPresence::NotRunning);
    assert!(!cold.replyable);
    assert!(
        cold.reply_refusal
            .unwrap()
            .contains("delivery unknown for input cmd:1")
    );
    assert_eq!(cold.messages, live.messages);
    assert!(sessions::send(shared, "device-2", false, request()).is_err());
    let error = sessions::relaunch(shared, id).unwrap_err();
    assert!(error.to_string().contains("writer release"));
    assert!(
        sessions::terminate(shared, id)
            .unwrap_err()
            .to_string()
            .contains("unconfirmed")
    );
    assert!(
        builds::remove_with(
            shared,
            BuildRemove {
                id: id.into(),
                dry_run: false
            },
            |_| { panic!("must not run Pi prune for an ACP checkout") }
        )
        .is_err()
    );
    assert!(transcript.is_file());
}

#[test]
fn acp_code_controls_fail_closed_on_rebound_socket_identity() {
    use crate::sessions;
    use corral_protocol::session::SessionCancel;

    let fixture = Fixture::new();
    let shared = fixture.shared();
    let host = FakeAcp::start(shared, true, "different-generation");
    let session = sessions::resolve(shared, FakeAcp::ID).unwrap();
    assert_eq!(session.role, "code");
    assert_eq!(
        session.transcript_view().1,
        corral_protocol::detail::HostPresence::Unreachable
    );
    let error = sessions::cancel(
        shared,
        SessionCancel {
            id: FakeAcp::ID.into(),
            turn: Some(1),
        },
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("identity does not match"));
    assert!(crate::builds::resume_code(shared, FakeAcp::ID).is_err());
    let requests = host.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|r| r["command"] == "hello"));
}

#[test]
fn acp_task_run_resolution_preserves_typed_placement_and_retained_input() {
    use crate::sessions;
    use corral_types::{Role, Run, SessionRef, Task};

    let fixture = Fixture::new();
    let shared = fixture.shared();
    let engine = shared.engine().unwrap();
    let root = shared.root();
    let dir = root.join("retained");
    let socket = root.join("lost.sock");
    fs::create_dir(&dir).unwrap();
    engine
        .store
        .insert_task(&Task {
            id: "T-002".into(),
            title: "fake ACP task".into(),
            ..Task::default()
        })
        .unwrap();
    let run = Run {
        id: "R1".into(),
        task: "T-002".into(),
        role: Role::Worker,
        profile: "fake-acp".into(),
        profile_snapshot: None,
        harness: "fixture".into(),
        model: None,
        effort: None,
        worktree: root.to_owned(),
        branch: "unused".into(),
        base: "unused".into(),
        base_sha: String::new(),
        session: Some(SessionRef::Acp {
            dir: dir.clone(),
            socket: socket.clone(),
            inner: Box::new(SessionRef::Process {
                dir: dir.clone(),
                pid: PID,
            }),
        }),
        started: AT.parse().unwrap(),
        ended: None,
        outcome: None,
        summary: None,
        head_sha: None,
        quiet_since: None,
    };
    engine.store.insert_run(&run).unwrap();
    private_write(
        &dir.join(sessions::acp::RECORD),
        &json!({
            "version":1, "harness":"acp", "session_id":"T-002_R1", "role":"worker",
            "profile":"fake-acp", "cwd":root, "socket":socket, "pid":PID,
            "binding":{"task":"T-002","run":"R1"},
            "instance_id":FakeAcp::INSTANCE, "generation":FakeAcp::INSTANCE, "status":"ready",
            "active_input":"initial:R1"
        })
        .to_string(),
    );
    let transcript = dir.join(sessions::acp::TRANSCRIPT);
    private_write(&transcript, "");
    for scope in ["T-002/R1", "T-002_R1"] {
        let session = sessions::resolve(shared, scope).unwrap();
        assert_eq!(session.id, "T-002_R1");
        assert_eq!(session.session, run.session);
        assert_eq!(session.transcript, Some(transcript.clone()));
        assert!(
            session
                .transcript_view()
                .2
                .unwrap()
                .contains("delivery unknown for input initial:R1")
        );
        assert!(
            sessions::relaunch(shared, scope)
                .unwrap_err()
                .to_string()
                .contains("writer release")
        );
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn acp_worker_controls_require_bound_run_and_admission_without_finishing_the_task() {
    use std::os::unix::fs::PermissionsExt;

    use crate::sessions;
    use corral_protocol::{
        detail::HostPresence, session::SessionCancel, session_host::InputDisposition,
    };
    use corral_types::{Outcome, Role, Run, SessionRef, Status, Task};

    let fixture = Fixture::new();
    let shared = fixture.shared();
    let engine = shared.engine().unwrap();
    let root = shared.root();
    let task = "T-003";
    let run_id = "R1";
    let scope = "T-003_R1";
    let dir = root.join(".corral-next/runs").join(task).join(run_id);
    let worktree = root.join("no-repo/.worktrees").join(task);
    let socket = root.join("fake-worker.sock");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    engine
        .store
        .insert_task(&Task {
            id: task.into(),
            title: "worker fixture".into(),
            status: Status::Running,
            ..Task::default()
        })
        .unwrap();
    let run = Run {
        id: run_id.into(),
        task: task.into(),
        role: Role::Worker,
        profile: "fake-acp".into(),
        profile_snapshot: None,
        harness: "fixture".into(),
        model: None,
        effort: None,
        worktree: worktree.clone(),
        branch: "unused".into(),
        base: "unused".into(),
        base_sha: String::new(),
        session: Some(SessionRef::Acp {
            dir: dir.clone(),
            socket: socket.clone(),
            inner: Box::new(SessionRef::Process {
                dir: dir.clone(),
                pid: PID,
            }),
        }),
        started: AT.parse().unwrap(),
        ended: None,
        outcome: None,
        summary: None,
        head_sha: None,
        quiet_since: None,
    };
    engine.store.insert_run(&run).unwrap();
    let digest = "a".repeat(64);
    private_write(
        &dir.join("acp-worker-launch.json"),
        &json!({
            "version":1,"task":task,"run":run_id,"root":root,"cwd":worktree,
            "profile":run.profile,"harness":run.harness,"socket":socket,
            "instance_id":FakeAcp::INSTANCE,"initial_sha256":digest,"activation_token":"not-used"
        })
        .to_string(),
    );
    let record = json!({
        "version":1,"harness":"acp","session_id":scope,"role":"worker",
        "profile":run.profile,"cwd":worktree,"socket":socket,"pid":PID,
        "binding":{"task":task,"run":run_id,"root":root,"actor":"agent","initialSha256":digest},
        "instance_id":FakeAcp::INSTANCE,"generation":FakeAcp::INSTANCE,"status":"ready",
        "active_input":"initial:R1"
    });
    let mut hello = record.clone();
    hello["protocol"] = json!(2);
    hello["task"] = json!(task);
    hello["run"] = json!(run_id);
    hello["initial_admitted"] = json!(true);
    let host = FakeAcp::listen(dir, socket, record, hello, true);
    let send = |cmd_id| {
        sessions::send(
            shared,
            "test-device",
            false,
            serde_json::from_value(json!({
                "id":scope,"cmd_id":cmd_id,"text":"owner follow-up","policy":"follow_up"
            }))
            .unwrap(),
        )
    };
    // Neither a host claim alone nor an owner using the engine's input ID can deliver input.
    assert!(
        send("cmd:1")
            .unwrap_err()
            .to_string()
            .contains("confirmed initial prompt")
    );
    assert!(
        send("initial:R1")
            .unwrap_err()
            .to_string()
            .contains("reserved")
    );
    assert!(host.requests.lock().unwrap().is_empty());

    // Seed only the engine-side delivery receipt, not a host request or an owner authority token.
    let db = rusqlite::Connection::open(engine.state_dir.join("corral.db")).unwrap();
    db.execute("INSERT INTO acp_worker_initial(task,run,input_id,state) VALUES (?1,?2,'initial:R1','delivered')",
        rusqlite::params![task, run_id]).unwrap();
    host.hello.lock().unwrap()["initial_admitted"] = json!(false);
    assert!(send("cmd:2").is_err());
    let resolved = sessions::resolve(shared, scope).unwrap();
    let (_, presence, refusal) = resolved.transcript_view();
    assert_eq!(presence, HostPresence::Running);
    assert!(refusal.unwrap().contains("initial input is not confirmed"));
    host.hello.lock().unwrap()["run"] = json!("R2");
    assert!(
        sessions::cancel(
            shared,
            SessionCancel {
                id: scope.into(),
                turn: Some(1)
            }
        )
        .is_err()
    );
    assert!(
        host.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["command"] == "hello")
    );
    host.hello.lock().unwrap()["run"] = json!(run_id);
    host.hello.lock().unwrap()["initial_admitted"] = json!(true);

    let sent = send("cmd:3").unwrap();
    assert_eq!(sent.disposition, InputDisposition::Queued);
    assert_eq!(sent.entry, format!("{scope}/input/cmd:3"));
    let cancel = sessions::cancel(
        shared,
        SessionCancel {
            id: scope.into(),
            turn: Some(1),
        },
    )
    .unwrap();
    assert!(!cancel.cancelled);
    let resolved = sessions::resolve(shared, scope).unwrap();
    let (socket, _) = resolved.host_endpoint().unwrap();
    let acp = resolved.acp.as_ref().unwrap();
    let (_, input_ready, capabilities) = acp
        .connect_live(
            socket,
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        )
        .unwrap();
    assert!(input_ready);
    let state = acp.live_state(
        serde_json::from_value(host.live_page.lock().unwrap()["state"].clone()).unwrap(),
        input_ready,
        &capabilities,
    );
    assert!(
        state
            .can
            .iter()
            .any(|cap| cap.id == "follow_up" && cap.unavailable.is_none())
    );
    assert!(
        state
            .can
            .iter()
            .filter(|cap| cap.id.starts_with("submit_"))
            .all(|cap| cap.unavailable.is_some())
    );
    assert!(!state.usage.is_reported());
    assert!(state.usage.cost_usd.is_none());
    assert_eq!(state.cards.len(), 1);
    let answer = sessions::forward::card_answer(
        shared,
        Some("test-device"),
        false,
        serde_json::from_value(json!({
            "id":scope,"card":state.cards[0].id,"answers":[{"options":["allow_once"]}]
        }))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(answer.status, "answered");
    assert_eq!(
        engine.store.require_task(task).unwrap().status,
        Status::Running
    );
    assert!(
        engine
            .store
            .latest_run(task, Role::Reviewer)
            .unwrap()
            .is_none()
    );
    sessions::terminate(shared, scope).unwrap();
    let stopped = engine.store.get_run(task, run_id).unwrap().unwrap();
    assert_eq!(stopped.outcome, Some(Outcome::Stopped));
    assert_eq!(stopped.session, run.session);
    assert_eq!(
        engine.store.require_task(task).unwrap().status,
        Status::Blocked
    );
    assert!(
        sessions::resolve(shared, scope)
            .unwrap()
            .transcript
            .is_some()
    );
    assert!(send("cmd:4").is_err());
    let requests = host.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["command"] == "submit_input")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["command"] == "shutdown")
            .count(),
        1
    );
}

#[test]
fn acp_worker_dispatch_checks_the_attached_connections_own_capability() {
    use corral_protocol::{app, device, op, rpc::ErrorCode};
    use corral_types::{Op, Role, Status, Task};

    let fixture = Fixture::new();
    let root = fixture.root();
    fs::write(
        root.join(".corral-next/corral.toml"),
        r#"
[harnesses.fixture]
acp_argv = ['unused-provider']
[profiles.external]
harness = 'fixture'
[projects.demo]
path = 'no-repository-needed'
profile = 'external'
"#,
    )
    .unwrap();
    let engine = fixture.shared().engine().unwrap();
    let id = "T-001";
    engine
        .store
        .insert_task(&Task {
            id: id.into(),
            title: "ACP worker".into(),
            project: Some("demo".into()),
            status: Status::Ready,
            ..Task::default()
        })
        .unwrap();
    let socket = fixture.unix_server();
    let mut supported = Client::connect_with(&socket, vec![app::ACP_WORKER_V1.into()]);
    let mut legacy = Client::connect_with(&socket, vec![app::ACP_SETTINGS_V1.into()]);
    let submit = |device: &mut Client, profile: Option<&str>, mode: Option<&str>| {
        device
            .call(
                op::OP_SUBMIT,
                op::OpSubmit {
                    op: Op::Dispatch {
                        id: id.into(),
                        profile: profile.map(str::to_owned),
                        base: None,
                        acp_mode: mode.map(str::to_owned),
                    },
                    force: false,
                },
            )
            .unwrap_err()
    };
    let enroll = |client: &mut Client| {
        let _: device::DeviceInfo = client.ok(
            device::DEVICE_ENROL,
            json!({"name":"Test","app_version":"test"}),
        );
    };
    let before_enrol = submit(&mut supported, None, Some("native"));
    assert_eq!(before_enrol.code, ErrorCode::Refused);
    assert!(before_enrol.message.contains("upgraded client"));
    enroll(&mut supported);
    enroll(&mut legacy);
    let inherited = submit(&mut legacy, None, None);
    assert_eq!(inherited.code, ErrorCode::Refused);
    assert!(inherited.message.contains("upgraded client"));
    let explicit = submit(&mut legacy, Some("external"), Some("native"));
    assert!(explicit.message.contains("upgraded client"));
    let incompatible = submit(&mut supported, Some("generic"), Some("native"));
    assert!(
        incompatible
            .message
            .contains("requires an ACP worker profile")
    );
    let admitted = submit(&mut supported, None, None);
    assert!(!admitted.message.contains("upgraded client"));
    assert!(engine.store.latest_run(id, Role::Worker).unwrap().is_none());
    assert!(!root.join("no-repository-needed").exists());
}
