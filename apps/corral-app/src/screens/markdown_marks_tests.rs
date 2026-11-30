use super::*;

const EXAMPLES: &str = include_str!("../../../../docs/contracts/reading-marks-v1/examples.json");

/// A mark read back: its block, start, end and kind.
type Found = (usize, usize, usize, String);

/// A marked document read back as the contract's blocks and marks: the projected text of each
/// block, and each run of adjacent pieces of one kind as one mark.
fn read_back(document: &mut Document) -> (Vec<String>, Vec<Found>) {
    let mut blocks = Vec::new();
    let mut marks = Vec::new();
    walk(document, &mut |content, _: Leaf| {
        let block = blocks.len();
        let mut text = String::new();
        let mut at = 0;
        collect(content, block, &mut text, &mut at, &mut marks);
        blocks.push(text);
    });
    (blocks, marks)
}

fn collect(
    content: &[Inline],
    block: usize,
    text: &mut String,
    at: &mut usize,
    marks: &mut Vec<Found>,
) {
    for inline in content {
        match inline {
            Inline::Custom(node) if node.name == MARK => {
                let kind = node.attributes["kind"].clone();
                let len = node.text.chars().count();
                match marks.last_mut() {
                    Some(last) if last.0 == block && last.2 == *at && last.3 == kind => {
                        last.2 += len;
                    }
                    _ => marks.push((block, *at, *at + len, kind)),
                }
                text.push_str(&node.text);
                *at += len;
            }
            other => match container(other) {
                Some(children) => collect(children, block, text, at, marks),
                None => {
                    let scalars = project(std::slice::from_ref(other));
                    *at += scalars.len();
                    text.extend(scalars.iter().map(|s| s.c));
                }
            },
        }
    }
}

/// The shared span examples: the same Markdown has the same projected blocks and marks here as
/// in Corral Pi. Command, log and diff cases never reach a Markdown view, so they bypass it.
#[test]
fn the_shared_span_examples_mark_as_the_contract_says() {
    let examples: serde_json::Value = serde_json::from_str(EXAMPLES).unwrap();
    let mut ran = 0;
    for case in examples["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        if case["kind"] != "markdown" {
            continue;
        }
        let phrases: Vec<String> = case["phrases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|phrase| phrase.as_str().unwrap().to_owned())
            .collect();
        let marking = Marking::new(case["cues"].as_bool().unwrap(), &phrases);
        let source = case["source"].as_str().unwrap();
        let provisional = case.get("openBlock").is_some();
        // A streaming case takes the chat's path: its parse, then the probe of what is open.
        let mut document = super::super::parse(source, provisional);
        let settled = provisional.then(|| settled(source, &document));
        apply(&mut document, &marking, settled.as_deref());
        // Soft breaks are spaces again in the drawn document; the contract's projection keeps
        // them as line feeds, which only the matcher saw.
        let (blocks, marks) = read_back(&mut document);
        let expected: Vec<String> = case["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|block| block.as_str().unwrap().replace('\n', " "))
            .collect();
        assert_eq!(blocks, expected, "{id}");
        if provisional {
            assert_eq!(
                case["openBlock"],
                blocks.len() - 1,
                "{id}: the tail is open"
            );
        }
        let expected: Vec<Found> = case["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|mark| {
                (
                    mark[0].as_u64().unwrap() as usize,
                    mark[1].as_u64().unwrap() as usize,
                    mark[2].as_u64().unwrap() as usize,
                    mark[3].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(marks, expected, "{id}");
        ran += 1;
    }
    assert!(ran >= 10, "the fixture's Markdown cases ran");
}

/// Marks must never change the words: with marks on, the document's text (what a selection
/// copies) is the text with marks off.
#[test]
fn marking_keeps_the_documents_text() {
    let source = "**Warning:** review the *dry run*\nnow, then `review` [review](https://x.test).\n\n| a | review |\n|---|---|\n| b | c |";
    let mut plain = super::super::parse(source, false);
    apply(&mut plain, &Marking::default(), None);
    let mut marked = super::super::parse(source, false);
    apply(
        &mut marked,
        &Marking::new(true, &["review".to_owned(), "dry run now".to_owned()]),
        None,
    );
    assert_eq!(marked.plain_text(), plain.plain_text());
    assert!(
        serde_json::to_string(&marked.blocks)
            .unwrap()
            .contains(MARK)
    );
    assert!(
        plain.plain_text().contains("dry run now"),
        "a soft break reads as a space again"
    );
}

/// What the parser keeps for the matcher never shows: a soft break inside a link's label reads
/// as a space again, and raw HTML, shown as its literal text, is opaque: an inline tag is one
/// object character (the words between tags are prose), an HTML block is no prose at all.
#[test]
fn soft_breaks_in_links_flow_and_raw_html_is_opaque() {
    let source = "[first\nsecond](https://x.test) <b>review</b>\n\n<div>\nreview\n</div>";
    let mut document = super::super::parse(source, false);
    let phrases = ["review".to_owned(), "b".to_owned(), "div".to_owned()];
    apply(&mut document, &Marking::new(true, &phrases), None);
    let text = document.plain_text();
    assert!(
        text.contains("first second") && text.contains("<b>review</b>"),
        "{text:?}"
    );
    let (_, marks) = read_back(&mut document);
    assert_eq!(marks, [(0, 14, 20, "personal".to_owned())]);
}

/// A linked image is one opaque character, so a word right after it still starts a match.
#[test]
fn a_linked_image_is_one_object_character() {
    let mut document = super::super::parse("[![shot](/pic)](https://x.test) review", false);
    apply(
        &mut document,
        &Marking::new(true, &["review".to_owned()]),
        None,
    );
    let (_, marks) = read_back(&mut document);
    assert_eq!(marks, [(0, 2, 8, "personal".to_owned())]);
}

/// The marks of `source` as a chat draws it while it still streams, with `phrases`.
fn streamed(source: &str, phrases: &[&str]) -> Vec<Found> {
    let phrases: Vec<String> = phrases.iter().map(|phrase| (*phrase).to_owned()).collect();
    let mut document = super::super::parse(source, true);
    let settled = settled(source, &document);
    apply(&mut document, &Marking::new(true, &phrases), Some(&settled));
    read_back(&mut document).1
}

/// While a message streams, only the text block still being written stays unmarked: one a
/// fence, a definition or a line ending settles is marked, at the root and in a quote alike, and
/// a paragraph a newline (or the parser's closing) only pauses is not.
#[test]
fn a_streaming_message_withholds_only_the_block_being_written() {
    let cue = |start| {
        vec![
            (0, start, start + 8, "warning".to_owned()),
            (0, start + 9, start + 15, "personal".to_owned()),
        ]
    };
    for source in [
        "Warning: review\n\n```rust\nfn run() {}",
        "> Warning: review\n> ```rust\n> fn run() {}",
        "- Warning: review\n\n  ```text\n  x",
        "Warning: review\n\n[ref]: /x",
        "Warning: review\n\n",
        "Warning: review [it][r]\n\n[r]: /target",
    ] {
        assert_eq!(streamed(source, &["review"]), cue(0), "{source:?}");
    }
    for source in [
        "Warning: review",
        "Warning: review\n",
        "Warning: review\n\u{a0}\n",
        "Warning: review [x](https://example.test",
        "Warning: review\n-",
    ] {
        assert_eq!(streamed(source, &["review"]), [], "{source:?}");
    }
    // A settled footnote stays marked though the probe adds a body block before the notes.
    let note = "Use[^x]\n\n[^x]: Warning: review\n\n";
    let mut document = super::super::parse(note, true);
    let settled = settled(note, &document);
    assert_eq!(settled, [true, true]);
    apply(&mut document, &Marking::new(true, &[]), Some(&settled));
    assert!(
        serde_json::to_string(&document.footnotes)
            .unwrap()
            .contains(MARK)
    );
    let heading = vec![(0, 2, 8, "personal".to_owned())];
    assert_eq!(streamed("# A review\n", &["review"]), heading);
    assert_eq!(streamed("# A review", &["review"]), []);
}

/// While a table streams, its last row's cells are still being written and stay unmarked, also
/// inside a list and with the row's closing pipe, until the row's line ends.
#[test]
fn a_streaming_tables_last_row_stays_unmarked() {
    let source = "- item\n\n  | a | b |\n  | - | - |\n  | review | review |\n  | review | review";
    let blocks: Vec<usize> = streamed(source, &["review"])
        .iter()
        .map(|mark| mark.0)
        .collect();
    assert_eq!(blocks, [3, 4]);
    // A trailing pipe adds only a dropped cell: the row stays open until its line ends.
    let row = "| a | b |\n| - | - |\n| review | review |";
    assert_eq!(streamed(row, &["review"]), []);
    assert_eq!(streamed(&format!("{row}\n"), &["review"]).len(), 2);
    // A settled table keeps its marks while a later fence receives pipes.
    let fenced = format!("{row}\n\n```rust\nlet f = |");
    assert_eq!(streamed(&fenced, &["review"]).len(), 2);
    assert_eq!(streamed(&format!("{fenced}x|"), &["review"]).len(), 2);
    // A row with its closing pipe inside a list or a quote is open until its line ends too.
    for open in [
        "- x\n\n  | a | b |\n  | - | - |\n  | review | review |",
        "> | a | b |\n> | - | - |\n> | review | review |",
    ] {
        let found = streamed(open, &["review"]);
        assert!(found.is_empty(), "{open:?}: {found:?}");
        assert_eq!(
            streamed(&format!("{open}\n"), &["review"]).len(),
            2,
            "{open:?}"
        );
    }
    // The same in a footnote's table, and a bare CR ends a row as LF does.
    let note = "See[^x].\n\n[^x]: More\n\n    | a | b |\n    | - | - |\n    | review | review |";
    assert_eq!(streamed(note, &["review"]), []);
    assert_eq!(streamed(&format!("{note}\n"), &["review"]).len(), 2);
    assert_eq!(streamed(&format!("{row}\r"), &["review"]).len(), 2);
}

/// A raw HTML block shows its literal text but is no block of prose: the paragraph after it is
/// the first block.
#[test]
fn a_raw_html_block_is_not_a_prose_block() {
    let mut document = super::super::parse("<div>\nreview\n</div>\n\nreview", false);
    apply(
        &mut document,
        &Marking::new(true, &["review".to_owned()]),
        None,
    );
    assert!(document.plain_text().contains("<div>"));
    let (blocks, marks) = read_back(&mut document);
    assert_eq!(blocks, ["review"]);
    assert_eq!(marks, [(0, 0, 6, "personal".to_owned())]);
}
