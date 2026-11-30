use nsh_core::{
    Size,
    platform::{Idiom, Os},
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use super::*;
use crate::model::Id;
use crate::model::session::Action;
use crate::model::session::transcript::{Disclosure, More, RAW_DETAILS, Section, Tool, ToolState};

const SESSION: &str = "B-raw";
const KEY: &str = "call:x";

fn expand(key: String) -> Action {
    Action::Expand {
        session: Id::from(SESSION),
        key,
        fetch: None,
    }
}

/// An opened Bash row with bounded output and a closed Show raw details.
fn opened() -> Tool {
    let disclosure = |label: &str, suffix: &str| Disclosure {
        label: label.to_owned(),
        open: false,
        action: expand(format!("{KEY}{suffix}")),
        body: Vec::new(),
    };
    Tool {
        state: ToolState::Ok,
        name: "bash".into(),
        summary: "cargo build".into(),
        outcome: "exit 0".into(),
        outcome_hue: Hue::Neutral,
        detail: None,
        note: None,
        hidden: None,
        time: None,
        view: None,
        tail: Vec::new(),
        open: true,
        body: vec![
            Section::Text {
                label: "command".into(),
                text: "cargo build".into(),
            },
            Section::Text {
                label: "output".into(),
                text: "Compiling corral".into(),
            },
        ],
        more_output: Some(disclosure(
            "Show more output · 160 lines more",
            "#more-output",
        )),
        raw: Some(disclosure("Show raw details", RAW_DETAILS)),
        more: More::Whole,
        action: Some(expand(KEY.into())),
        fold: Default::default(),
    }
}

#[component]
fn RawFixture() -> impl IntoElement {
    let app = AppState::install(Form::Desktop);
    let raw = format!("{KEY}{RAW_DETAILS}");
    view()
        .w(px(700.0))
        .child(tool(app, &opened(), "x"))
        .child(dynamic(move || {
            let asked = app
                .session
                .with(|state| state.ui(SESSION).expanded.contains(&raw));
            text(if asked { "raw asked" } else { "raw not asked" }).into_element()
        }))
}

#[test]
fn raw_details_are_a_keyboard_disclosure_that_reports_its_state() {
    let mut config = EngineConfig::new(Root::of::<RawFixture>());
    config.viewport = Size::new(px(900.0), px(600.0));
    config.environment.os = Os::Linux;
    config.environment.idiom = Idiom::Desktop;
    let mut headless = Headless::start(config).unwrap();
    headless.wait_for("id:btn-raw-details-x").unwrap();
    for id in ["btn-more-output-x", "btn-raw-details-x"] {
        let state = headless
            .screen()
            .accessibility_state(&format!("id:{id}"))
            .unwrap();
        assert_eq!(state.expanded, Some(false), "{id} reports it is closed");
    }
    assert!(
        !headless
            .screen()
            .texts()
            .iter()
            .any(|t| t.contains("recorded")),
        "no raw record is drawn until asked for"
    );
    assert!(headless.screen().texts().contains(&"raw not asked"));
    // The row's head, Show more output, then Show raw details.
    headless.press_keys(&["Tab", "Tab", "Tab"]).unwrap();
    headless.press_key("Return").unwrap();
    assert!(
        headless.screen().texts().contains(&"raw asked"),
        "Return on the focused control asks for raw details"
    );
}
