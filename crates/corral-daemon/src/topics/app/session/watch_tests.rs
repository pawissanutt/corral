use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use corral_engine::runner::ProcessRunner;
use serde_json::{Value, json};

use super::{LivePage, LiveReader};
use crate::state::Shared;

const ID: &str = "B-watch";
const AT: &str = "2026-11-15T00:00:00Z";

struct Fixture {
    _dir: tempfile::TempDir,
    shared: Shared,
    listener: UnixListener,
    hello: Value,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let build = root.join("pi-data/build").join(ID);
        fs::create_dir_all(&build).unwrap();
        let path = root.join("host.sock");
        let transcript = build.join("pi.jsonl");
        fs::write(&transcript, "").unwrap();
        fs::write(
            build.join("session.json"),
            json!({
                "id": ID, "name": "watch", "workspaceRoot": root, "repoRoot": root,
                "worktree": root, "here": true, "created": AT, "updated": AT,
                "sessionFile": build.join("retained.jsonl"), "socket": path,
            })
            .to_string(),
        )
        .unwrap();
        Self {
            _dir: dir,
            shared: Shared::new(root, Some(Arc::new(|| Box::new(ProcessRunner)))).unwrap(),
            listener: listen(&path),
            hello: json!({
                "protocol": 2, "role": "build", "session_id": ID,
                "session_file": transcript, "pid": std::process::id(),
            }),
        }
    }

    fn watch(&self, after: [u64; 2], instance: &str, lifecycle: Value, live: Value) -> Exchange {
        Exchange(
            "watch_since",
            json!({"lifecycle": after[0], "live": after[1]}),
            json!({"ok":true, "result": {
                "hello": self.hello, "instance": instance, "lifecycle": lifecycle, "live": live,
            }}),
        )
    }

    fn visit(&self, reader: &mut LiveReader, script: Vec<Exchange>) -> anyhow::Result<LivePage> {
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                for exchange in script {
                    exchange.respond(accept(&self.listener));
                }
            });
            let page = reader.read(&self.shared, ID);
            worker.join().unwrap();
            assert_eq!(
                self.listener.accept().unwrap_err().kind(),
                ErrorKind::WouldBlock,
                "unexpected extra host visit"
            );
            page
        })
    }
}

fn listen(path: &Path) -> UnixListener {
    let listener = UnixListener::bind(path).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn accept(listener: &UnixListener) -> UnixStream {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("expected a host visit: {error}"),
        }
    }
}

struct Exchange(&'static str, Value, Value);

impl Exchange {
    fn result(command: &'static str, args: Value, result: Value) -> Self {
        Self(command, args, json!({"ok": true, "result": result}))
    }

    fn respond(self, stream: UnixStream) {
        let timeout = Some(Duration::from_secs(1));
        stream.set_read_timeout(timeout).unwrap();
        stream.set_write_timeout(timeout).unwrap();
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let Self(command, args, mut reply) = self;
        assert_eq!(request["command"], command);
        assert_eq!(request["args"], args);
        if reply.is_null() {
            return;
        } // EOF after accepting and reading the whole request.
        reply["version"] = json!(2);
        reply["id"] = request["id"].clone();
        writeln!(stream.get_mut(), "{reply}").unwrap();
    }
}

fn lifecycle(seq: u64) -> Value {
    json!({"last": seq, "next": seq})
}

fn live(last: u64, first: u64) -> Value {
    let events: Vec<_> = (first..=last)
        .map(|seq| json!({"seq": seq, "at": AT, "kind": "live_queue", "steer": 0, "follow_up": 0}))
        .collect();
    json!({"last": last, "next": last, "events": events, "more": false})
}

#[test]
fn build_watch_one_visit_per_pass_across_fast_restart() {
    let fixture = Fixture::new();
    let mut reader = LiveReader::default();
    let initial = fixture.watch([0, 0], "first", lifecycle(2), live(1, 1));
    let page = fixture.visit(&mut reader, vec![initial]).unwrap();
    assert_eq!((page.generation, page.next), (Some(1), 1));
    assert_eq!(page.events.len(), 1);

    // A replacement can run past both old cursors before the next read on the same path.
    let restart = fixture.watch([2, 1], "second", lifecycle(3), live(2, 2));
    let page = fixture.visit(&mut reader, vec![restart]).unwrap();
    assert_eq!((page.generation, page.next), (Some(2), 0));
    assert!(page.events.is_empty());
    let replay = fixture.watch([0, 0], "second", lifecycle(3), live(2, 1));
    let page = fixture.visit(&mut reader, vec![replay]).unwrap();
    assert_eq!((page.generation, page.next), (Some(2), 2));
    assert_eq!(page.events.len(), 2);

    // A bad page or EOF on an established connection must not displace the live
    // host's journal with the retained record's path, or advance either ring.
    for eof in [false, true] {
        let mut malformed = fixture.watch([3, 2], "second", lifecycle(3), live(3, 3));
        if eof {
            malformed.2 = Value::Null;
        } else {
            malformed.2["result"]["live"]["events"] = json!(false);
        }
        let hello = Exchange::result("hello", json!({}), fixture.hello.clone());
        assert!(fixture.visit(&mut reader, vec![malformed, hello]).is_err());
        assert_eq!(
            reader.journal.as_deref(),
            Some(Path::new(fixture.hello["session_file"].as_str().unwrap()))
        );
        assert_eq!((reader.cursors.lifecycle, reader.cursors.live), (3, 2));
    }

    let mut wrong = fixture.watch([3, 2], "second", lifecycle(3), live(3, 3));
    wrong.2["result"]["hello"]["session_id"] = json!("B-other");
    assert!(fixture.visit(&mut reader, vec![wrong]).is_err());
    assert_eq!(reader.cursors.live, 2);
}

#[test]
fn build_watch_falls_back_only_for_old_hosts_and_recovers_the_fast_path() {
    let fixture = Fixture::new();
    let mut reader = LiveReader::default();
    let probe = || {
        Exchange(
            "watch_since",
            json!({"lifecycle":0,"live":0}),
            json!({"ok":false,"error":{"code":"unknown_command","reason":"unsupported"}}),
        )
    };
    let old = |seq: u64, commands: &mut Vec<_>| {
        commands.extend([
            Exchange::result("hello", json!({}), fixture.hello.clone()),
            Exchange::result("events_since", json!({"seq":seq}), lifecycle(1)),
            Exchange::result("live_since", json!({"seq":seq}), live(1, seq + 1)),
        ]);
    };
    let mut first = vec![probe()];
    old(0, &mut first);
    assert_eq!(fixture.visit(&mut reader, first).unwrap().next, 1);
    let mut legacy = Vec::new();
    old(1, &mut legacy);
    assert!(
        fixture
            .visit(&mut reader, legacy)
            .unwrap()
            .events
            .is_empty()
    );

    let mut modern = fixture.hello.clone();
    modern["watch_since"] = json!(true);
    let upgrade = vec![
        Exchange::result("hello", json!({}), modern),
        fixture.watch([1, 1], "modern", lifecycle(1), live(2, 2)),
    ];
    let page = fixture.visit(&mut reader, upgrade).unwrap();
    assert_eq!((page.generation, page.next), (Some(2), 0));
    let replay = fixture.watch([0, 0], "modern", lifecycle(1), live(2, 1));
    assert_eq!(
        fixture
            .visit(&mut reader, vec![replay])
            .unwrap()
            .events
            .len(),
        2
    );
}
