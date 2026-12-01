//! T-2256: a reply's tables in a roomy conversation and a narrow one.

use super::tests::{assistant, region};
use super::*;
use crate::model::session::transcript::{Fill, MessageItem, More};
use crate::model::{Id, daemon::Feed, session::Ui};
use nsh_core::{
    Size,
    platform::{Idiom, Os},
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, LayoutNode};

/// T-2256's reply: a three-column comparison of prose, which NSH's column floors (over 1000
/// points) never fitted a 700-point reply.
const THREE_COLUMNS: &str = "Before the table.\n\n\
    | Technique | Best for | Main tradeoff |\n|---|---|---|\n\
    | **Skill / runbook** | Teaching a workflow: “inspect, propose, report the receipt; don’t edit protected config.” | Cheap and works with the existing shell. But skills drift, consume context, and can describe the wrong installed version. Keep them short and procedural. |\n\
    | **Versioned guides + local search** | “What is a Placement?” “Where do I change theme?” | The quickest win. Ship the guides with the release and make them searchable from app and CLI. Start with full-text search and aliases; semantic search can help later. Neither can answer what happened in this session. |\n\
    | **Schema and command introspection** | “What triggers does this daemon accept?” “Which fields can I propose?” | Accurate and machine-readable when generated from the actual command parser or config schema. But a schema can say `cron: string` without explaining why odd calendar dates aren’t every 48 hours. It needs examples and semantic validation. |\n\n\
    After the table, an ordinary paragraph long enough to wrap at the reply's reading measure rather than run the whole width of a wide conversation pane on and on.";

#[component]
fn ThreeColumnFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    crate::screens::markdown::provide_styles(app);
    let width = signal(1000.0f32);
    let words = Prose {
        markdown: THREE_COLUMNS.into(),
        more: More::Whole,
        streaming: false,
    };
    view()
        .w(move || px(width.get()))
        .child(
            view()
                .flex_row()
                .gap(px(12.0))
                .child(
                    view()
                        .test_id("dock")
                        .on_press(move || width.set(420.0))
                        .child(text("Dock")),
                )
                .child(
                    view()
                        .test_id("wide")
                        .on_press(move || width.set(1000.0))
                        .child(text("Wide")),
                ),
        )
        .child(
            view()
                .test_id("pane")
                .child(prose(app, &words, "three", None)),
        )
}

/// T-2256: the reply's table read as bullets at every width. A roomy reply aligns its three
/// prose columns under one header row; narrowed to a dock it is records, all inside the pane;
/// widened again it is the grid once more.
#[test]
fn a_roomy_reply_aligns_three_prose_columns_and_a_narrow_one_keeps_records() {
    let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<ThreeColumnFixture>());
    config.viewport = Size::new(px(1400.0), px(1400.0));
    config.environment.os = Os::Web;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:pane").unwrap();
    let text_of = |nodes: &[LayoutNode], part: &str| {
        nodes
            .iter()
            .find(|n| {
                n.text
                    .as_ref()
                    .is_some_and(|t| t.text.text.starts_with(part))
            })
            .unwrap_or_else(|| panic!("missing {part:?}"))
            .bounds
    };
    let grid = |nodes: &[LayoutNode]| {
        let pane = region(nodes, "pane").bounds;
        let head = ["Technique", "Best for", "Main tradeoff"].map(|h| text_of(nodes, h));
        assert!(
            head.iter().all(|h| h.top() == head[0].top()),
            "one header row"
        );
        assert!(head[0].right() <= head[1].left() && head[1].right() <= head[2].left());
        let mut previous = head[0].top();
        for (label, fit, tradeoff) in [
            ("Skill / runbook", "Teaching a workflow", "Cheap and works"),
            (
                "Versioned guides",
                "“What is a Placement",
                "The quickest win",
            ),
            (
                "Schema and command",
                "“What triggers",
                "Accurate and machine",
            ),
        ] {
            let row = [label, fit, tradeoff].map(|c| text_of(nodes, c));
            for (cell, column) in row.iter().zip(&head) {
                assert_eq!(cell.left(), column.left(), "{label}: aligned column");
                assert_eq!(cell.top(), row[0].top(), "{label}: one row");
                assert!(cell.right() <= pane.right(), "{label}: inside the pane");
            }
            assert!(row[0].top() > previous);
            previous = row[0].top();
        }
        let tradeoff = text_of(nodes, "Cheap and works");
        assert!(tradeoff.size.height > px(40.0), "prose wraps in its column");
        // Every column is long prose: each keeps the 11 em (176 pt) comfortable measure
        // that chose the grid, plus its 24 pt padding, rather than an artifact's 4-10 em floor.
        let columns = [
            head[1].left() - head[0].left(),
            head[2].left() - head[1].left(),
        ];
        assert!(
            columns.iter().all(|c| *c >= px(199.0)),
            "each column holds its comfortable measure: {columns:?}"
        );
        // The last column's words fill its track less its padding.
        assert!(
            tradeoff.size.width >= px(170.0),
            "the last column holds its comfortable measure: {:?}",
            tradeoff.size.width
        );
        let paragraph = text_of(nodes, "After the table");
        eprintln!(
            "pane {:?} wide; table {:?}..{:?}; paragraph {:?} wide; renderer: grid",
            pane.size.width,
            head[0].left(),
            head[2].right(),
            paragraph.size.width,
        );
        assert!(
            paragraph.size.width <= px(PROSE_MEASURE),
            "paragraphs keep their measure"
        );
    };
    grid(&app.screen().layout_nodes());

    app.press("id:dock").unwrap();
    let narrow = app.screen().layout_nodes();
    let pane = region(&narrow, "pane").bounds;
    let records: Vec<_> = narrow
        .iter()
        .filter(|n| {
            n.text.as_ref().is_some_and(|t| {
                t.text.text.contains("Technique") && t.text.text.contains("Main tradeoff")
            })
        })
        .collect();
    assert_eq!(records.len(), 3, "a record per row in a narrow dock");
    assert!(
        records
            .iter()
            .all(|r| !r.hidden && r.bounds.right() <= pane.right())
    );
    eprintln!("pane {:?} wide; renderer: records", pane.size.width);

    app.press("id:wide").unwrap();
    grid(&app.screen().layout_nodes());
}

/// Four prose columns: their comfortable minimum, 4 × (11 + 1.5) em plus rules = 802 pt, is
/// more than the paragraphs' 700 pt and the reply's own 738 pt in a transcript's column.
const FOUR_COLUMNS: &str = "Before the wide table.\n\n\
    | Approach | Strength | Weakness | Verdict |\n|---|---|---|---|\n\
    | Ship the guides with every release of the app | They answer what a thing is and where it lives | They drift from the installed version over time | Start here with full-text search and aliases |\n\
    | Generate a schema from the command parser | It is accurate and machine-readable by construction | It cannot explain why a value behaves as it does | Pair it with examples and semantic validation |\n\n\
    After the wide table, an ordinary paragraph long enough to wrap at the reply's reading measure rather than run across the whole pane.";

#[component]
fn WideTranscriptFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let width = signal(1200.0f32);
    let shown = computed(move || {
        let mut page = crate::model::session::transcript::transcript(
            &Id::from("fixture"),
            &Ui::default(),
            None,
            &Feed::default(),
        );
        page.fill = Fill::Ready;
        page.messages = vec![assistant(
            "wide",
            vec![MessageItem::Prose(Prose {
                markdown: FOUR_COLUMNS.into(),
                more: More::Whole,
                streaming: false,
            })],
            vec!["wide|text".into()],
            false,
        )];
        Some(crate::model::session::transcript::Shared::new(page))
    });
    view()
        .w(move || px(width.get()))
        .child(
            view()
                .flex_row()
                .gap(px(12.0))
                .child(
                    view()
                        .test_id("dock")
                        .on_press(move || width.set(480.0))
                        .child(text("Dock")),
                )
                .child(
                    view()
                        .test_id("wide")
                        .on_press(move || width.set(1200.0))
                        .child(text("Wide")),
                ),
        )
        .child(
            view()
                .test_id("pane")
                .child(crate::screens::agents::transcript::transcript(
                    app,
                    &crate::screens::agents::transcript::Reader::new(app),
                    shown,
                )),
        )
}

/// T-2256: a table whose grid needs more than the paragraphs' measure (and more than the
/// conversation's centred column leaves the reply) uses the pane beside the column, while
/// paragraphs keep their measure; a narrow pane keeps records, and widening restores the grid.
#[test]
fn a_table_wider_than_the_prose_measure_uses_the_room_beside_the_conversation() {
    let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<WideTranscriptFixture>());
    config.viewport = Size::new(px(1300.0), px(1200.0));
    config.environment.os = Os::Web;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:/After the wide table/").unwrap();
    let text_of = |nodes: &[LayoutNode], part: &str| {
        nodes
            .iter()
            .find(|n| {
                n.text
                    .as_ref()
                    .is_some_and(|t| t.text.text.starts_with(part))
            })
            .unwrap_or_else(|| panic!("missing {part:?}"))
            .bounds
    };
    let grid = |nodes: &[LayoutNode]| {
        let pane = region(nodes, "pane").bounds;
        let column = region(nodes, "session-transcript-items").bounds;
        let head = ["Approach", "Strength", "Weakness", "Verdict"].map(|h| text_of(nodes, h));
        assert!(
            head.iter().all(|h| h.top() == head[0].top()),
            "one header row"
        );
        for row in [
            ["Ship the guides", "They answer", "They drift", "Start here"],
            [
                "Generate a schema",
                "It is accurate",
                "It cannot explain",
                "Pair it with",
            ],
        ] {
            let cells = row.map(|c| text_of(nodes, c));
            for (cell, column) in cells.iter().zip(&head) {
                assert_eq!(cell.left(), column.left(), "{}: aligned column", row[0]);
                assert_eq!(cell.top(), cells[0].top(), "{}: one row", row[0]);
                assert!(
                    cell.right() <= pane.right() - px(23.0),
                    "{}: inside the pane",
                    row[0]
                );
            }
        }
        let paragraph = text_of(nodes, "After the wide table");
        let table_right = text_of(nodes, "Start here").right();
        eprintln!(
            "pane {:?}, column {:?}..{:?}; table {:?}..{:?} (header text); paragraph {:?} wide; \
             renderer: grid",
            pane.size.width,
            column.left(),
            column.right(),
            head[0].left(),
            table_right,
            paragraph.size.width,
        );
        assert!(
            paragraph.size.width <= px(PROSE_MEASURE),
            "paragraphs keep their measure"
        );
        assert!(
            table_right > column.right(),
            "the table uses the room beside the column"
        );
    };
    grid(&app.screen().layout_nodes());

    app.press("id:dock").unwrap();
    let narrow = app.screen().layout_nodes();
    let pane = region(&narrow, "pane").bounds;
    let records: Vec<_> = narrow
        .iter()
        .filter(|n| {
            n.text.as_ref().is_some_and(|t| {
                t.text.text.contains("Approach") && t.text.text.contains("Verdict")
            })
        })
        .collect();
    assert_eq!(records.len(), 2, "a record per row in a narrow pane");
    assert!(
        records
            .iter()
            .all(|r| !r.hidden && r.bounds.right() <= pane.right())
    );
    eprintln!("pane {:?}; renderer: records", pane.size.width);

    app.press("id:wide").unwrap();
    grid(&app.screen().layout_nodes());
}
