//! T-2190: an assistant reply's Mermaid fence is drawn in the message itself, as soon as its
//! closing fence arrives and while later words still stream, and the same words read back once
//! the reply is recorded draw the same diagrams, each once.

use super::retained_tests::message_at;
use super::*;
use crate::model::artifacts::mermaid::fixture_tests as fixture;
use crate::model::{Id, daemon::Feed, session::Ui};
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

const SMALL: &str = "```mermaid\nflowchart LR\n  Ask[Ask] --> Draw[Draw]\n```\n";
/// The beat after which the reply is recorded.
const RECORDED: usize = 5;

/// The reply as it stands after `step` beats: words and a flowchart still open; its closing
/// fence alone; the next words; a Rust fence, a citation and the saved artifact's processes
/// fence (its groups, two-way and dashed links) still open; then closed, with a pie chart the
/// app does not draw. From [`RECORDED`] on it is the recorded reply, no longer streaming.
fn reply(step: usize) -> (String, bool) {
    let processes = &fixture::fences(fixture::VIRSIST)[0];
    let words = match step {
        0 => "Here is the flow:\n\n```mermaid\nflowchart LR\n  Ask[Ask] --> Draw".to_owned(),
        1 => format!("Here is the flow:\n\n{SMALL}"),
        2 => format!("Here is the flow:\n\n{SMALL}\nAnd th"),
        3 => format!(
            "Here is the flow:\n\n{SMALL}\nAnd then the code, per T-12:\n\n```rust\nfn main() {{}}\n```\n\n```mermaid\n{processes}"
        ),
        _ => format!(
            "Here is the flow:\n\n{SMALL}\nAnd then the code, per T-12:\n\n```rust\nfn main() {{}}\n```\n\n```mermaid\n{processes}```\n\n```mermaid\npie title Share\n  \"a\" : 1\n```\n\nDone."
        ),
    };
    (words, step < RECORDED)
}

/// The reply from beat `first`, a press on `advance` bringing the next.
fn fixture_from(first: usize) -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let step = signal(first);
    let shown = computed(move || {
        let mut page = crate::model::session::transcript::transcript(
            &Id::from("fixture"),
            &Ui::default(),
            None,
            &Feed::default(),
        );
        page.fill = Fill::Ready;
        let (words, live) = reply(step.get());
        page.messages = vec![message_at("reply", live, &words)];
        Some(crate::model::session::transcript::Shared::new(page))
    });
    view()
        .child(button_with(
            app,
            "Advance",
            ButtonKind::Quiet,
            ButtonOptions::default(),
            "advance",
            move || step.update(|n| *n += 1),
        ))
        .child(transcript(app, &Reader::new(app), shown))
}

#[component]
fn MermaidFixture() -> impl IntoElement {
    fixture_from(0)
}

/// The conversation opened again later: the recorded reply, mounted afresh.
#[component]
fn ReplayFixture() -> impl IntoElement {
    fixture_from(RECORDED)
}

fn start(config: EngineConfig) -> Headless {
    let mut config = config;
    config.environment.os = nsh_core::platform::Os::Web;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    // Tall enough that the whole reply shows: both diagrams and the words after them.
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1200.0),
        nsh_core::Points(6000.0),
    ))
    .unwrap();
    app
}

fn diagrams(app: &mut Headless) -> Vec<nsh_core::NodeId> {
    app.screen()
        .layout_nodes()
        .iter()
        .filter(|node| node.test_id.as_deref() == Some("mermaid-diagram"))
        .map(|node| node.id)
        .collect()
}

#[test]
fn a_streamed_mermaid_fence_draws_in_the_reply_on_closing_and_again_on_replay() {
    let mut app = start(EngineConfig::new(Root::of::<MermaidFixture>()));
    // Open: the source reads as code, nothing is drawn or refused.
    app.wait_for("text:/Ask\\[Ask\\] --> Draw/").unwrap();
    assert!(diagrams(&mut app).is_empty());
    assert_eq!(app.screen().count("id:mermaid-source").unwrap(), 0);
    // Its closing fence alone: drawn in place; the owner opens its source.
    app.press("id:advance").unwrap();
    app.wait_for("id:mermaid-diagram >> id:lens-node-1")
        .unwrap();
    app.press("id:btn-mermaid-source").unwrap();
    app.wait_for("id:mermaid-code").unwrap();
    // The next words: the diagram and its open source stay.
    app.press("id:advance").unwrap();
    app.wait_for("text:/And th/").unwrap();
    assert_eq!(app.screen().count("id:mermaid-code").unwrap(), 1);
    let first = diagrams(&mut app);
    assert_eq!(first.len(), 1);
    // The next open fence streams as source; the drawn one stays the same view.
    app.press("id:advance").unwrap();
    app.wait_for("text:/fn main/").unwrap();
    assert_eq!(
        diagrams(&mut app),
        first,
        "a later beat rebuilt the diagram"
    );
    app.press("id:advance").unwrap();
    app.wait_for("text:Done.").unwrap();
    let both = diagrams(&mut app);
    assert_eq!(both.len(), 2);
    assert_eq!(
        both[0], first[0],
        "closing another fence rebuilt the first diagram"
    );
    assert_eq!(
        app.screen().count("id:lens-node-12").unwrap(),
        1,
        "the processes fence draws its 13 boxes"
    );
    // The pie chart reads as its source with why, never as a blank card.
    app.wait_for("id:mermaid-source >> text:/pie title Share/")
        .unwrap();

    // Opened again later: the same words draw the same diagrams once each, beside the Rust code.
    let mut again = start(EngineConfig::new(Root::of::<ReplayFixture>()));
    again.wait_for("text:Done.").unwrap();
    assert_eq!(diagrams(&mut again).len(), 2);
    assert_eq!(again.screen().count("id:lens-node-12").unwrap(), 1);
    assert_eq!(again.screen().count("id:mermaid-source").unwrap(), 1);
    assert!(again.screen().count("text:/fn main/").unwrap() > 0);
    // Copy puts the fence as written on the clipboard.
    again.press("id:btn-mermaid-copy >> nth=0").unwrap();
    assert_eq!(
        again.screen().clipboard(),
        Some("flowchart LR\n  Ask[Ask] --> Draw[Draw]")
    );
}
