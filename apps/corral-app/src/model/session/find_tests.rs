use crate::model::hue::Hue;
use crate::model::text::flat;

use super::Action;
use super::find::{matches, step};
use super::transcript::{
    Message, MessageItem, MessageKind, More, Prose, Thinking, Tool, ToolState, Transcript,
};

pub(super) fn prose(words: &str) -> MessageItem {
    MessageItem::Prose(Prose {
        markdown: words.into(),
        more: More::Whole,
        streaming: false,
    })
}

pub(super) fn thinking(words: &str) -> MessageItem {
    MessageItem::Thinking(Thinking {
        text: words.into(),
        open: true,
        hidden: String::new(),
        hidden_all: false,
        more: More::Whole,
        streaming: false,
        action: Action::Back,
    })
}

pub(super) fn tool(summary: &str) -> MessageItem {
    MessageItem::Tool(Tool {
        state: ToolState::Ok,
        name: "bash".into(),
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
        more: More::Whole,
        action: None,
        fold: Default::default(),
        more_output: None,
        raw: None,
    })
}

pub(super) fn message(anchor: &str, kind: MessageKind, items: Vec<MessageItem>) -> Message {
    Message {
        id: anchor.into(),
        anchor: anchor.into(),
        kind,
        avatar: "C",
        hue: Hue::default(),
        head: Vec::new(),
        author: match kind {
            MessageKind::Bubble => "you".into(),
            _ => "build".into(),
        },
        detail: String::new(),
        tag: None,
        tag_facts: None,
        items,
        keys: Vec::new(),
        footer: None,
        live: false,
    }
}

fn sample() -> Transcript {
    Transcript::of_messages(vec![
        message(
            "m1",
            MessageKind::Bubble,
            vec![prose("Fix the Parser please")],
        ),
        message(
            "m2",
            MessageKind::Agent,
            vec![
                thinking("the parser is in src/parse.rs"),
                prose("I changed PARSER.rs and the ÄPFEL test."),
            ],
        ),
        message("m3", MessageKind::Agent, vec![tool("cargo test parser")]),
    ])
}

/// Matching ignores case on both sides, non-ASCII included, and its ranges hold in the
/// original text, so the excerpt marks the words as they were written.
#[test]
fn find_matches_any_case_and_keeps_the_written_words() {
    assert_eq!(matches("Fix the Parser", "pARSER"), vec![(8, 14)]);
    let text = "the ÄPFEL test";
    let found = matches(text, "äpfel");
    assert_eq!(found.len(), 1);
    let (start, end) = found[0];
    assert_eq!(&text[start..end], "ÄPFEL");
    assert!(matches("anything", "").is_empty());

    let transcript = sample();
    let find = transcript
        .find("parser", usize::MAX)
        .expect("a query searches");
    assert_eq!(
        find.total, 4,
        "prose, thinking and a tool's line are searched"
    );
    let found = find.found.expect("stands on a match");
    assert_eq!(
        found.anchor, "m3",
        "an open search stands on the newest match"
    );
    assert!(
        found
            .excerpt
            .iter()
            .any(|span| span.bold && span.text == "parser")
    );
    let first = transcript.find("PaRsEr", 0).and_then(|f| f.found);
    assert_eq!(
        first.map(|f| (f.anchor, flat(&f.excerpt))),
        Some(("m1".into(), "Fix the Parser please".into()))
    );
    assert_eq!(
        transcript.find("nowhere", 0).map(|f| (f.total, f.count)),
        Some((0, "no matches".into()))
    );
    assert_eq!(transcript.find("  ", 0), None, "a blank query is no search");
}

/// Previous and next walk every match and wrap at both ends; walking from the newest (where a
/// search opens) goes back to the one before it.
#[test]
fn find_previous_and_next_wrap_around_the_matches() {
    assert_eq!(step(usize::MAX, 4, -1), Some(2));
    assert_eq!(step(3, 4, 1), Some(0));
    assert_eq!(step(0, 4, -1), Some(3));
    assert_eq!(step(0, 0, 1), None);
    let transcript = sample();
    let anchors: Vec<String> = (0..4)
        .filter_map(|at| transcript.find("parser", at)?.found.map(|f| f.anchor))
        .collect();
    assert_eq!(anchors, ["m1", "m2", "m2", "m3"]);
    assert_eq!(
        transcript.find("parser", 1).map(|f| f.count),
        Some("2 of 4".into())
    );
}

/// A transcript with older pages not loaded says they were not searched, and nothing in the
/// search reads them; a fully loaded one says nothing.
#[test]
fn find_says_older_pages_not_loaded_were_not_searched() {
    let mut transcript = sample();
    assert_eq!(transcript.find("parser", 0).and_then(|f| f.note), None);
    transcript.older_cursor = Some("page-2".into());
    let note = transcript
        .find("parser", 0)
        .and_then(|f| f.note)
        .expect("older pages are named");
    assert!(note.contains("Older messages are not loaded"));
    let none = transcript.find("nowhere", 0).expect("a search");
    assert_eq!(none.total, 0);
    assert!(
        none.note.is_some(),
        "no match still says what was not searched"
    );
}
