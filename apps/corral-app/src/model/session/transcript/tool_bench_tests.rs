//! A long tool-heavy transcript built collapsed and with every row opened, timed. Ignored by
//! default: run with `cargo test --release tool_bench -- --ignored --nocapture` to compare
//! before and after a change to how tool rows are built.

use std::time::Instant;

use corral_protocol::detail::{DetailRef, SessionItem, SessionToolState};

use super::super::Ui;
use super::group_tests::{ID, feed_with, said};
use super::{EXPAND_ALL, MessageItem};
use crate::model::Id;

/// `calls` Bash calls, each with `rows` lines of output and its recorded call and result.
fn tool_heavy(calls: usize, rows: usize) -> crate::model::daemon::Feed {
    let messages = (0..calls)
        .map(|n| {
            let output: String = (0..rows)
                .map(|row| format!("call {n} line {row}: compiling crate-{row} v0.1.0\n"))
                .collect();
            let arguments = serde_json::json!({ "command": format!("cargo build -p crate-{n}") });
            let call = serde_json::json!({
                "type": "toolCall", "id": format!("c{n}"), "name": "bash", "arguments": arguments
            });
            let result = serde_json::json!({
                "role": "toolResult", "toolCallId": format!("c{n}"),
                "content": [{ "type": "text", "text": output }],
                "details": { "exit_code": 0, "text": output }
            });
            let item = SessionItem::ToolCall {
                call_id: format!("c{n}"),
                name: "bash".into(),
                arguments: arguments.to_string(),
                summary: String::new(),
                state: SessionToolState::Done,
                paired: true,
                call: Some(call.to_string()),
                output: Some(output),
                result: Some(result.to_string()),
                elapsed_ms: Some(1200),
                diff: None,
                content: None,
            };
            let prose = SessionItem::Text {
                text: format!("Step {n} built."),
            };
            said("assistant", "2026-11-15T10:00:00Z", vec![item, prose])
        })
        .collect();
    feed_with(messages)
}

fn body_bytes(view: &super::Transcript) -> usize {
    view.messages
        .iter()
        .flat_map(|message| &message.items)
        .map(|item| match item {
            MessageItem::Tool(tool) => format!("{:?}", tool.body).len(),
            MessageItem::Group(group) => format!("{:?}", group.rows).len(),
            _ => 0,
        })
        .sum()
}

#[test]
#[ignore = "timing; run explicitly"]
fn tool_bench() {
    let feed = tool_heavy(400, 200);
    let id = Id::from(ID);
    let target = DetailRef::Session { id: ID.into() };
    let mut all = Ui::default();
    all.expanded.insert(EXPAND_ALL.into());
    for (name, ui) in [("collapsed", Ui::default()), ("expand all", all)] {
        let runs = 20;
        let started = Instant::now();
        let mut bytes = 0;
        for _ in 0..runs {
            let view = super::transcript(&id, &ui, feed.detail(&target), &feed);
            bytes = body_bytes(&view);
        }
        let each = started.elapsed() / runs;
        println!("tool_bench {name}: {each:?} per build, opened body {bytes} debug bytes");
    }
}
