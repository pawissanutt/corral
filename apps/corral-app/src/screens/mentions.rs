//! File mentions linked where text is laid out: each repository path a text writes, in words or
//! as inline code (`src/lib.rs:18`), becomes a link that opens the file over the page in the
//! project and at the version the text was written against. The surface drawing the text says
//! which ([`with_origin`]); without one nothing is linked, as nothing could be resolved. Linking
//! reads nothing: a file is resolved only when its link is pressed.

use nsh_base::text_view::{Block, Inline};
use nsh_core::prelude::*;

use crate::model::files::mention::{self, Mention, Origin};

/// The origin of the text drawn under a view, as a context, read when a mention is pressed.
#[derive(Clone, Copy)]
struct Scope(Memo<Option<Origin>>);

/// `build`'s text with its file mentions linked, each resolved when pressed in the project and
/// at the version `origin` then names (none: the press says the project is not known).
pub(crate) fn with_origin(
    origin: Memo<Option<Origin>>,
    build: impl FnOnce() -> AnyElement + 'static,
) -> AnyElement {
    let build = std::cell::Cell::new(Some(build));
    dynamic(move || {
        provide_context(Scope(origin));
        untracked(|| build.take().map(|build| build()))
    })
    .into_element()
}

/// The same, for a text whose origin does not change while it shows.
pub(crate) fn with_fixed_origin(
    origin: Option<Origin>,
    build: impl FnOnce() -> AnyElement + 'static,
) -> AnyElement {
    with_origin(computed(move || origin.clone()), build)
}

/// Where the text drawn here resolves its mentions, when its surface says; None links none.
pub(crate) fn scope() -> Option<Memo<Option<Origin>>> {
    use_context::<Scope>().map(|scope| scope.0)
}

/// Every file mention of `document`, in its blocks and its footnotes, as a link to it.
pub(crate) fn link_document(document: &mut nsh_base::text_view::Document) {
    link_blocks(&mut document.blocks);
    for note in &mut document.footnotes {
        link_blocks(&mut note.children);
    }
}

/// Every file mention among `blocks` as a link to it; inside an existing link (a citation or a
/// URL) nothing changes, and inline code that is exactly a mention becomes a link around it.
fn link_blocks(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Paragraph { content } | Block::Heading { content, .. } => {
                *content = link_inlines(std::mem::take(content));
            }
            Block::Blockquote { children, .. } => link_blocks(children),
            Block::List { items, .. } => {
                for item in items {
                    link_blocks(&mut item.children);
                }
            }
            Block::Table(table) => {
                for cell in table.head.iter_mut().chain(table.rows.iter_mut().flatten()) {
                    cell.content = link_inlines(std::mem::take(&mut cell.content));
                }
            }
            Block::Details {
                summary, children, ..
            } => {
                *summary = link_inlines(std::mem::take(summary));
                link_blocks(children);
            }
            _ => {}
        }
    }
}

fn link(mention: &Mention, content: Vec<Inline>) -> Inline {
    Inline::Link {
        url: mention.url(),
        title: None,
        content,
    }
}

fn link_inlines(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    for inline in inlines {
        match inline {
            Inline::Text { text } => link_text(&text, &mut out),
            Inline::Code { code } => match mention::mention(code.trim()) {
                Some(found) => out.push(link(&found, vec![Inline::Code { code }])),
                None => out.push(Inline::Code { code }),
            },
            Inline::Strong { content } => out.push(Inline::Strong {
                content: link_inlines(content),
            }),
            Inline::Emphasis { content } => out.push(Inline::Emphasis {
                content: link_inlines(content),
            }),
            Inline::Strikethrough { content } => out.push(Inline::Strikethrough {
                content: link_inlines(content),
            }),
            Inline::Underline { content } => out.push(Inline::Underline {
                content: link_inlines(content),
            }),
            other => out.push(other),
        }
    }
    out
}

/// `text` as runs of words and links: each word that is a mention is linked without the
/// sentence's punctuation around it (`(see src/lib.rs:18).` links `src/lib.rs:18`).
fn link_text(text: &str, out: &mut Vec<Inline>) {
    let mut words = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let blank = rest.len() - rest.trim_start().len();
        words.push_str(&rest[..blank]);
        rest = &rest[blank..];
        // A comma ends a word too: `src/a.rs:1,src/b.rs:2` names two files.
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ',')
            .map_or(rest.len(), |at| at.max(1));
        let word = &rest[..end];
        rest = &rest[end..];
        let Some(found) = mention::mention(word) else {
            words.push_str(word);
            continue;
        };
        let (lead, core, trail) = mention::core(word);
        words.push_str(lead);
        if !words.is_empty() {
            out.push(Inline::text(std::mem::take(&mut words)));
        }
        out.push(link(&found, vec![Inline::text(core.to_owned())]));
        words.push_str(trail);
    }
    if !words.is_empty() {
        out.push(Inline::text(words));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(text: &str) -> (Vec<String>, String) {
        let mut out = Vec::new();
        link_text(text, &mut out);
        let mut urls = Vec::new();
        let mut shown = String::new();
        for inline in out {
            match inline {
                Inline::Link { url, content, .. } => {
                    urls.push(url);
                    for part in content {
                        if let Inline::Text { text } = part {
                            shown.push_str(&format!("[{text}]"));
                        }
                    }
                }
                Inline::Text { text } => shown.push_str(&text),
                _ => {}
            }
        }
        (urls, shown)
    }

    /// The sentence's punctuation stays outside the link and the words keep every character.
    #[test]
    fn a_mention_is_linked_without_the_punctuation_beside_it() {
        let (urls, shown) =
            linked("See (src/lib.rs:18), then `x` and https://a.test/b.rs; T-12:3 stays.");
        assert_eq!(urls, ["corral-file:src/lib.rs#L18"]);
        assert_eq!(
            shown,
            "See ([src/lib.rs:18]), then `x` and https://a.test/b.rs; T-12:3 stays."
        );
    }
}
