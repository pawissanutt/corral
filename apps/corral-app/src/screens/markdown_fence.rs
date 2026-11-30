//! Whether Markdown still arriving ends inside a fenced block its closing fence has not reached.
//! The streaming parser closes such a block so its code shows as it grows, which reads exactly
//! like a closed one; the app draws a Mermaid fence only once its closing fence has arrived, so
//! a half-written diagram is read as its source rather than drawn, refused or redrawn per token.
//!
//! The parser itself answers, so quotes, lists, indented code and footnotes read as it reads
//! them: a line of a marker is put after the text, and a code block that takes it is the one
//! still open. Without a line break the last line closes a fence when it is a whole closing
//! fence, as the parser reads it, but opens none: the parser holds a fence being opened back.

use nsh_base::text_view::{Block, CodeBlock, CustomNode, Document};

/// A line no reply writes, put after the words to see which block takes it.
const MARK: &str = "\u{2063}corral-open-fence\u{2063}";

/// Where the fence still open stands.
#[derive(Debug, PartialEq)]
pub(crate) enum Open {
    /// Among the document's blocks.
    Blocks,
    /// In the footnote of this label.
    Note(String),
}

/// Where `source`, still being written, ends inside an open fence, as `parse` reads Markdown
/// (finished, not repaired); none when every fence is closed.
pub(crate) fn open_at_end(source: &str, parse: impl Fn(&str) -> Document) -> Option<Open> {
    if !source.contains("```") && !source.contains("~~~") {
        return None;
    }
    // The mark stands in the container the last written line stands in (its quote markers, its
    // indent, a list marker as the spaces its item's content is indented by), so it stays in the
    // list item or quote the fence is in. Blank lines say nothing of where they stand: a fence
    // keeps them, and the line before them decides.
    let held = |text: &str| {
        let last = text
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default();
        marked(&parse(&format!("{text}\n{}{MARK}\n", lead(last))))
    };
    // The complete lines first: a fence the last, unfinished line opens is not open yet.
    let complete = source.rfind('\n').map_or("", |at| &source[..at]);
    let open = held(complete)?;
    if complete.len() + 1 >= source.len() {
        return Some(open);
    }
    // The unfinished line may close it.
    held(source)
}

/// What puts a line after `line` in the same container: its indent and quote markers, each
/// list marker (`-`, `*`, `+`, `1.`, `1)` before a space) turned into as many spaces.
fn lead(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        if let Some(c) = rest
            .chars()
            .next()
            .filter(|c| matches!(c, ' ' | '\t' | '>'))
        {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let marker = if rest.starts_with(['-', '*', '+']) {
            1
        } else if (1..=9).contains(&digits) && rest[digits..].starts_with(['.', ')']) {
            digits + 1
        } else {
            return out;
        };
        if !rest[marker..].starts_with([' ', '\t']) {
            return out;
        }
        out.push_str(&" ".repeat(marker));
        rest = &rest[marker..];
    }
}

/// The place of the code block that took the mark.
fn marked(document: &Document) -> Option<Open> {
    if holds(&document.blocks) {
        return Some(Open::Blocks);
    }
    document
        .footnotes
        .iter()
        .find(|note| holds(&note.children))
        .map(|note| Open::Note(note.label.clone()))
}

fn holds(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::CodeBlock(code) => code.code.contains(MARK),
        Block::Blockquote { children, .. } | Block::Details { children, .. } => holds(children),
        Block::List { items, .. } => items.iter().any(|item| holds(&item.children)),
        _ => false,
    })
}

/// Turns the diagram node where `open` stands back into the code block it was.
pub(crate) fn reopen(document: &mut Document, open: &Open, name: &str) {
    match open {
        Open::Blocks => {
            reopen_last(&mut document.blocks, name);
        }
        Open::Note(label) => {
            if let Some(note) = document.footnotes.iter_mut().find(|n| n.label == *label) {
                reopen_last(&mut note.children, name);
            }
        }
    }
}

/// Turns the last diagram node among `blocks` (the last block, at any depth) back into the
/// code block it was: the fence still open. Whether one was found.
fn reopen_last(blocks: &mut [Block], name: &str) -> bool {
    // The open fence is the last block; any before it is closed.
    let Some(block) = blocks.last_mut() else {
        return false;
    };
    match block {
        Block::Custom(node) if node.name == name => {
            *block = Block::CodeBlock(code_of(node));
            true
        }
        Block::Blockquote { children, .. } | Block::Details { children, .. } => {
            reopen_last(children, name)
        }
        Block::List { items, .. } => items
            .last_mut()
            .is_some_and(|item| reopen_last(&mut item.children, name)),
        _ => false,
    }
}

fn code_of(node: &CustomNode) -> CodeBlock {
    let language = node
        .attributes
        .get("language")
        .filter(|language| !language.is_empty())
        .cloned();
    CodeBlock::new(language, node.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::text_view::{MarkdownOptions, Parser};

    fn parse(markdown: &str) -> Document {
        let options = MarkdownOptions {
            html: false,
            ..MarkdownOptions::default()
        };
        Parser::new().options(options).markdown(markdown)
    }

    fn open(source: &str) -> Option<Open> {
        open_at_end(source, parse)
    }

    /// T-2190: a fence the parser closes while streaming must still read as open, and a closed
    /// one as closed (a whole closer without its line break included, as the parser reads it),
    /// so a diagram is drawn exactly when its closing fence arrives. Containers, indented code
    /// and footnotes read as the parser reads them.
    #[test]
    fn a_fence_is_open_until_the_parser_reads_its_closing_fence() {
        let fence = "Here:\n\n```mermaid\nflowchart LR\n  A --> B\n";
        assert_eq!(open(fence), Some(Open::Blocks));
        assert_eq!(open(&format!("{fence}``")), Some(Open::Blocks));
        assert_eq!(open(&format!("{fence}``` x")), Some(Open::Blocks));
        assert_eq!(open(&format!("{fence}```")), None);
        assert_eq!(open(&format!("{fence}```\n\nMore words")), None);
        // A fence still being opened is not open yet.
        assert_eq!(open("Words\n\n```merm"), None);
        assert_eq!(
            open("- item\n\n  ~~~~mermaid\n  graph TD\n  ~~~\n"),
            Some(Open::Blocks)
        );
        assert_eq!(open("> ```mermaid\n> graph TD\n> ```\n"), None);
        // Indented code is no fence.
        assert_eq!(
            open("    ~~~\n\n```mermaid\ngraph TD\n  A --> B\n```\n"),
            None
        );
        assert_eq!(
            open("See[^n].\n\n[^n]: Note\n\n    ```mermaid\n    graph TD\n"),
            Some(Open::Note("n".into()))
        );
    }

    /// T-2190 review: a fence in a list item read as closed after its opener, open after its
    /// first line, and closed again after blank lines, so the diagram drew and fell back to
    /// source before its closer arrived. Every beat between the opener's line break and the
    /// closer must read as open.
    #[test]
    fn a_list_items_fence_stays_open_through_every_beat_until_its_closer() {
        let reply = "- ```mermaid\n  flowchart LR; A --> B\n\n\n  ```\n";
        let closer = reply.rfind("  ```").unwrap_or_default();
        let opened = reply.find('\n').unwrap_or_default() + 1;
        for end in opened..reply.len() {
            let beat = &reply[..end];
            let expected = (end < closer + "  ```".len()).then_some(Open::Blocks);
            assert_eq!(open(beat), expected, "{beat:?}");
        }
        assert_eq!(open(reply), None);
        assert_eq!(
            open("1. Steps:\n\n   ```mermaid\n   graph TD\n"),
            Some(Open::Blocks)
        );
    }
}
