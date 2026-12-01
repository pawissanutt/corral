//! T-2224: rows far from the reader are retired to spacers. The keyboard still reaches every
//! control in order across them, and what the owner opened in an item comes back with that item
//! alone, whatever rows arrive above it.

use super::*;
use crate::model::session::Action;
use crate::model::session::transcript::{More, Picture, Prose, Tool, ToolState};
use crate::model::{Id, daemon::Feed, session::Ui};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

const SESSION: &str = "window-fixture";
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
const FENCE: &str = "```mermaid\nflowchart LR\n  Ask[Ask] --> Draw[Draw]\n```\n";

fn message(anchor: &str, kind: MessageKind, items: Vec<MessageItem>) -> Message {
    Message {
        id: anchor.into(),
        anchor: anchor.into(),
        kind,
        avatar: "A",
        hue: Hue::Held,
        head: vec![span(format!("head {anchor}"))],
        author: anchor.into(),
        detail: String::new(),
        tag: None,
        tag_facts: None,
        keys: (0..items.len()).map(|i| format!("{anchor}#{i}")).collect(),
        items,
        footer: None,
        live: false,
    }
}

/// A folded tool row named `name`, which opens `call:<name>`.
fn call(name: &str) -> MessageItem {
    MessageItem::Tool(Tool {
        state: ToolState::Ok,
        name: "bash".into(),
        summary: format!("{name}-call"),
        outcome: "exit 0".into(),
        outcome_hue: Hue::Neutral,
        detail: None,
        note: None,
        hidden: None,
        time: None,
        view: None,
        tail: Vec::new(),
        open: false,
        body: Vec::new(),
        more_output: None,
        raw: None,
        more: More::Whole,
        action: Some(Action::Expand {
            session: Id::from(SESSION),
            key: format!("call:{name}"),
            fetch: None,
        }),
        fold: Default::default(),
    })
}

fn prose(words: &str) -> MessageItem {
    MessageItem::Prose(Prose {
        markdown: words.into(),
        more: More::Whole,
        streaming: false,
    })
}

fn page(messages: Vec<Message>) -> Option<crate::model::session::transcript::Shared<Transcript>> {
    let mut page = crate::model::session::transcript::transcript(
        &Id::from(SESSION),
        &Ui::default(),
        None,
        &Feed::default(),
    );
    page.fill = Fill::Ready;
    page.messages = messages;
    Some(crate::model::session::transcript::Shared::new(page))
}

/// Tool rows `alpha`, `middle` and `zulu`, with quiet rows between them, many views tall and
/// holding no control, so `middle` is retired while the reader is at the end.
#[component]
fn KeyboardFixture() -> impl IntoElement {
    let app = AppState::install(Form::Terminal);
    let shown = computed(|| {
        let gap = |from: usize| {
            (from..from + 6).map(|i| {
                let words = "A quiet row with no control in it. ".repeat(120);
                message(&format!("q{i}"), MessageKind::Quiet, vec![prose(&words)])
            })
        };
        let tool = |name: &str| message(name, MessageKind::Agent, vec![call(name)]);
        page(
            std::iter::once(tool("alpha"))
                .chain(gap(0))
                .chain([tool("middle")])
                .chain(gap(6))
                .chain([tool("zulu")])
                .collect(),
        )
    });
    let opened = computed(move || {
        app.session.with(|state| {
            let mut keys: Vec<String> = state.ui(SESSION).expanded.iter().cloned().collect();
            keys.sort();
            keys.join(" ")
        })
    });
    let reader = Reader::new(app);
    let content = transcript(app, &reader, shown);
    let revealer = reader.clone();
    view()
        .w(px(400.0))
        .h(px(240.0))
        .child(dynamic(move || text(format!("opened: {}", opened.get()))))
        .child(jump::follow(
            app,
            reader,
            scroll().test_id("transcript").flex_1().min_h(px(0.0)),
            content,
            move || shown.with(|t| t.as_ref().map(|t| t.following())),
            || None,
            move |key| shown.with(|t| t.as_ref()?.rows_below(key)),
            || 0,
        ))
        // After the transcript, so Tab reaches the transcript first.
        .child(
            view()
                .test_id("reveal-middle")
                .on_press(move || {
                    revealer.reveal(SESSION, "middle", Some("middle#0"));
                })
                .child(text("Reveal")),
        )
}

/// The keyboard fixture at its end, the middle row retired.
fn start_keyboard() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<KeyboardFixture>());
    config.environment.idiom = nsh_core::platform::Idiom::Terminal;
    config.environment.cell = Some(nsh_core::Size::new(px(8.0), px(16.0)));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:/zulu-call/").unwrap();
    app.settle();
    assert_eq!(
        app.screen().count("text:/middle-call/").unwrap(),
        0,
        "the middle row is retired while the reader is at the end"
    );
    app
}

/// Tab, else Shift+Tab, then Return on the control it reached; what is open then.
fn press(app: &mut Headless, back: bool, now: &str) {
    app.press_key(if back { "shift+tab" } else { "tab" })
        .unwrap();
    app.press_key("return").unwrap();
    app.settle();
    let opened = format!("opened: {now}");
    assert!(
        app.screen().texts().contains(&opened.trim_end()),
        "expected `{opened}`, on screen: {:?}",
        app.screen()
            .texts()
            .iter()
            .filter(|t| t.starts_with("opened"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn tab_and_shift_tab_reach_a_control_in_a_retired_row() {
    let mut app = start_keyboard();
    // In from above, over the quiet rows to the middle row, then the last.
    press(&mut app, false, "call:alpha");
    press(&mut app, false, "call:alpha call:middle");
    press(&mut app, false, "call:alpha call:middle call:zulu");
    // And back, the middle row far above the reader again.
    press(&mut app, true, "call:alpha call:zulu");
    press(&mut app, true, "call:zulu");
}

/// Find reveals an item of a retired row: the row is drawn again and scrolled to.
#[test]
fn revealing_an_item_of_a_retired_row_mounts_and_shows_it() {
    let mut app = start_keyboard();
    app.press("id:reveal-middle").unwrap();
    app.wait_for("text:/middle-call/").unwrap();
    app.settle();
    let item = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("btn-expand-7"))
        .expect("the middle tool row is drawn")
        .bounds;
    let view = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("transcript"))
        .expect("the transcript")
        .bounds;
    assert!(
        item.origin.y >= view.origin.y && item.origin.y < view.bottom(),
        "the revealed item is in view"
    );
}

/// A recorded image in message `b`, and one in `a` before it once `older` is pressed; the
/// transcript drawn again in the same view on `remount`. Two replies with the same Mermaid
/// fence, `x` and `y`.
#[component]
fn KeptFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let older = signal(false);
    let mounted = signal(true);
    let shown = computed(move || {
        let picture = || {
            MessageItem::Picture(Picture {
                label: "image/png · 1 KB".into(),
                uri: Some(PNG.into()),
                note: None,
                more: More::Whole,
                action: None,
            })
        };
        let earlier = older
            .get()
            .then(|| message("a", MessageKind::Agent, vec![picture()]));
        page(
            earlier
                .into_iter()
                .chain([
                    message("b", MessageKind::Agent, vec![picture()]),
                    message("x", MessageKind::Agent, vec![prose(FENCE)]),
                    message("y", MessageKind::Agent, vec![prose(FENCE)]),
                    // An owner's bubble has no recorded item keys; an older page adds an
                    // identical image to the front of its record.
                    Message {
                        keys: Vec::new(),
                        ..message(
                            "o",
                            MessageKind::Bubble,
                            if older.get() {
                                vec![picture(), picture()]
                            } else {
                                vec![picture()]
                            },
                        )
                    },
                    // Two legacy messages with the same anchor and the same fence.
                    message("dup", MessageKind::Agent, vec![prose(FENCE)]),
                    message("dup", MessageKind::Agent, vec![prose(FENCE)]),
                ])
                .collect(),
        )
    });
    let reader = Reader::new(app);
    view()
        .w(px(1100.0))
        .child(
            view()
                .test_id("older")
                .on_press(move || older.set(true))
                .child(text("Older")),
        )
        .child(
            view()
                .test_id("remount")
                .on_press(move || mounted.update(|on| *on = !*on))
                .child(text("Remount")),
        )
        .child(dynamic(move || {
            let reader = reader.clone();
            mounted
                .get()
                .then(|| untracked(|| transcript(app, &reader, shown)))
        }))
}

fn start_kept() -> Headless {
    let mut config = EngineConfig::new(Root::of::<KeptFixture>());
    config.environment.os = nsh_core::platform::Os::Web;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    config.viewport = nsh_core::Size::new(px(1100.0), px(6000.0));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:mermaid-diagram >> nth=1").unwrap();
    app
}

fn width(app: &mut Headless, id: &str) -> f32 {
    app.screen()
        .layout_nodes()
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("{id} is drawn"))
        .bounds
        .size
        .width
        .0
}

#[test]
fn a_full_size_image_stays_with_its_item_when_older_rows_arrive() {
    let mut app = start_kept();
    app.press("id:btn-image-0").unwrap();
    app.settle();
    let full = width(&mut app, "btn-image-0");
    assert!(
        full > 481.0,
        "pressed, the image shows full size ({full} pt)"
    );
    // An older message with its own image arrives above: `b`'s image is renumbered and drawn
    // again, still full size; the new one is in its place.
    app.press("id:older").unwrap();
    app.wait_for("id:btn-image-1").unwrap();
    app.settle();
    assert!((width(&mut app, "btn-image-1") - full).abs() < 0.5);
    assert!(width(&mut app, "btn-image-0") <= 480.5);
}

/// An unkeyed item is known by what it shows and its place among its message's items counted
/// from the end: an identical image added before it in the same record does not take its state.
#[test]
fn an_unkeyed_full_size_image_keeps_its_state_when_an_identical_one_arrives_before_it() {
    let mut app = start_kept();
    let small = width(&mut app, "btn-image-3");
    app.press("id:btn-image-3").unwrap();
    app.settle();
    let full = width(&mut app, "btn-image-3");
    assert!(
        full > small + 1.0,
        "pressed, the bubble's image grows ({small} → {full} pt)"
    );
    app.press("id:older").unwrap();
    app.wait_for("id:btn-image-5").unwrap();
    app.settle();
    assert!(
        (width(&mut app, "btn-image-5") - full).abs() < 0.5,
        "the pressed image stays full size"
    );
    assert!(
        (width(&mut app, "btn-image-4") - small).abs() < 0.5,
        "the new one is small"
    );
}

/// Messages sharing a legacy anchor are told apart by their occurrence among the rows.
#[test]
fn a_mermaid_source_opened_in_one_of_two_same_anchor_messages_stays_there_alone() {
    let mut app = start_kept();
    app.press("id:btn-mermaid-source >> nth=3").unwrap();
    app.wait_for("id:mermaid-code").unwrap();
    for _ in 0..2 {
        app.press("id:remount").unwrap();
        app.settle();
    }
    app.wait_for("id:mermaid-diagram >> nth=3").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:mermaid-code").unwrap(), 1);
    assert_eq!(
        app.screen().count("id:item-5 >> id:mermaid-code").unwrap(),
        1
    );
}

#[test]
fn a_mermaid_source_opened_in_one_reply_stays_there_alone_across_a_remount() {
    let mut app = start_kept();
    app.press("id:btn-mermaid-source >> nth=1").unwrap();
    app.wait_for("id:mermaid-code").unwrap();
    for _ in 0..2 {
        app.press("id:remount").unwrap();
        app.settle();
    }
    app.wait_for("id:mermaid-diagram >> nth=1").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:mermaid-code").unwrap(), 1);
    assert_eq!(
        app.screen().count("id:item-2 >> id:mermaid-code").unwrap(),
        1,
        "the second reply shows its source again"
    );
}
