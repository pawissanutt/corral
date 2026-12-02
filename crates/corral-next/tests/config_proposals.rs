#![cfg(unix)]

use std::{
    fs,
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    process::Command,
    thread,
};

use corral_protocol::{
    self as wire, config as cfg,
    frame::{Frame, FrameKind, read_frame, write_frame},
    rpc::{self, Request},
};
use serde_json::{Value, json};

const ID: &str = "0123456789abcdef0123456789abcdef";

fn workspace() -> (tempfile::TempDir, UnixListener) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join(".corral-next");
    fs::create_dir(&state).unwrap();
    let socket = UnixListener::bind(state.join("daemon.sock")).unwrap();
    (dir, socket)
}

fn cli(root: &Path, args: &[&str], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_corral-next"))
        .current_dir(root)
        .env("CORRAL_NEXT_ROOT", root)
        .env("CORRAL_ACTOR", "assistant")
        .arg("config")
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn request(stream: &mut UnixStream, method: &str) -> Request {
    let frame = read_frame(stream).unwrap().unwrap();
    assert_eq!((frame.kind, frame.stream), (FrameKind::Control, 0));
    let request: Request = serde_json::from_slice(&frame.payload).unwrap();
    assert_eq!(request.method, method);
    request
}

fn reply(stream: &mut UnixStream, request: Request, outcome: rpc::ResponseOutcome) {
    let payload = serde_json::to_vec(&rpc::Response {
        jsonrpc: rpc::JSONRPC.into(),
        id: request.id,
        outcome,
    })
    .unwrap();
    write_frame(
        stream,
        &Frame {
            kind: FrameKind::Control,
            stream: 0,
            payload,
        },
    )
    .unwrap();
}

fn accept(listener: &UnixListener, supported: bool) -> UnixStream {
    let (mut stream, _) = listener.accept().unwrap();
    let hello = request(&mut stream, wire::HELLO);
    assert_eq!(hello.params["client"]["kind"], "cli");
    assert_eq!(hello.params["caps"], json!([cfg::CONFIG_CHANGE_SETS_V1]));
    let welcome = wire::Welcome {
        proto: wire::Proto {
            major: wire::PROTO_MAJOR,
            minor: wire::PROTO_MINOR,
        },
        caps: supported
            .then(|| cfg::CONFIG_CHANGE_SETS_V1.into())
            .into_iter()
            .collect(),
        daemon: wire::DaemonInfo {
            version: "fixture".into(),
            store: "fixture".into(),
            epoch: 1,
            build: None,
        },
        health: wire::Health::down(),
    };
    reply(
        &mut stream,
        hello,
        rpc::ResponseOutcome::Result {
            result: json!(welcome),
        },
    );
    stream
}

#[test]
fn proposal_cli_uses_the_daemon_catalog_and_recovers_the_same_submission() {
    let (dir, listener) = workspace();
    let submit = json!({"submission":"fixture-token", "change_set":{"version":1, "edits":[
        {"field":"limits.another_scalar", "value":5},
        {"field":"automation.agents", "id":"scout", "profile":"pi", "instructions":"private fixture text"},
        {"field":"automation.rules", "id":"scout", "agent":"scout", "enabled":true,
         "trigger":{"kind":"utc_cron", "expression":"0 9 * * *"}}
    ]}});
    fs::write(
        dir.path().join("change.json"),
        serde_json::to_vec(&submit).unwrap(),
    )
    .unwrap();
    let mut catalog = json!(cfg::ChangeCatalog::v1());
    let future_field = json!({"field":"limits.another_scalar","operations":["set"], "description":"Set a positive limit."});
    catalog["fields"]
        .as_array_mut()
        .unwrap()
        .push(future_field.clone());
    let expires_at = "2026-12-01T08:00:00Z";
    let pending =
        json!({"id":ID, "state":"pending", "expires_at":expires_at, "saved_revision":null});
    let saved = json!({"id":ID, "state":"saved", "expires_at":expires_at, "saved_revision":"fixture-revision"});
    let server = thread::spawn({
        let (pending, saved) = (pending.clone(), saved.clone());
        move || {
            for (method, params, result) in [
                (cfg::CONFIG_CHANGE_CATALOG, json!({}), catalog),
                (cfg::CONFIG_CHANGE_PREPARE, submit.clone(), pending.clone()),
                (cfg::CONFIG_CHANGE_PREPARE, submit, pending),
                (cfg::CONFIG_CHANGE_STATUS, json!({"id":ID}), saved),
            ] {
                let mut stream = accept(&listener, true);
                let request = request(&mut stream, method);
                assert_eq!(request.params, params);
                reply(
                    &mut stream,
                    request,
                    rpc::ResponseOutcome::Result { result },
                );
            }
        }
    });

    let described = cli(dir.path(), &["describe", "limits.another_scalar"], 0);
    assert_eq!(described["fields"], json!([future_field]));
    let args = ["propose", "--file", "change.json"];
    fs::write(
        dir.path().join("bad.json"),
        r#"{"unexpected":"not for output"}"#,
    )
    .unwrap();
    let invalid = cli(dir.path(), &["propose", "--file", "bad.json"], 2);
    assert_eq!(invalid["state"], "invalid");
    assert!(!invalid.to_string().contains("not for output"));
    assert_eq!(cli(dir.path(), &args, 0), pending);
    assert_eq!(cli(dir.path(), &args, 0), pending);
    assert_eq!(
        cli(dir.path(), &["status", &"f".repeat(64 * 1024)], 2)["state"],
        "invalid"
    );
    assert_eq!(cli(dir.path(), &["status", ID], 0), saved);
    server.join().unwrap();
}

#[test]
fn legacy_daemon_reports_unsupported_without_a_config_request() {
    let (dir, listener) = workspace();
    let server = thread::spawn(move || {
        let mut stream = accept(&listener, false);
        assert!(read_frame(&mut stream).unwrap().is_none());
    });
    assert_eq!(cli(dir.path(), &["describe"], 2)["state"], "unsupported");
    server.join().unwrap();
}
