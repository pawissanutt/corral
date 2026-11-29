use serde_json::{Value, json};

use super::journal::Journal;
use super::tool::{Call, CallState, Row, ToolState};
use super::{Section, tool_acp};
use crate::model::Id;

fn present(name: &str, args: Value, details: Value, text: &str, state: CallState) -> Option<Row> {
    let session = Id::from("B-1");
    let journal = Journal::default();
    tool_acp::present(&Call {
        name,
        args,
        details,
        text,
        state,
        session: &session,
        journal: &journal,
        lines: None,
    })
}

#[test]
fn an_executed_command_reads_as_run_with_its_lines() {
    let row = present(
        "acp_execute",
        json!({ "kind": "execute", "title": "ls -la" }),
        Value::Null,
        "a\nb\n",
        CallState::Done,
    )
    .expect("an acp call has a row");
    assert_eq!(row.verb, "run");
    assert_eq!(row.target, "ls -la");
    assert_eq!(row.outcome, "2 lines");
    assert_eq!(row.state, ToolState::Ok);
}

#[test]
fn an_edit_shows_its_patch_as_a_diff() {
    let details = json!({
        "kind": "edit",
        "diffs": [{
            "path": "src/a.rs",
            "patch": "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-a\n+b\n"
        }]
    });
    let row = present("acp_edit", Value::Null, details, "", CallState::Done)
        .expect("an acp call has a row");
    assert_eq!(row.verb, "edit");
    assert_eq!(row.outcome, "1 file changed");
    assert!(matches!(row.expanded.first(), Some(Section::Diff { .. })));
}

#[test]
fn a_call_of_another_tool_is_not_an_acp_row() {
    assert!(present("read", Value::Null, Value::Null, "", CallState::Done).is_none());
}
