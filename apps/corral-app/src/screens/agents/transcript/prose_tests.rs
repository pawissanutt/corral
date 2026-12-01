use super::*;
use crate::model::hue::Hue;
use crate::model::session::Action;
use crate::model::session::transcript::{
    Fill, Message, MessageItem, MessageKind, More, Tool, ToolState,
};
use crate::model::text::span;
use crate::model::{Id, daemon::Feed, session::Ui};
use nsh_core::{
    Size,
    platform::{Idiom, Os},
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, LayoutNode};

const TABLE_START: &str = "## Comparison\n\n- Outer item\n  - Nested item\n\n> Quoted note\n\n\
    | What we'd lose by default | What that means in Corral |\n\
    | --- | --- |\n\
    | **Kind-specific checks** | Today, a state lens can check its states against a Rust enum when those facts are available. A generic graph only knows that its links point to valid nodes. |\n\
    | **Specialized notation and layout** | A graph can show ER cardinalities as labels, but it won't automatically give you crow's feet. |\n\
    | **Authoring defaults** | A dedicated state format tells an agent";
const TABLE_END: &str = " where to put a `guard`. [Reference](https://example.org/) |\n\n```rust\nfn example() {}\n```\n\n[Manual](https://example.org/manual)";

#[component]
fn ComparisonFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    crate::screens::markdown::provide_styles(app);
    let streaming = signal(true);
    let narrow = signal(false);
    let words = computed(move || {
        if streaming.get() {
            TABLE_START.to_owned()
        } else {
            [TABLE_START, TABLE_END].concat()
        }
    });
    let saved = Prose {
        markdown: [TABLE_START, TABLE_END].concat(),
        more: More::Whole,
        streaming: false,
    };
    view()
        .w(move || px(if narrow.get() { 300.0 } else { 700.0 }))
        .h(px(450.0))
        .child(
            view()
                .flex_row()
                .gap(px(12.0))
                .child(
                    view()
                        .test_id("finish")
                        .on_press(move || streaming.set(false))
                        .child(text("Finish")),
                )
                .child(
                    view()
                        .test_id("narrow")
                        .on_press(move || narrow.set(true))
                        .child(text("Narrow")),
                ),
        )
        .child(
            scroll()
                .flex_1()
                .test_id("comparison-scroll")
                .child(view().h(px(150.0)))
                .child(
                    view()
                        .test_id("reading-anchor")
                        .child(text("Earlier reply")),
                )
                .child(
                    view()
                        .test_id("saved-comparison")
                        .child(prose(app, &saved, "saved", None)),
                )
                .child(view().test_id("live-comparison").child(prose(
                    app,
                    &saved,
                    "live",
                    Some(Written {
                        words,
                        number: computed(|| 1),
                        streaming: computed(move || streaming.get()),
                    }),
                ))),
        )
}

#[test]
fn wide_chat_aligns_comparison_columns_and_finishes_streaming_in_place() {
    for os in [Os::Web, Os::Linux] {
        let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<ComparisonFixture>());
        config.viewport = Size::new(px(1100.0), px(700.0));
        config.environment.os = os;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:finish").unwrap();
        app.scroll("id:comparison-scroll", px(140.0)).unwrap();
        let before = app.screen().layout_nodes();
        comparison(&before, "saved-comparison", true);
        comparison(&before, "live-comparison", false);
        let anchor = region(&before, "reading-anchor");
        assert!(anchor.bounds.top() < px(70.0), "the reader scrolled");
        app.press("id:finish").unwrap();
        let after = app.screen().layout_nodes();
        comparison(&after, "live-comparison", true);
        assert_eq!(
            region(&after, "live-comparison").id,
            region(&before, "live-comparison").id
        );
        assert_eq!(
            region(&after, "reading-anchor").bounds,
            anchor.bounds,
            "finishing a reply must not move an earlier reader"
        );

        app.scroll("id:comparison-scroll", px(10_000.0)).unwrap();
        app.press("id:live-comparison >> text:Reference").unwrap();
        assert_eq!(app.screen().opened_urls(), ["https://example.org/"]);

        app.press("id:narrow").unwrap();
        let narrow = app.screen().layout_nodes();
        let scroll = region(&narrow, "comparison-scroll").bounds;
        let rows: Vec<_> = narrow
            .iter()
            .filter(|node| {
                node.text.as_ref().is_some_and(|t| {
                    t.text.text.contains("What that means in Corral")
                        && t.text.text.contains("a guard.")
                })
            })
            .collect();
        assert_eq!(
            rows.len(),
            2,
            "the same tables become labeled records when the pane narrows"
        );
        assert!(rows.iter().all(|r| r.bounds.right() <= scroll.right()));
    }
}

pub(super) fn region<'a>(nodes: &'a [LayoutNode], id: &str) -> &'a LayoutNode {
    nodes
        .iter()
        .find(|n| n.test_id.as_deref() == Some(id))
        .unwrap()
}

fn comparison(nodes: &[LayoutNode], id: &str, finished: bool) {
    let region = region(nodes, id);
    let find = |part: &str| {
        nodes
            .iter()
            .find(|n| {
                if !n
                    .text
                    .as_ref()
                    .is_some_and(|t| t.text.text.starts_with(part))
                {
                    return false;
                }
                let mut parent = n.parent;
                while let Some(ancestor) = nodes.iter().find(|n| n.id == parent) {
                    if ancestor.id == region.id {
                        return true;
                    }
                    parent = ancestor.parent;
                }
                false
            })
            .unwrap_or_else(|| panic!("{id}: missing {part:?}"))
    };
    let left = find("What we'd lose by default").bounds;
    let right = find("What that means in Corral").bounds;
    assert!(left.right() <= right.left());
    assert!(right.right() <= region.bounds.right());
    assert_eq!(left.top(), right.top());
    let mut previous = left.top();
    for (label, value) in [
        ("Kind-specific checks", "Today, a state lens"),
        ("Specialized notation and layout", "A graph can show"),
        ("Authoring defaults", "A dedicated state format"),
    ] {
        let label = find(label).bounds;
        let cell = find(value);
        let value = cell.bounds;
        assert_eq!(label.left(), left.left());
        assert_eq!(value.left(), right.left());
        assert_eq!(label.top(), value.top());
        assert!(value.right() <= region.bounds.right());
        assert!(label.top() > previous);
        previous = label.top();
    }
    let last = find("A dedicated state format").text.as_ref().unwrap();
    let tail = if finished {
        "a guard. Reference"
    } else {
        "an agent"
    };
    assert!(last.text.text.ends_with(tail));
    assert!(
        find("Today, a state lens").bounds.size.height > px(40.0),
        "long prose wraps inside the grid"
    );
    for part in ["Comparison", "Nested item", "Quoted note"] {
        find(part);
    }
    if finished {
        find("fn example() {}");
        find("Manual");
    }
}

const REASONING: &str = "First I read the brief.\nThen the failing test.\nThe gap comes from the \
    reasoning's height.\nIt must hug its lines.\nSo the next row follows.\nLast line of reasoning.";

/// A `task` or `bash` call, settled.
fn call(name: &str, summary: &str) -> MessageItem {
    MessageItem::Tool(Tool {
        state: ToolState::Ok,
        name: name.into(),
        summary: summary.into(),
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
        action: None,
        fold: Default::default(),
    })
}

fn thought(text: &str, open: bool, streaming: bool) -> MessageItem {
    MessageItem::Thinking(Thinking {
        text: text.into(),
        open,
        hidden: "hidden · 3 lines".into(),
        hidden_all: false,
        more: More::Whole,
        streaming,
        action: Action::Thinking(Id::from("fixture")),
    })
}

/// Two earlier, settled assistant entries: each is expanded thinking, a tool row and a reply.
const EARLIER: [(&str, &str, &str); 2] = [
    (
        "Earlier one opens here.\nEarlier one ends here.",
        "T-5 · earlier",
        "First reply.",
    ),
    (
        "Second earlier opens here.\nSecond earlier ends here.",
        "T-6 · earlier",
        "Second reply.",
    ),
];

pub(super) fn assistant(
    id: &str,
    items: Vec<MessageItem>,
    keys: Vec<String>,
    live: bool,
) -> Message {
    Message {
        id: id.into(),
        anchor: id.into(),
        kind: MessageKind::Agent,
        avatar: "A",
        hue: Hue::Held,
        head: vec![span("assistant")],
        author: "assistant".into(),
        detail: String::new(),
        tag: None,
        tag_facts: None,
        items,
        keys,
        footer: None,
        live,
    }
}

/// Three assistant entries at one transcript width, so two entry boundaries: two settled
/// ones (expanded thinking, a tool row, a reply), then one written live then finished:
/// expanded thinking, two tool rows, folded thinking, a tool row and the reply.
#[component]
fn ThinkingFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let live = signal(true);
    let shown = computed(move || {
        let live = live.get();
        let mut page = crate::model::session::transcript::transcript(
            &Id::from("fixture"),
            &Ui::default(),
            None,
            &Feed::default(),
        );
        page.fill = Fill::Ready;
        let items = vec![
            // As a host streams it: the break before a paragraph still to come at its end.
            thought(&format!("\n{REASONING}\n\n"), true, live),
            call("task", "T-7 · investigate"),
            call("bash", "cargo test"),
            thought("folded", false, false),
            call("bash", "git status"),
            MessageItem::Prose(Prose {
                markdown: "Done.".into(),
                more: More::Whole,
                streaming: live,
            }),
        ];
        let keys = [
            "e|thinking",
            "e|call:1",
            "e|call:2",
            "e|thinking:2",
            "e|call:3",
            "e|text",
        ];
        // Items are numbered across entries: 0-2 and 3-5 are the settled entries, 6-11 the live one.
        let mut messages: Vec<Message> = EARLIER
            .iter()
            .enumerate()
            .map(|(n, (reasoning, summary, reply))| {
                let id = format!("earlier{n}");
                assistant(
                    &id,
                    vec![
                        thought(&format!("\n{reasoning}\n\n"), true, false),
                        call("task", summary),
                        MessageItem::Prose(Prose {
                            markdown: (*reply).into(),
                            more: More::Whole,
                            streaming: false,
                        }),
                    ],
                    ["thinking", "call:1", "text"]
                        .map(|key| format!("{id}|{key}"))
                        .to_vec(),
                    false,
                )
            })
            .collect();
        messages.push(assistant(
            "entry",
            items,
            keys.map(str::to_owned).to_vec(),
            live,
        ));
        page.messages = messages;
        Some(crate::model::session::transcript::Shared::new(page))
    });
    view()
        .w(px(760.0))
        .child(
            view()
                .test_id("finish")
                .on_press(move || live.set(false))
                .child(text("Finish")),
        )
        .child(crate::screens::agents::transcript::transcript(
            app,
            &crate::screens::agents::transcript::Reader::new(app),
            shown,
        ))
}

/// T-2165: an expanded multi-line thinking block left a tall blank band before the tool rows
/// under it, live and once finished, where a folded one did not. Each row starts right under
/// the one before it, and the reasoning is no taller than its lines.
#[test]
fn expanded_thinking_hugs_its_lines_before_tool_rows() {
    let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<ThinkingFixture>());
    config.viewport = Size::new(px(1100.0), px(900.0));
    config.environment.os = Os::Web;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:/Last line of reasoning/").unwrap();
    let mut gaps = Vec::new();
    for phase in ["live", "finished"] {
        if phase == "finished" {
            app.press("id:finish").unwrap();
        }
        let nodes = app.screen().layout_nodes();
        let words = |part: &str| {
            nodes
                .iter()
                .find(|n| n.text.as_ref().is_some_and(|t| t.text.text.contains(part)))
                .unwrap_or_else(|| panic!("{phase}: missing {part:?}"))
                .bounds
        };
        let reasoning = words("First I read the brief.");
        let lines = REASONING.lines().count() as f32;
        if reasoning.size.height > px(lines * 18.0 + 1.0) {
            gaps.push(format!(
                "{phase}: {lines} lines of reasoning reserve {:?}",
                reasoning.size.height
            ));
        }
        // The space from the words above to the next call's verb, after expanded and after
        // folded thinking: the same, whatever the expanded block holds.
        let expanded = words("T-7 · investigate").top() - reasoning.bottom();
        let folded = words("git status").top() - words("hidden · 3 lines").bottom();
        if expanded > folded + px(2.0) {
            gaps.push(format!(
                "{phase}: {expanded:?} under expanded thinking, {folded:?} under folded"
            ));
        }
        // The earlier entries' expanded thinking hugs its lines before their tool rows too.
        for (reasoning, summary, _) in EARLIER {
            let first_line = reasoning.lines().next().unwrap();
            let earlier = words(summary).top() - words(first_line).bottom();
            let height = words(first_line).size.height;
            let lines = reasoning.lines().count() as f32;
            if height > px(lines * 18.0 + 1.0) || earlier > folded + px(2.0) {
                gaps.push(format!(
                    "{phase}: earlier {first_line:?} is {height:?} tall, {earlier:?} above its \
                     tool row, {folded:?} under folded"
                ));
            }
        }
        // The streaming indicator sits in the lead of the thinking item itself (not the entry's
        // header, nor another item), above the words: only the live entry's, only while live.
        let item_bounds = |n: usize| region(&nodes, &format!("item-{n}")).bounds;
        let carets = |n: usize, bottom| {
            let item = item_bounds(n);
            nodes
                .iter()
                .filter(|c| {
                    c.bounds.size == Size::new(px(7.0), px(14.0))
                        && c.bounds.top() >= item.top() - px(0.5)
                        && c.bounds.bottom() <= item.bottom() + px(0.5)
                        && c.bounds.bottom() <= bottom
                })
                .count()
        };
        assert_eq!(
            carets(
                6,
                if phase == "live" {
                    reasoning.top()
                } else {
                    item_bounds(6).bottom()
                }
            ),
            usize::from(phase == "live"),
            "{phase}: the live reasoning's caret, in its own item"
        );
        for n in 0..EARLIER.len() {
            assert_eq!(
                carets(n * 3, item_bounds(n * 3).bottom()),
                0,
                "{phase}: settled entry {n}'s reasoning has no caret"
            );
        }
        // Rows never overlap, and entries are separated by more than rows within one entry,
        // yet stay compact: the break between two entries holds the next one's header only.
        let mut previous = px(f32::MIN);
        let mut within = px(0.0);
        let mut between = Vec::new();
        for n in 0..12 {
            let item = item_bounds(n);
            assert!(
                item.top() >= previous - px(0.5),
                "{phase}: item-{n} overlaps the row before"
            );
            if n > 0 {
                let gap = item.top() - previous;
                if n == 3 || n == 6 {
                    between.push((n, gap));
                } else {
                    if gap > within {
                        within = gap;
                    }
                }
            }
            previous = item.bottom();
        }
        for (n, gap) in between {
            if gap <= within + px(1.0) || gap > px(72.0) {
                gaps.push(format!(
                    "{phase}: {gap:?} before item-{n}'s entry, {within:?} at most between rows \
                     of one entry (expected more, but under 72px)"
                ));
            }
        }
    }
    assert!(gaps.is_empty(), "{gaps:#?}");
}

#[component]
fn TableFixture() -> impl IntoElement {
    let app = AppState::install(match idiom() {
        Idiom::Terminal => Form::Terminal,
        Idiom::Desktop => Form::Desktop,
        _ => Form::Phone,
    });
    crate::screens::markdown::provide_styles(app);
    let value = "a".repeat(112);
    let words = Prose {
        markdown: format!(
            "| First | Second | Third | Fourth | Last |\n| --- | --- | --- | --- | --- |\n| a long first field | a long second field | `{value}` | *fourth value* | sentinel |"
        ),
        more: More::Whole,
        streaming: false,
    };
    view()
        .w(px(240.0))
        .test_id("conversation")
        .child(prose(app, &words, "fixture", None))
}

#[test]
fn chat_table_last_column_is_visible_in_a_narrow_conversation() {
    for (idiom, os, width) in [
        (Idiom::Terminal, Os::Linux, 640.0),
        (Idiom::Desktop, Os::Web, 1440.0), // a narrow dock in a wide window
        (Idiom::Phone, Os::Web, 320.0),
    ] {
        let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<TableFixture>());
        config.viewport = Size::new(px(width), px(600.0));
        config.environment.os = os;
        config.environment.idiom = idiom;
        if idiom == Idiom::Terminal {
            config.environment.cell = Some(Size::new(px(8.0), px(16.0)));
        }
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:conversation").unwrap();
        let nodes = app.screen().layout_nodes();
        let conversation = region(&nodes, "conversation").bounds;
        for content in [
            "a long first field",
            "fourth value",
            "sentinel",
            &"a".repeat(112),
        ] {
            let node = nodes
                .iter()
                .find(|n| {
                    n.text
                        .as_ref()
                        .is_some_and(|t| t.text.text.contains(content))
                })
                .unwrap_or_else(|| panic!("{idiom:?}: missing cell {content}"));
            assert!(
                !node.hidden
                    && node.bounds.left() >= conversation.left()
                    && node.bounds.right() <= conversation.right(),
                "{idiom:?}: cell {content} fits inside conversation: {:?}, conversation {:?}",
                node.bounds,
                conversation,
            );
            if content.starts_with("aaaa") {
                assert!(
                    node.bounds.size.height > px(40.0),
                    "long code value must wrap"
                );
            }
        }
    }
}
