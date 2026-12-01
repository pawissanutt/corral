use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener},
    thread,
};

use serde_json::{Value, json};

use super::*;
use crate::{SessionRef, config::shell_quote};

#[test]
fn dispatched_pi_worker_passes_snapshot_in_private_profile_file() {
    let cx = Fixture::new(&[]);
    cx.runner.set_start_hook(|launch| {
        let (_, host_args) = launch.command.rsplit_once(" --socket ").unwrap();
        let (quoted_socket, profile) = host_args.split_once(" --profile-file ").unwrap();
        let socket = quoted_socket[1..quoted_socket.len() - 1].replace("'\\''", "'");
        let profile_file = launch.dir.join("profile.json");
        assert_eq!(profile, shell_quote(profile_file.to_str().unwrap())?);
        assert_eq!(
            fs::metadata(profile_file)?.permissions().mode() & 0o777,
            0o600
        );
        let listener = UnixListener::bind(&socket)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
        thread::spawn(move || {
            let (mut connection, _) = listener.accept().unwrap();
            fs::remove_file(socket).unwrap();
            let mut line = String::new();
            BufReader::new(&connection).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["command"], "hello");
            writeln!(
                connection,
                "{}",
                json!({
                    "id": request["id"], "version": 2, "ok": true,
                    "result": {"protocol": 2, "role": "worker", "session_id": "fixture",
                               "session_file": "transcript.jsonl", "pid": 1234},
                })
            )
            .unwrap();
        });
        Ok(())
    });
    let id = cx.backlog("Pi worker");
    let run = cx.engine.dispatch(&id, Some("pi"), None, false).unwrap();
    let Some(SessionRef::Pi { dir, .. }) = &run.session else {
        panic!("expected Pi session");
    };
    let stored = cx.engine.store.get_run(&id, &run.id).unwrap().unwrap();
    let profile: Value =
        serde_json::from_slice(&fs::read(dir.join("profile.json")).unwrap()).unwrap();
    assert_eq!(profile["kind"], "pi");
    assert_eq!(profile["digest"].as_str().unwrap().len(), 64);
    assert_eq!(stored.profile_snapshot.as_ref(), Some(&profile));
    assert_eq!(run.profile_snapshot, stored.profile_snapshot);
}

#[test]
fn dispatched_command_worker_records_snapshot_without_a_profile_file() {
    let cx = Fixture::new(&[]);
    let id = cx.backlog("command worker");
    let run = cx.dispatch(&id);
    let stored = cx.engine.store.get_run(&id, &run.id).unwrap().unwrap();
    let snapshot = stored.profile_snapshot.unwrap();
    assert_eq!(snapshot["name"], "generic");
    assert_eq!(snapshot["kind"], "command");
    let [launch] = cx.runner.starts().try_into().unwrap();
    assert!(!launch.command.contains("--profile-file"));
    assert!(!launch.dir.join("profile.json").exists());
}
