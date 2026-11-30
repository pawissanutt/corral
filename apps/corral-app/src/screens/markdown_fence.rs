//! Whether Markdown still arriving ends inside a fenced block its closing fence has not reached.
//! The streaming parser closes such a block so its code shows as it grows, which reads exactly
//! like a closed one; the app draws a Mermaid fence only once its closing fence has arrived, so
//! a half-written diagram is read as its source rather than drawn, refused or redrawn per token.

use nsh_base::text_view::{Block, CodeBlock, CustomNode};

/// Whether `source`, still being written, ends inside an open fence. A last line without its
/// line break has not closed anything yet: the parser holds a fence being typed back too.
pub(crate) fn open_at_end(source: &str) -> bool {
    let complete = match source.rfind('\n') {
        Some(at) => &source[..at + 1],
        None => "",
    };
    let mut fence: Option<(char, usize)> = None;
    for line in complete.lines() {
        let line = unnested(line);
        match fence {
            Some((mark, length)) => {
                let run = line.chars().take_while(|c| *c == mark).count();
                if run >= length && line[run * mark.len_utf8()..].trim().is_empty() {
                    fence = None;
                }
            }
            None => {
                let Some(mark) = line.chars().next().filter(|c| matches!(c, '`' | '~')) else {
                    continue;
                };
                let run = line.chars().take_while(|c| *c == mark).count();
                // A backtick fence's info string holds no backtick: ```` ``x`` ```` is inline.
                if run >= 3 && !(mark == '`' && line[run..].contains('`')) {
                    fence = Some((mark, run));
                }
            }
        }
    }
    fence.is_some()
}

/// A line without the quote markers, indentation and list marker that hold it.
fn unnested(line: &str) -> &str {
    let mut rest = line.trim_start_matches([' ', '\t', '>']);
    loop {
        let marker = if rest.starts_with(['-', '*', '+']) {
            1
        } else {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 && rest[digits..].starts_with(['.', ')']) {
                digits + 1
            } else {
                return rest;
            }
        };
        let after = &rest[marker..];
        if !after.starts_with([' ', '\t']) {
            return rest;
        }
        rest = after.trim_start_matches([' ', '\t', '>']);
    }
}

/// Turns the last diagram node among `blocks` (in reading order, at any depth) back into the
/// code block it was: the fence still open. Whether one was found.
pub(crate) fn reopen_last(blocks: &mut [Block], name: &str) -> bool {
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

    /// T-2190: a fence the parser closes while streaming must still read as open, and a closed
    /// one as closed, so a diagram is drawn exactly when its closing fence arrives.
    #[test]
    fn a_fence_is_open_until_its_closing_line_ends() {
        let open = "Here:\n\n```mermaid\nflowchart LR\n  A --> B\n";
        assert!(open_at_end(open));
        assert!(open_at_end(&format!("{open}``")));
        assert!(open_at_end(&format!("{open}```")));
        assert!(!open_at_end(&format!("{open}```\n")));
        assert!(!open_at_end(&format!("{open}```\n\nMore words")));
        assert!(open_at_end("- item\n\n  ~~~~mermaid\n  graph TD\n  ~~~\n"));
        assert!(!open_at_end("> ```mermaid\n> graph TD\n> ```\n"));
        assert!(!open_at_end("``inline`` words\n"));
    }
}
