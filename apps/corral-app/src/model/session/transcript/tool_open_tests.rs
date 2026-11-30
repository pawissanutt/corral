use corral_protocol::detail::{DetailRef, SessionItem, SessionToolState};

use super::super::Ui;
use super::group_tests::{ID, feed_with, said};
use super::tool_open::PREVIEW_LINES;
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
            text: "city: Oslo\ndays: 3\nnote:\nfirst\nsecond".into(),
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
