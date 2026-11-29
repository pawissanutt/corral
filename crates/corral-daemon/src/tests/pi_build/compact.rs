use std::{
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
};

use corral_protocol::session_state::{Activity, SessionMode, SessionState};

use super::*;

const SESSION: &str = "B-compact";
const INSTRUCTIONS: &str = "Keep the owner notes";
const REFUSAL: &str = "No more context to compact";

#[test]
fn compact_does_not_block_live_state_or_queue_on_the_initiating_connection() {
    let fixture = Fixture::new();
    let (_host, started) = HeldCompact::start(&fixture);
    crate::topics::start_session_live(fixture.shared()).unwrap();
    let mut owner = Client::connect_with(
        &fixture.unix_server(),
        vec![wire::BUILD_V1.into(), wire::app::SESSION_STATE_V1.into()],
    );
    owner.ok::<()>(
        wire::SUB_OPEN,
        json!({"topic": "session", "scope": SESSION}),
    );
    let (cursor, initial) = state(&mut owner);
    assert!(initial.activity.is_none());
    owner.ok::<()>(
        wire::SUB_ACK,
        json!({"topic": "session", "scope": SESSION, "cursor": cursor}),
    );

    send(
        &mut owner,
        2,
        SESSION_ACTION,
        json!({"id": SESSION, "action": "compact", "instructions": INSTRUCTIONS}),
    );
    let (mut compact, request) = started.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(request["args"], json!({"instructions": INSTRUCTIONS}));
    let (_, live) = state(&mut owner);
    assert_eq!(live.activity.unwrap().phase, "compacting");
    let queued: SessionSent = owner.ok(
        SESSION_SEND,
        json!({"id": SESSION, "cmd_id": "app:1", "text": "next owner message", "policy": "follow_up"}),
    );
    assert_eq!(queued.entry, format!("{SESSION}/input/app:1"));
    assert_eq!(queued.disposition, InputDisposition::Queued);

    // The compaction reply is gated until we have received both the live phase and the ack.
    host_reply(&mut compact, &request, Ok(json!({"text": "compacted"}))).unwrap();
    let rpc::ResponseOutcome::Result { result } = receive(&mut owner, 2) else {
        panic!("compaction success was not forwarded");
    };
    let done: SessionActionDone = serde_json::from_value(result).unwrap();
    assert_eq!(done.text.as_deref(), Some("compacted"));

    let error = owner
        .call(SESSION_ACTION, json!({"id": SESSION, "action": "compact"}))
        .unwrap_err();
    assert_eq!(error.code, rpc::ErrorCode::Refused);
    assert_eq!(error.message, REFUSAL);
}

fn send(client: &mut Client, id: u64, method: &str, params: Value) {
    write_frame(
        &mut client.0,
        &Frame {
            kind: FrameKind::Control,
            stream: 0,
            payload: serde_json::to_vec(&rpc::Request {
                jsonrpc: rpc::JSONRPC.into(),
                id: json!(id),
                method: method.into(),
                params,
            })
            .unwrap(),
        },
    )
    .unwrap();
}

fn receive(client: &mut Client, id: u64) -> rpc::ResponseOutcome<Value> {
    let frame = read_frame(&mut client.0).unwrap().unwrap();
    let reply: rpc::Response = serde_json::from_slice(&frame.payload).unwrap();
    assert_eq!(reply.id, json!(id));
    reply.outcome
}

fn state(client: &mut Client) -> (wire::subscription::BoardCursor, SessionState) {
    let frame = read_frame(&mut client.0).unwrap().unwrap();
    let delta: rpc::Notification<SubDelta> = serde_json::from_slice(&frame.payload).unwrap();
    let SubDelta::Session {
        scope,
        cursor,
        state: Some(state),
        ..
    } = delta.params
    else {
        panic!("expected a session state replacement");
    };
    assert_eq!(scope, SESSION);
    (cursor, *state)
}

/// A fake Pi host that leaves the compact socket open while serving reads and input on others.
struct HeldCompact(PathBuf, Option<JoinHandle<()>>);

impl HeldCompact {
    fn start(fixture: &Fixture) -> (Self, Receiver<(UnixStream, Value)>) {
        let dir = dir(fixture, SESSION);
        let socket = fixture.root().join("compact.sock");
        fs::create_dir_all(&dir).unwrap();
        save_record(&dir, fixture.root(), &socket, false);
        let transcript = dir.join("pi.jsonl");
        fs::write(&transcript, "").unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        let (started, pending) = mpsc::channel();
        let handle = thread::spawn(move || {
            let mut state = SessionState {
                mode: SessionMode::Headless,
                ..SessionState::default()
            };
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                if line.is_empty() {
                    continue;
                }
                if line == "stop\n" {
                    break;
                }
                let request: Value = serde_json::from_str(&line).unwrap();
                let result = match request["command"].as_str().unwrap() {
                    "hello" => Ok(
                        json!({"protocol": 2, "role": "build", "session_id": SESSION,
                        "session_file": transcript, "pid": PID}),
                    ),
                    "events_since" => {
                        Ok(json!({"last": 0, "next": 0, "events": [], "more": false}))
                    }
                    "live_since" => Ok(
                        json!({"last": 0, "next": 0, "events": [], "more": false, "state": state}),
                    ),
                    "compact" if state.activity.is_none() => {
                        state.activity = Some(Activity {
                            phase: "compacting".into(),
                            since: AT.into(),
                            retry_at: None,
                        });
                        started.send((stream, request)).unwrap();
                        continue;
                    }
                    "compact" => Err(("refused", REFUSAL)),
                    "submit_input" => {
                        assert!(state.activity.is_some());
                        assert_eq!(request["args"]["text"], "next owner message");
                        assert_eq!(request["args"]["busy_policy"], "follow_up");
                        Ok(
                            json!({"request_id": request["id"], "input": request["args"]["input_id"],
                            "disposition": "queued"}),
                        )
                    }
                    _ => Err(("unknown_command", "unexpected host call")),
                };
                let _ = host_reply(&mut stream, &request, result);
            }
        });
        (Self(socket, Some(handle)), pending)
    }
}

impl Drop for HeldCompact {
    fn drop(&mut self) {
        let _ = UnixStream::connect(&self.0).and_then(|mut stream| stream.write_all(b"stop\n"));
        let joined = self.1.take().unwrap().join();
        if !thread::panicking() {
            joined.unwrap();
        }
    }
}

fn host_reply(
    stream: &mut UnixStream,
    request: &Value,
    outcome: Result<Value, (&str, &str)>,
) -> std::io::Result<()> {
    let id = &request["id"];
    let reply = match outcome {
        Ok(result) => json!({"id": id, "version": 2, "ok": true, "result": result}),
        Err((code, reason)) => {
            json!({"id": id, "version": 2, "ok": false, "error": {"code": code, "reason": reason}})
        }
    };
    writeln!(stream, "{reply}")
}
