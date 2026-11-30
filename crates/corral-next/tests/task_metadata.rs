use std::{path::Path, process::Command};

use corral_engine::{Blocked, Engine, Status};
use serde_json::{Value, json};

fn cli(root: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new(env!("CARGO_BIN_EXE_corral-next"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn json_cli(root: &Path, args: &[&str]) -> Value {
    let mut options = vec!["--json"];
    options.extend_from_slice(args);
    serde_json::from_slice(&cli(root, &options)).unwrap()
}

#[test]
fn filed_board_status_is_ordered_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    cli(root, &["init"]);
    let first = json_cli(root, &["new", "First", "--size", "s", "--tag", "ui"]);
    let second = json_cli(root, &["new", "Second"]);
    let ids = [&first, &second].map(|value| value["task"]["id"].as_str().unwrap());
    let engine = Engine::open(root).unwrap();
    let mut first = engine.store.require_task(ids[0]).unwrap();
    first.status = Status::Blocked;
    first.blocked = Some(Blocked {
        reason: "Waiting for owner".to_owned(),
        detail: Some("Not in the board projection".to_owned()),
        next: vec![],
    });
    first.depends_on = vec![ids[1].to_owned()];
    first.body = "Not in the board projection".to_owned();
    engine.store.update_task(&first).unwrap();
    let missing = "T-999";
    let rows = json_cli(root, &["board-status", "--", ids[1], missing, ids[0]]);
    assert_eq!(rows[0]["id"], ids[1]);
    assert_eq!(rows[1]["id"], missing);
    assert!(
        rows[1]["error"]
            .as_str()
            .unwrap()
            .contains("does not exist")
    );
    assert_eq!(
        rows[2],
        json!({ "id": ids[0], "status": "blocked", "title": "First", "project": null,
        "size": "s", "difficulty": null, "tags": ["ui"], "depends_on": [ids[1]], "blocked": { "reason": "Waiting for owner" } })
    );
    assert_eq!(
        json_cli(root, &["board-status", "--status-only", ids[0]]),
        json!([{ "id": ids[0], "status": "blocked" }])
    );

    // Even a few edited titles can exceed the Pi child's output budget in aggregate.
    let mut second = engine.store.require_task(ids[1]).unwrap();
    for task in [&mut first, &mut second] {
        task.title = "x".repeat(135 * 1024);
        engine.store.update_task(task).unwrap();
    }
    let page = cli(root, &["--json", "board-status", ids[0], ids[1]]);
    assert!(page.len() < 256 * 1024);
    let rows: Value = serde_json::from_slice(&page).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], ids[0]);
    assert_eq!(json_cli(root, &["board-status", ids[1]])[0]["id"], ids[1]);

    let too_many = Command::new(env!("CARGO_BIN_EXE_corral-next"))
        .arg("--root")
        .arg(root)
        .args(["--json", "board-status", "--"])
        .args([ids[0]; 101])
        .output()
        .unwrap();
    assert!(!too_many.status.success());
    assert!(too_many.stdout.is_empty());
}

#[test]
fn task_metadata_survives_cli_reopen_and_supports_replacement_and_clearing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    cli(root, &["init"]);
    let plain = json_cli(root, &["new", "No estimates"]);
    let tagged = json_cli(
        root,
        &[
            "new",
            "Small but hard",
            "--size",
            "xs",
            "--difficulty",
            "hard",
            "--tag",
            "bug",
            "--tag",
            "Payments, EU",
            "--tag",
            "bug",
        ],
    );
    let plain_id = plain["task"]["id"].as_str().unwrap();
    let tagged_id = tagged["task"]["id"].as_str().unwrap();
    let list = json_cli(root, &["list"]);
    let tasks = list.as_array().unwrap();
    assert_eq!(tasks[0]["id"], plain_id);
    assert_eq!(tasks[0]["size"], Value::Null);
    assert_eq!(tasks[0]["difficulty"], Value::Null);
    assert_eq!(tasks[0]["tags"], json!([]));
    assert_eq!(tasks[1]["id"], tagged_id);
    assert_eq!(tasks[1]["size"], "xs");
    assert_eq!(tasks[1]["difficulty"], "hard");
    assert_eq!(tasks[1]["tags"], json!(["bug", "Payments, EU"]));
    let text = String::from_utf8(cli(root, &["show", plain_id])).unwrap();
    assert!(text.contains("Size: unset"));
    assert!(text.contains("Difficulty: unset"));
    let text = String::from_utf8(cli(root, &["list"])).unwrap();
    assert!(text.lines().any(|line| line.starts_with(tagged_id)
        && line.contains("xs")
        && line.contains("hard")
        && line.contains("Payments, EU")));

    cli(
        root,
        &["edit", tagged_id, "--size", "l", "--tag", "Payments, EU"],
    );
    let edited = json_cli(root, &["show", tagged_id]);
    assert_eq!(edited["task"]["size"], "l");
    assert_eq!(edited["task"]["difficulty"], "hard");
    assert_eq!(edited["task"]["tags"], json!(["Payments, EU"]));

    cli(root, &["edit", tagged_id, "--difficulty", "standard"]);
    assert_eq!(
        json_cli(root, &["show", tagged_id])["task"]["difficulty"],
        "standard"
    );
    cli(
        root,
        &[
            "edit",
            tagged_id,
            "--size=",
            "--difficulty=",
            "--clear-tags",
        ],
    );
    let cleared = json_cli(root, &["show", tagged_id]);
    assert_eq!(cleared["task"]["size"], Value::Null);
    assert_eq!(cleared["task"]["difficulty"], Value::Null);
    assert_eq!(cleared["task"]["tags"], json!([]));
}
