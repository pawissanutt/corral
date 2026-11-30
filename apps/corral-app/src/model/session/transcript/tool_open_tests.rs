use corral_protocol::detail::{DetailRef, SessionItem, SessionToolState};

use super::super::Ui;
use super::group_tests::{ID, feed_with, said};
use super::tool_open::{PREVIEW_BYTES, PREVIEW_LINES};
use super::{Action, EXPAND_ALL, MessageItem, RAW_DETAILS, Section, Tool};
use crate::model::Id;
use crate::model::daemon::Feed;

const KEY: &str = "call:c1";

/// A settled Bash call with `rows` output lines and its recorded call and result.
fn bash(rows: usize) -> SessionItem {
    let output: String = (0..rows).map(|row| format!("line {row}\n")).collect();
    let arguments = r#"{"command":"cargo build"}"#;
    SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "bash".into(),
        arguments: arguments.into(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: Some(format!(
            r#"{{"type":"toolCall","name":"bash","arguments":{arguments}}}"#
        )),
        output: Some(output.clone()),
        result: Some(
            serde_json::json!({"role": "toolResult", "details": {"exit_code": 0, "text": output}})
                .to_string(),
        ),
        elapsed_ms: Some(1200),
        diff: None,
        content: None,
    }
}

fn row(feed: &Feed, ui: &Ui) -> Tool {
    let target = DetailRef::Session { id: ID.into() };
    let view = super::transcript(&Id::from(ID), ui, feed.detail(&target), feed);
    view.messages
        .iter()
        .flat_map(|message| &message.items)
        .find_map(|item| match item {
            MessageItem::Tool(tool) => Some(tool.clone()),
            _ => None,
        })
        .expect("one tool row")
}

fn ui(raw_tools: bool, keys: &[&str]) -> Ui {
    let mut ui = Ui {
        raw_tools,
        ..Ui::default()
    };
    ui.expanded.extend(keys.iter().map(|key| (*key).to_owned()));
    ui
}

fn labels(body: &[Section]) -> Vec<&str> {
    body.iter()
        .filter_map(|section| match section {
            Section::Text { label, .. } | Section::Diff { label, .. } => Some(label.as_str()),
            Section::Prose(_) => None,
        })
        .collect()
}

fn output(tool: &Tool) -> &str {
    tool.body
        .iter()
        .find_map(|section| match section {
            Section::Text { label, text } if label == "output" => Some(text.as_str()),
            _ => None,
        })
        .expect("the output shows")
}

#[test]
fn a_first_expansion_shows_command_and_output_without_the_raw_record() {
    let feed = feed_with(vec![said(
        "assistant",
        "2026-11-15T10:00:00Z",
        vec![bash(3)],
    )]);
    let folded = row(&feed, &ui(true, &[]));
    assert!(folded.action.is_some() && folded.body.is_empty() && folded.raw.is_none());
    // Off by default: no raw control at all.
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(labels(&opened.body), ["command", "output"]);
    assert!(opened.raw.is_none() && opened.more_output.is_none());
    // Allowed: a separate control, its record not formatted until it is pressed.
    let allowed = row(&feed, &ui(true, &[KEY]));
    assert_eq!(labels(&allowed.body), ["command", "output"]);
    let raw = allowed.raw.expect("Show raw details is offered");
    assert!(!raw.open && raw.body.is_empty());
    assert_eq!(raw.label, "Show raw details");
    let Action::Expand { key, fetch, .. } = &raw.action else {
        panic!("the control toggles its own key");
    };
    assert_eq!(
        (key.as_str(), fetch),
        (format!("{KEY}{RAW_DETAILS}").as_str(), &None)
    );
    let shown = row(&feed, &ui(true, &[KEY, key]));
    let raw = shown.raw.expect("still offered");
    assert!(raw.open);
    assert_eq!(
        labels(&raw.body),
        ["arguments", "recorded call", "recorded result"]
    );
    assert_eq!(labels(&shown.body), ["command", "output"]);
    // Its key alone opens nothing once the device stops allowing it.
    assert!(row(&feed, &ui(false, &[KEY, key])).raw.is_none());
}

#[test]
fn expand_all_opens_readable_rows_only() {
    let feed = feed_with(vec![said(
        "assistant",
        "2026-11-15T10:00:00Z",
        vec![bash(80)],
    )]);
    let all = row(&feed, &ui(true, &[EXPAND_ALL]));
    assert!(all.open);
    assert_eq!(labels(&all.body), ["command", "output"]);
    assert!(!all.raw.expect("offered").open);
    assert!(!all.more_output.expect("bounded").open);
}

#[test]
fn long_output_is_bounded_until_show_more_output() {
    let feed = feed_with(vec![said(
        "assistant",
        "2026-11-15T10:00:00Z",
        vec![bash(200)],
    )]);
    let first = row(&feed, &ui(false, &[KEY]));
    assert_eq!(output(&first).lines().count(), PREVIEW_LINES);
    let more = first.more_output.as_ref().expect("Show more output");
    assert_eq!(more.label, "Show more output · 160 lines more");
    let Action::Expand { key, .. } = &more.action else {
        panic!("Show more output toggles its own key");
    };
    let whole = row(&feed, &ui(false, &[KEY, key]));
    assert_eq!(output(&whole).lines().count(), 200);
    assert_eq!(
        whole.more_output.expect("Show less").label,
        "Show less output"
    );
}

#[test]
fn show_more_output_asks_for_the_rest_of_a_preview() {
    let mut item = bash(60);
    if let SessionItem::ToolCall { result, .. } = &mut item {
        *result = Some(r#"{"role":"toolResult","det"#.into());
    }
    let feed = feed_with(vec![said(
        "assistant",
        "2026-11-15T10:00:00Z",
        vec![
            item,
            SessionItem::Continuation {
                token: "t-rest".into(),
                bytes: 9000,
            },
        ],
    )]);
    let first = row(&feed, &ui(false, &[KEY]));
    let Some(Action::Expand { fetch, .. }) = first.more_output.map(|more| more.action) else {
        panic!("Show more output is offered");
    };
    assert_eq!(fetch.as_deref(), Some("t-rest"));
    assert!(first.more.size().is_some(), "the preview stays labelled");
}

#[test]
fn an_unknown_tool_shows_its_arguments_in_words() {
    let call = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "lookup_weather".into(),
        arguments: r#"{"city":"Oslo","days":3,"note":"first\nsecond"}"#.into(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some("cloudy".into()),
        result: None,
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![call])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(
        opened.body.first(),
        Some(&Section::Text {
            label: "input".into(),
            text: "days: 3\nnote:\nfirst\nsecond".into(),
        })
    );
    assert_eq!(labels(&opened.body), ["input", "output"]);
}

#[test]
fn an_acp_row_leaves_its_recorded_json_to_raw_details() {
    let call = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "acp_execute".into(),
        arguments: r#"{"kind":"execute","title":"ls"}"#.into(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some("a\nb".into()),
        result: Some(
            serde_json::json!({"details": {"kind": "execute", "input": {"command": "ls"},
                "output": {"exit": 0}}})
            .to_string(),
        ),
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![call])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(labels(&opened.body), ["output"]);
}

#[test]
fn a_diff_with_a_huge_hunk_header_is_bounded() {
    let header = format!("@@ -1,1 +1,1 @@ {}", "ä".repeat(PREVIEW_BYTES));
    let patch = format!("--- a/x\n+++ b/x\n{header}\n-a\n+b\n");
    let item = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "apply_patch".into(),
        arguments: String::new(),
        summary: "x".into(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: None,
        result: None,
        elapsed_ms: None,
        diff: Some(patch),
        content: None,
    };
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![item])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    let Some(Section::Diff { hunks, notes, .. }) = opened.body.first() else {
        panic!("the diff shows: {:?}", opened.body);
    };
    let drawn: usize = notes.iter().map(String::len).sum::<usize>()
        + hunks
            .iter()
            .map(|hunk| hunk.header.len() + hunk.lines.iter().map(|l| l.text.len()).sum::<usize>())
            .sum::<usize>();
    assert!(drawn <= PREVIEW_BYTES, "{drawn} bytes drawn");
    assert!(opened.more_output.is_some(), "the rest stays reachable");
}

#[test]
fn a_preview_still_loading_keeps_show_more_output() {
    let mut feed = bash_with("one line", Some("t-rest"));
    feed.items
        .insert("t-rest".into(), super::ItemFetch::Loading);
    let all = row(&feed, &ui(false, &[EXPAND_ALL]));
    assert!(all.more_output.is_some());
}

/// A settled Bash call whose output is `output`, its page holding only a preview when `token`.
fn bash_with(output: &str, token: Option<&str>) -> Feed {
    let mut items = vec![SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "bash".into(),
        arguments: r#"{"command":"cargo build"}"#.into(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some(output.into()),
        result: Some(
            serde_json::json!({"role": "toolResult", "details": {"exit_code": 0, "text": output}})
                .to_string(),
        ),
        elapsed_ms: None,
        diff: None,
        content: None,
    }];
    items.extend(token.map(|token| SessionItem::Continuation {
        token: token.into(),
        bytes: 9000,
    }));
    feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", items)])
}

#[test]
fn a_short_preview_under_expand_all_still_offers_the_rest() {
    let feed = bash_with("one line, the rest is on its way", Some("t-rest"));
    let all = row(&feed, &ui(false, &[EXPAND_ALL]));
    let more = all.more_output.expect("Show more output asks for the rest");
    assert_eq!(more.label, "Show more output · 8.8 KB in all");
    let Action::Expand { fetch, .. } = more.action else {
        panic!("Show more output toggles its own key");
    };
    assert_eq!(fetch.as_deref(), Some("t-rest"));
}

#[test]
fn one_long_line_is_bounded_too() {
    let long = "x".repeat(PREVIEW_BYTES * 3);
    let feed = bash_with(&long, None);
    let first = row(&feed, &ui(false, &[KEY]));
    assert_eq!(output(&first).len(), PREVIEW_BYTES);
    let more = first.more_output.expect("Show more output");
    assert_eq!(more.label, "Show more output · 16 KB more");
    let whole = row(&feed, &ui(false, &[KEY, &format!("{KEY}#more-output")]));
    assert_eq!(output(&whole).len(), long.len());
}

#[test]
fn output_that_only_starts_like_json_stays_beside_a_presenters_view() {
    let output_text = "[1/3] reading files\n## Findings\nnone";
    let call = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "explore".into(),
        arguments: r#"{"prompt":"Find the callers."}"#.into(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some(output_text.into()),
        result: Some(
            serde_json::json!({"details": {"text": "## Findings\nnone", "outcome": "completed"}})
                .to_string(),
        ),
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![call])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(labels(&opened.body), ["findings", "output"]);
    assert!(output(&opened).starts_with("[1/3]"));
}

#[test]
fn an_argument_neither_the_view_nor_the_summary_says_reads_as_input() {
    let mut item = bash(3);
    if let SessionItem::ToolCall { arguments, .. } = &mut item {
        *arguments = r#"{"command":"cargo build","timeout":30}"#.into();
    }
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![item])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(
        opened.body.first(),
        Some(&Section::Text {
            label: "input".into(),
            text: "timeout: 30".into(),
        })
    );
    assert_eq!(labels(&opened.body), ["input", "command", "output"]);
}

#[test]
fn a_helper_keeps_its_whole_prompt_beside_its_findings() {
    let prompt = "Find where tool rows are drawn.\nList every caller and the files they touch.";
    let call = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "explore".into(),
        arguments: serde_json::json!({ "prompt": prompt }).to_string(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some("## Findings\nscreens/agents/transcript/tool.rs".into()),
        result: Some(
            serde_json::json!({"details": {"text": "## Findings\nscreens/agents/transcript/tool.rs",
                "outcome": "completed"}})
            .to_string(),
        ),
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![call])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(
        opened.body.first(),
        Some(&Section::Text {
            label: "input".into(),
            text: format!("prompt:\n{prompt}"),
        })
    );
    assert!(labels(&opened.body).contains(&"findings"));
}

/// A settled call of `name` with `arguments`, its result's `details` and output `text`.
fn settled(
    name: &str,
    arguments: serde_json::Value,
    details: serde_json::Value,
    text: &str,
) -> Feed {
    let call = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: name.into(),
        arguments: arguments.to_string(),
        summary: String::new(),
        state: SessionToolState::Done,
        paired: true,
        call: None,
        output: Some(text.into()),
        result: Some(serde_json::json!({ "details": details }).to_string()),
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![call])])
}

fn input_of(tool: &Tool) -> Option<&str> {
    tool.body.iter().find_map(|section| match section {
        Section::Text { label, text } if label == "input" => Some(text.as_str()),
        _ => None,
    })
}

#[test]
fn a_multi_line_prompt_is_input_even_when_its_first_line_is_the_summary() {
    let feed = settled(
        "explore",
        serde_json::json!({ "prompt": "Repeat\nRepeat" }),
        serde_json::json!({ "text": "## Done", "outcome": "completed" }),
        "## Done",
    );
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(input_of(&opened), Some("prompt:\nRepeat\nRepeat"));
}

#[test]
fn written_content_and_structured_edits_are_not_repeated_as_input() {
    let write = settled(
        "write",
        serde_json::json!({ "path": "src/a.rs", "content": "fn a() {}\nfn b() {}\n" }),
        serde_json::Value::Null,
        "Wrote 2 lines",
    );
    assert_eq!(input_of(&row(&write, &ui(false, &[KEY]))), None);
    let edit = settled(
        "edit",
        serde_json::json!({ "path": "src/a.rs",
            "edits": [{ "oldText": "fn a() {}", "newText": "fn a() -> u8 { 1 }" }] }),
        serde_json::json!({ "diff": "-1 fn a() {}\n+1 fn a() -> u8 { 1 }\n 2 fn b() {}" }),
        "Edited",
    );
    let opened = row(&edit, &ui(false, &[KEY]));
    assert!(
        matches!(opened.body.first(), Some(Section::Diff { .. })),
        "{:?}",
        opened.body
    );
    assert_eq!(input_of(&opened), None);
}

#[test]
fn json_output_stays_unless_its_presenter_draws_it() {
    let expert = settled(
        "corral_expert",
        serde_json::json!({ "prompt": "How do gates run?" }),
        serde_json::json!({ "conversationId": "conv-1" }),
        r#"{"answer":"through scripts/gate.sh"}"#,
    );
    let opened = row(&expert, &ui(false, &[KEY]));
    assert!(
        output(&opened).contains("scripts/gate.sh"),
        "{:?}",
        opened.body
    );
    let lsp = settled(
        "lsp_diagnostics",
        serde_json::json!({ "path": "src/a.rs" }),
        serde_json::Value::Null,
        r#"{"diagnostics":[{"line":3,"column":1,"severity":"error","message":"boom"}],"total":1}"#,
    );
    let opened = row(&lsp, &ui(false, &[KEY]));
    assert_eq!(labels(&opened.body), ["diagnostics"]);
}

#[test]
fn diff_notes_count_toward_the_line_bound() {
    let mut body = vec![Section::Diff {
        label: "diff".into(),
        hunks: Vec::new(),
        notes: (0..60).map(|n| format!("note {n}")).collect(),
    }];
    let held = super::tool_open::clip(&mut body);
    let Section::Diff { notes, .. } = &body[0] else {
        unreachable!();
    };
    assert_eq!(notes.len(), PREVIEW_LINES);
    assert!(held.any());
}

#[test]
fn a_bash_timeout_stays_input_even_when_the_command_holds_its_digits() {
    let feed = settled(
        "bash",
        serde_json::json!({ "command": "sleep 300", "timeout": 30 }),
        serde_json::json!({ "exit_code": 0, "text": "" }),
        "",
    );
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(input_of(&opened), Some("timeout: 30"));
}

#[test]
fn a_failed_monitor_keeps_its_trigger_as_input() {
    let call = SessionItem::ToolCall {
        call_id: "c1".into(),
        name: "corral_job_monitor".into(),
        arguments: r#"{"job":"j1","on":"line","pattern":"ready"}"#.into(),
        summary: String::new(),
        state: SessionToolState::Failed,
        paired: true,
        call: None,
        output: Some("job not found".into()),
        result: None,
        elapsed_ms: None,
        diff: None,
        content: None,
    };
    let feed = feed_with(vec![said("assistant", "2026-11-15T10:00:00Z", vec![call])]);
    let opened = row(&feed, &ui(false, &[KEY]));
    assert_eq!(input_of(&opened), Some("on: line\npattern: ready"));
}
