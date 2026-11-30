use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::session::Transcript;
use crate::model::session::handoff::{Handoff, Origin, handoff};
use crate::model::session::transcript::{Message, MessageItem, MessageKind, More, Prose};
use crate::state::AppState;

use super::sheet;

fn said(words: &str) -> Message {
    Message {
        id: "m".into(),
        anchor: "m".into(),
        kind: MessageKind::Bubble,
        avatar: "Y",
        hue: Hue::You,
        head: Vec::new(),
        author: "you".into(),
        detail: String::new(),
        tag: None,
        tag_facts: None,
        items: vec![MessageItem::Prose(Prose {
            markdown: words.into(),
            more: More::Whole,
            streaming: false,
        })],
        keys: Vec::new(),
        footer: None,
        live: false,
    }
}

fn shown_handoff() -> Handoff {
    handoff(
        &Transcript::of_messages(vec![said("Carry on with the parser fix.")]),
        &Origin {
            session: "B-4".into(),
            branch: Some("build/parser".into()),
            base: Some("main".into()),
        },
    )
}

#[component]
fn PreviewFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let shown = signal(Some(shown_handoff()));
    view().child(sheet(app, shown))
}

#[component]
fn EmptyFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let shown = signal(Some(Handoff::nothing(false)));
    view().child(sheet(app, shown))
}

fn start(root: Root) -> Headless {
    let mut config = EngineConfig::new(root);
    config.environment.os = nsh_core::platform::Os::Web;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    Headless::start(config).unwrap()
}

/// The preview shows the handoff and Copy puts exactly that text on the clipboard; with no
/// conversation text Copy copies nothing.
#[test]
fn handoff_preview_copies_exactly_what_it_shows_and_nothing_when_empty() {
    let mut app = start(Root::of::<PreviewFixture>());
    app.wait_for("id:handoff-text").unwrap();
    app.wait_for("text:/Carry on with the parser fix/").unwrap();
    app.press("id:btn-handoff-copy").unwrap();
    assert_eq!(
        app.screen().clipboard(),
        Some(shown_handoff().text.as_str())
    );

    let mut empty = start(Root::of::<EmptyFixture>());
    empty.wait_for("id:btn-handoff-copy").unwrap();
    let _ = empty.press("id:btn-handoff-copy");
    assert_eq!(empty.screen().clipboard(), None);
}
