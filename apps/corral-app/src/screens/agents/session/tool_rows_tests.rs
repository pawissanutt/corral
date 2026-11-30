//! A long tool-heavy chat on the session page and in Ask's compact form, drawn headless on the
//! sample's data with the chat's transcript replaced: what an opened Bash row shows, and how
//! long the first drawing and a first expansion take (`tool_rows_timing`, ignored; run with
//! `cargo test --release --lib tool_rows_timing -- --ignored --nocapture`).

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use corral_protocol::detail::{
    DetailBody, DetailRef, SessionItem, SessionMessage, SessionToolState,
};
use nsh_core::Size;
use nsh_core::platform::{Idiom, Os};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use super::*;
use crate::model::daemon::detail_key;
use crate::model::health::DataState;
use crate::model::{Form, Id};

/// The sample chat whose transcript the fixture replaces.
const CHAT: &str = "A-15";

/// How many Bash calls, and output lines each, the fixture draws; which surface.
#[derive(Clone, Copy)]
struct Shape {
    calls: usize,
    rows: usize,
    compact: bool,
}

static SHOWN: Mutex<Shape> = Mutex::new(Shape {
    calls: 20,
    rows: 60,
    compact: false,
});
static RUNNING: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> MutexGuard<'static, ()> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn shape() -> Shape {
    *SHOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn said(at: usize, items: Vec<SessionItem>) -> SessionMessage {
    SessionMessage {
        id: format!("{CHAT}/entry/t{at}"),
        author: "assistant".into(),
        at: Some(format!("2026-11-15T10:{:02}:{:02}Z", at / 60 % 60, at % 60)),
        items,
        model: None,
        stop_reason: None,
        usage: None,
        input: None,
        attachments: Vec::new(),
    }
}

/// `calls` settled Bash calls, each with `rows` output lines, its recorded call and result, and
/// a line of prose after it.
fn heavy(calls: usize, rows: usize) -> Vec<SessionMessage> {
    (0..calls)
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
            said(
                n,
                vec![
                    SessionItem::ToolCall {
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
                    },
                    SessionItem::Text {
                        text: format!("Step {n} built."),
                    },
                ],
            )
        })
        .collect()
}

#[component]
fn ToolHeavy() -> impl IntoElement {
    let shape = shape();
    let app = AppState::install(Form::Desktop);
    app.set_data(DataState::Fixture);
    app.session.update(|state| state.ask = Some(Id::from(CHAT)));
    // Pressed once the sample served the chat: the long transcript arrives as one update.
    let load = move || {
        let messages = heavy(shape.calls, shape.rows);
        app.feed.update(move |feed| {
            let target = DetailRef::Session { id: CHAT.into() };
            if let Some(cache) = feed.details.get_mut(&detail_key(&target))
                && let Some(DetailBody::Session(page)) = cache.merged.as_mut()
            {
                page.messages = messages;
                page.older = None;
                cache.transcript_seams = Default::default();
            }
        });
    };
    let surface = if shape.compact {
        // Ask's desktop drawer: the session's compact form.
        let id = Id::from(CHAT);
        compact(
            app,
            id.clone(),
            ask_view_in(app, id, Compact::Drawer),
            Compact::Drawer,
        )
    } else {
        page(app, Id::from(CHAT))
    };
    view()
        .w(px(1100.0))
        .h(px(800.0))
        .child(view().test_id("load").on_press(load).child(text("Load")))
        .child(view().flex_1().min_h(px(0.0)).child(surface))
}

/// The surface drawn on the sample, then the long chat loaded into it; how long that took to
/// draw through its last row.
fn start(shape: Shape) -> (Headless, Duration) {
    *SHOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = shape;
    let mut config = EngineConfig::new(Root::of::<ToolHeavy>());
    config.viewport = Size::new(px(1100.0), px(800.0));
    config.environment.os = Os::Linux;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("text:Copy reply", Duration::from_secs(60))
        .unwrap();
    let started = Instant::now();
    app.press("id:load").unwrap();
    let last = format!("text:Step {} built.", shape.calls - 1);
    app.wait_for_within(&last, Duration::from_secs(60)).unwrap();
    let drawn = started.elapsed();
    (app, drawn)
}

/// The tool row heads drawn now, in order.
fn heads(app: &Headless) -> Vec<String> {
    app.screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref())
        .filter(|id| id.starts_with("btn-expand-"))
        .map(str::to_owned)
        .collect()
}

fn surfaces() -> [(&'static str, bool); 2] {
    [("session page", false), ("compact Ask", true)]
}

/// On both surfaces a long tool-heavy chat draws, and opening its last Bash row shows the
/// command and the bounded output, with no raw record and no raw control by default.
#[test]
fn a_tool_heavy_chat_opens_its_rows_readably_on_the_page_and_in_ask() {
    let _turn = one_at_a_time();
    for (name, compact) in surfaces() {
        let (mut app, _) = start(Shape {
            calls: 20,
            rows: 60,
            compact,
        });
        let row = heads(&app)
            .pop()
            .unwrap_or_else(|| panic!("{name}: a tool row"));
        app.press(&format!("id:{row}")).unwrap();
        let texts = app.screen().texts().join("\n");
        for shown in ["command", "cargo build -p crate-19", "call 19 line 39:"] {
            assert!(texts.contains(shown), "{name}: {shown} is missing");
        }
        for hidden in ["call 19 line 40:", "recorded result", "Show raw details"] {
            assert!(!texts.contains(hidden), "{name}: {hidden} is shown");
        }
        assert!(
            texts.contains("Show more output"),
            "{name}: no Show more output"
        );
    }
}

/// The same 200-call chat, timed: drawing it once it arrives, and the first expansion of its last row.
#[test]
#[ignore = "timing; run explicitly"]
fn tool_rows_timing() {
    let _turn = one_at_a_time();
    for (name, compact) in surfaces() {
        let shape = Shape {
            calls: 200,
            rows: 200,
            compact,
        };
        let (mut app, drawn) = start(shape);
        let row = heads(&app).pop().expect("a tool row");
        let pressed = Instant::now();
        app.press(&format!("id:{row}")).unwrap();
        let opened = pressed.elapsed();
        let lines = app.screen().texts().len();
        println!(
            "tool_rows_timing {name}: long chat drawn {drawn:?}, first expansion {opened:?}, \
             {lines} texts drawn after"
        );
    }
}
