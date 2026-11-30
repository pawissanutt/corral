use nsh_core::{
    Size,
    platform::{Idiom, Os},
};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// How many rows the fixture's list has built.
static BUILT: AtomicUsize = AtomicUsize::new(0);

fn section(key: &str, rows: &[&str]) -> Section {
    Section {
        key: key.to_owned(),
        label: key.to_owned(),
        look: None,
        count: rows.len(),
        note: None,
        fold: None,
        rows: rows.iter().map(|row| Id::from(*row)).collect(),
    }
}

/// Two sections, and a button that moves `b` from the first to the second, as a status change
/// moves a task.
#[component]
fn MoveFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let groups = signal(vec![
        section("ready", &["a", "b"]),
        section("blocked", &["c"]),
    ]);
    let moved = view()
        .test_id("move")
        .role(AccessibilityRole::Button)
        .on_press(move || {
            groups.set(vec![
                section("ready", &["a"]),
                section("blocked", &["b", "c"]),
            ])
        })
        .child(text("Move"));
    let page = list_page(
        app,
        ListPage {
            key: "fixture",
            head: moved.into_element(),
            columns: vec![Column::fixed("id", "Id", 120.0, 12.0)],
            chosen: None,
            sections: computed(move || groups.get()),
            selected: computed(|| None),
            row: Rc::new(move |id: &Id| {
                BUILT.fetch_add(1, Ordering::SeqCst);
                let words = id.to_string();
                Row {
                    test_id: format!("row-{id}"),
                    spoken: computed(move || words.clone()),
                    cells: vec![cell_mono(app, id.to_string(), false)],
                    menu: None,
                }
            }),
            inspector: None,
            on_key: Rc::new(|_| {}),
            on_fold: Rc::new(|_| {}),
            notice: computed(|| None),
        },
    );
    // The list scrolls inside the page, so the page needs a height of its own.
    view().w(px(900.0)).h(px(600.0)).flex_col().child(page)
}

fn node(headless: &Headless, id: &str) -> Option<String> {
    headless
        .screen()
        .layout_nodes()
        .iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .map(|node| format!("{:?}", node.id))
}

/// A row moving to another section built every row again, which on a board of 500 tasks took
/// about a second for one status change. Only the moved row is built now, afresh.
#[test]
fn a_row_moving_to_another_section_builds_only_that_row() {
    let mut config = EngineConfig::new(nsh_testing::root::windowed_root::<MoveFixture>());
    config.viewport = Size::new(px(900.0), px(600.0));
    config.environment.os = Os::Linux;
    config.environment.idiom = Idiom::Desktop;
    let mut headless = Headless::start(config).unwrap();
    headless.wait_for("id:row-c").unwrap();
    assert_eq!(BUILT.load(Ordering::SeqCst), 3);
    let before: Vec<_> = ["row-a", "row-c"]
        .iter()
        .map(|id| node(&headless, id))
        .collect();
    assert!(before.iter().all(Option::is_some));
    headless.press("id:move").unwrap();
    headless.settle();
    assert_eq!(
        BUILT.load(Ordering::SeqCst),
        4,
        "only the moved row is built"
    );
    let after: Vec<_> = ["row-a", "row-c"]
        .iter()
        .map(|id| node(&headless, id))
        .collect();
    assert_eq!(before, after);
    let order: Vec<_> = headless
        .screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.test_id.as_deref().map(str::to_owned))
        .filter(|id| id.starts_with("row-") || id.starts_with("section-"))
        .collect();
    assert_eq!(
        order,
        [
            "section-ready",
            "row-a",
            "section-blocked",
            "row-b",
            "row-c"
        ]
    );
}
