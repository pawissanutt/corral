//! Reading marks in a parsed Markdown document (`docs/contracts/reading-marks-v1`): each
//! paragraph, heading and table cell projected to its visible text (links, inline code and
//! images opaque, a break a barrier), marked by `model::reading::marks`, and its text runs
//! split so each marked piece is a [`MARK`] node the text view paints with [`Painter`].
//!
//! A mark node holds exactly the characters it replaces, so the document's text, what a
//! selection copies and the source are the same with marks on or off.

use nsh_base::text_view::document::TableCell;
use nsh_base::text_view::{
    Block, CustomNode, Document, Inline, MarkdownPlugin, ParseContext, mdast,
};
use nsh_core::prelude::*;

use crate::model::reading::marks::{Kind, Mark, Marking, Scalar};
use crate::ui::tokens::{Token, color};

/// The name of a marked piece of text.
pub(super) const MARK: &str = "corral-mark";

/// Read while parsing: a text with a soft line break keeps its line break, which the parser
/// would make a space, so no phrase matches across it. [`apply`] makes it a space again.
pub(super) struct SoftBreaks;

impl MarkdownPlugin for SoftBreaks {
    fn name(&self) -> &str {
        "corral-soft-breaks"
    }

    fn inline(&self, node: &mdast::Node, _: &mut ParseContext<'_>) -> Option<Inline> {
        match node {
            mdast::Node::Text(text) if text.value.contains('\n') => {
                Some(Inline::text(text.value.clone()))
            }
            _ => None,
        }
    }
}

/// Paints [`MARK`] nodes in text: a cue's label in its kind's ink and semibold, a personal
/// phrase on its fill (underlined too in a terminal, where fills are the terminal's ground).
pub(super) struct Painter {
    pub terminal: bool,
}

impl MarkdownPlugin for Painter {
    fn name(&self) -> &str {
        "corral-marks"
    }

    fn render(&self, node: &CustomNode) -> Option<AnyElement> {
        if node.name != MARK {
            return None;
        }
        let kind = node
            .attributes
            .get("kind")
            .and_then(|kind| Kind::from_slug(kind))?;
        let piece = text(node.text.clone());
        let cue = |token| {
            text(node.text.clone())
                .text_color(color(token))
                .font_weight(FontWeight::SEMIBOLD)
                .into_element()
        };
        Some(match kind {
            Kind::Personal => piece
                .bg(color(Token::MarkBg))
                .text_color(color(Token::MarkInk))
                .rounded(px(3.0))
                .when(self.terminal, |piece| piece.underline())
                .into_element(),
            Kind::Decision => cue(Token::CueDecision),
            Kind::Warning => cue(Token::CueWarning),
            Kind::Blocker => cue(Token::CueBlocker),
            Kind::NextStep => cue(Token::CueNextStep),
        })
    }
}

/// `document` marked as `marking` says, every soft line break a space again. While
/// `provisional`, the last text block of the document's last block is still being written:
/// it stays unmarked until a block boundary or the stream's end settles it.
pub(super) fn apply(document: &mut Document, marking: &Marking, provisional: bool) {
    let last = document.blocks.len().checked_sub(1);
    for (at, block) in document.blocks.iter_mut().enumerate() {
        let open = if provisional && Some(at) == last {
            let mut count = 0_usize;
            visit(std::slice::from_mut(block), &mut |_, _| count += 1);
            count.checked_sub(1)
        } else {
            None
        };
        let mut seen = 0;
        visit(std::slice::from_mut(block), &mut |content, cue_start| {
            let settled = open != Some(seen);
            seen += 1;
            mark(content, marking, cue_start, settled);
        });
    }
    for note in &mut document.footnotes {
        visit(&mut note.children, &mut |content, cue_start| {
            mark(content, marking, cue_start, true);
        });
    }
}

/// Every text block among `blocks` in reading order, and whether a cue may lead it (a
/// paragraph's; a heading, cell or summary never).
fn visit(blocks: &mut [Block], f: &mut dyn FnMut(&mut Vec<Inline>, bool)) {
    for block in blocks {
        match block {
            Block::Paragraph { content } => f(content, true),
            Block::Heading { content, .. } => f(content, false),
            Block::Blockquote { children, .. } => visit(children, f),
            Block::List { items, .. } => {
                for item in items {
                    visit(&mut item.children, f);
                }
            }
            Block::Table(table) => {
                let cells = table.head.iter_mut().chain(table.rows.iter_mut().flatten());
                for TableCell { content, .. } in cells {
                    f(content, false);
                }
            }
            Block::Details {
                summary, children, ..
            } => {
                f(summary, false);
                visit(children, f);
            }
            _ => {}
        }
    }
}

fn mark(content: &mut Vec<Inline>, marking: &Marking, cue_start: bool, settled: bool) {
    if settled && !marking.is_off() {
        let marks = marking.marks(&project(content), cue_start);
        if !marks.is_empty() {
            *content = rewrite(std::mem::take(content), &marks, &mut 0);
        }
    }
    spaces(content);
}

/// The scalars of a block's inline content as the contract projects them.
pub(super) fn project(content: &[Inline]) -> Vec<Scalar> {
    let mut out = Vec::new();
    project_into(content, &mut out);
    out
}

fn project_into(content: &[Inline], out: &mut Vec<Scalar>) {
    for inline in content {
        match inline {
            Inline::Text { text } => out.extend(text.chars().map(|c| Scalar { c, opaque: false })),
            Inline::Break => out.push(Scalar {
                c: '\n',
                opaque: false,
            }),
            Inline::Image(_) => out.push(Scalar {
                c: '\u{fffc}',
                opaque: true,
            }),
            other => match container(other) {
                Some(children) => project_into(children, out),
                None => out.extend(
                    other
                        .plain_text()
                        .chars()
                        .map(|c| Scalar { c, opaque: true }),
                ),
            },
        }
    }
}

/// The content of an inline whose text joins its neighbours' (emphasis and other styles), not
/// of an opaque one (a link, code, a custom node).
fn container(inline: &Inline) -> Option<&Vec<Inline>> {
    match inline {
        Inline::Strong { content }
        | Inline::Emphasis { content }
        | Inline::Strikethrough { content }
        | Inline::Underline { content }
        | Inline::Superscript { content }
        | Inline::Subscript { content }
        | Inline::Small { content }
        | Inline::Highlight { content, .. }
        | Inline::TextStyle { content, .. } => Some(content),
        _ => None,
    }
}

fn container_mut(inline: &mut Inline) -> Option<&mut Vec<Inline>> {
    match inline {
        Inline::Strong { content }
        | Inline::Emphasis { content }
        | Inline::Strikethrough { content }
        | Inline::Underline { content }
        | Inline::Superscript { content }
        | Inline::Subscript { content }
        | Inline::Small { content }
        | Inline::Highlight { content, .. }
        | Inline::TextStyle { content, .. } => Some(content),
        _ => None,
    }
}

/// `content` with each text run's marked pieces as [`MARK`] nodes; `at` is the scalar offset
/// of `content` in its block.
fn rewrite(content: Vec<Inline>, marks: &[Mark], at: &mut usize) -> Vec<Inline> {
    let mut out = Vec::with_capacity(content.len());
    for mut inline in content {
        if let Inline::Text { text } = &inline {
            split(text, marks, at, &mut out);
            continue;
        }
        if let Some(children) = container_mut(&mut inline) {
            *children = rewrite(std::mem::take(children), marks, at);
        } else {
            *at += project(std::slice::from_ref(&inline)).len();
        }
        out.push(inline);
    }
    out
}

fn split(text: &str, marks: &[Mark], at: &mut usize, out: &mut Vec<Inline>) {
    let flush = |piece: &mut String, mark: Option<usize>, out: &mut Vec<Inline>| {
        if piece.is_empty() {
            return;
        }
        let taken = std::mem::take(piece);
        out.push(match mark.and_then(|n| marks.get(n)) {
            Some(mark) => Inline::Custom(
                CustomNode::new(MARK)
                    .with_text(taken)
                    .with_attribute("kind", mark.kind.slug()),
            ),
            None => Inline::text(taken),
        });
    };
    let mut piece = String::new();
    let mut piece_mark = None;
    for c in text.chars() {
        let mark = marks
            .iter()
            .position(|mark| (mark.start..mark.end).contains(at));
        if mark != piece_mark {
            flush(&mut piece, piece_mark, out);
            piece_mark = mark;
        }
        piece.push(c);
        *at += 1;
    }
    flush(&mut piece, piece_mark, out);
}

/// Every soft line break [`SoftBreaks`] kept in `content`'s text made a space, as the parser
/// would have it: the paragraph flows.
fn spaces(content: &mut [Inline]) {
    for inline in content {
        match inline {
            Inline::Text { text } if text.contains('\n') => *text = text.replace('\n', " "),
            other => {
                if let Some(children) = container_mut(other) {
                    spaces(children);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "markdown_marks_tests.rs"]
mod tests;
