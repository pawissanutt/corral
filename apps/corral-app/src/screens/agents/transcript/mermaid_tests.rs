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

/// The reply as it stands after `step` beats: words, a flowchart still open, then closed, then
/// a Rust fence, a citation and the saved artifact's processes fence (its groups, two-way and
/// dashed links), then a pie chart the app does not draw. The last step is the recorded reply,
/// no longer streaming.
fn reply(step: usize) -> (String, bool) {
    let processes = &fixture::fences(fixture::VIRSIST)[0];
    let open = "Here is the flow:\n\n```mermaid\nflowchart LR\n  Ask[Ask] --> Draw";
    let words = match step {
        0 => open.to_owned(),
        1 => format!("Here is the flow:\n\n{SMALL}\nAnd th"),
        2 => format!(
            "Here is the flow:\n\n{SMALL}\nAnd then the code, per T-12:\n\n```rust\nfn main() {{}}\n```\n\n```mermaid\n{processes}"
        ),
        _ => format!(
            "Here is the flow:\n\n{SMALL}\nAnd then the code, per T-12:\n\n```rust\nfn main() {{}}\n```\n\n```mermaid\n{processes}```\n\n```mermaid\npie title Share\n  \"a\" : 1\n```\n\nDone."
        ),
    };
    (words, step < 4)
}

#[component]
fn MermaidFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let step = signal(0_usize);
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
        Some(page)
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
    let mut config = EngineConfig::new(Root::of::<MermaidFixture>());
    config.environment.os = nsh_core::platform::Os::Web;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    // Tall enough that the whole reply shows: both diagrams and the words after them.
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1200.0),
        nsh_core::Points(6000.0),
    ))
    .unwrap();
    // Open: the source reads as code, nothing is drawn or refused.
    app.wait_for("text:/Ask\\[Ask\\] --> Draw/").unwrap();
    assert!(diagrams(&mut app).is_empty());
    assert_eq!(app.screen().count("id:mermaid-source").unwrap(), 0);
    // Closed while words still arrive: drawn in place.
    app.press("id:advance").unwrap();
    app.wait_for("id:mermaid-diagram >> id:lens-node-1")
        .unwrap();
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
    let streamed = app.screen().count("id:lens-node-12").unwrap();
    assert_eq!(streamed, 1, "the processes fence draws its 13 boxes");
    // Recorded: the same words draw the same diagrams once each, beside the Rust code.
    app.press("id:advance").unwrap();
    app.wait_for("id:mermaid-diagram").unwrap();
    assert_eq!(diagrams(&mut app).len(), 2);
    assert_eq!(app.screen().count("id:lens-node-12").unwrap(), streamed);
    // The pie chart reads as its source with why, never as a blank card.
    app.wait_for("id:mermaid-source >> text:/pie title Share/")
        .unwrap();
    assert_eq!(app.screen().count("id:mermaid-source").unwrap(), 1);
    assert!(app.screen().count("text:/fn main/").unwrap() > 0);
    // View source shows the fence as written; Copy copies it.
    app.press("id:btn-mermaid-copy >> nth=0").unwrap();
    assert_eq!(
        app.screen().clipboard(),
        Some("flowchart LR\n  Ask[Ask] --> Draw[Draw]")
    );
    app.press("id:btn-mermaid-source >> nth=0").unwrap();
    app.wait_for("id:mermaid-code").unwrap();
}
