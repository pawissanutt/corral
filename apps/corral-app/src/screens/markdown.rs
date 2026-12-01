//! Words as the terminal UI renders them, laid out by NSH's Markdown `TextView` in the app's
//! type: headings, paragraphs, lists, block quotes, inline bold, italic, code and links, tables,
//! and code blocks with a muted language label and no fence characters. Narrow tables become
//! records (`header  cell` rows), so their contents can wrap; a chat message's tables are the app's
//! grid where the message's own measured width holds them comfortably, and records otherwise
//! (`markdown_tables.rs`). Shared by every transcript that shows written Markdown: a watched
//! session's and the assistant's.

use std::cell::RefCell;
use std::rc::Rc;

use nsh_base::text_view::document::TableCell;
use nsh_base::text_view::{
    Block, CodeBlock, CustomNode, Document, Inline, MarkdownOptions, MarkdownPlugins, Parser,
    Table, TextViewElement, TextViewLinkPressEvent, TextViewPart as Part, TextViewParts, text_view,
};
use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::artifacts::mermaid;
use crate::model::cite;
use crate::model::files::mention::{self, Mention, Origin};
use crate::model::reading::marks::Marking;
use crate::model::reading::syntax::{self, Role};
use crate::screens::cites::{keep_cited, link_blocks};
use crate::screens::markdown_fence as fence;
use crate::screens::markdown_links::{
    activate_link, install_link_selection_tracking, link_press_is_selection,
};
#[cfg(test)]
use crate::screens::markdown_links::{
    clear_selection_gesture, pointer_moved, selection_change_state, selection_changed_now,
    take_selection_gesture,
};
use crate::screens::mentions;
use crate::state::AppState;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color, text_size};

#[path = "markdown_grid.rs"]
mod grid;
#[path = "markdown_marks.rs"]
mod marks;
#[path = "markdown_tables.rs"]
mod tables;
pub(crate) use tables::Overhang;
use tables::{Measure, Reach};

/// The tables a text view's document lifted out (`grid::lift`), drawn as the app's grid; a
/// chat message's document replaces them each time it is built.
type Lifted = Rc<RefCell<Rc<[Table]>>>;

/// Below this page width the existing non-chat table layout uses records.
const TABLE_CELLS: f32 = 54.0;

/// The app's type for every text view drawn under the calling view: body text in ink at the
/// form's size, semibold headings a step or two larger, inline code in mono on its fill, links,
/// quotes behind a rule and list markers, each in its Markdown token (the body's ink under
/// Quiet Markdown, the palette's accents under Colorful). A terminal keeps its own type, with
/// only Colorful's inks.
pub(crate) fn provide_styles(app: AppState) {
    provide_styles_with(app, 3.0, 1.5, 0.5);
}

/// Tighter heading scale for embedded Markdown inside Task Overview (strictly below the 15 pt
/// page title).
pub(crate) fn provide_embedded_styles(app: AppState) {
    provide_styles_with(app, 1.5, 0.5, 0.0);
}

fn provide_styles_with(app: AppState, h1_add: f32, h2_add: f32, h3_add: f32) {
    if app.form == Form::Terminal {
        terminal_styles(app);
        return;
    }
    let size = text_size(app.form);
    let parts = TextViewParts::new()
        .part(Part::Root, move |s| {
            s.font_family(FONT_TEXT)
                .text_size(px(size))
                .line_height(px((size * 1.5).round()))
                .text_color(color(Token::Ink))
        })
        .part(Part::Heading, |s| {
            s.font_weight(FontWeight::SEMIBOLD)
                .text_color(color(Token::MdHeading))
        })
        .part(Part::Heading1, move |s| s.text_size(px(size + h1_add)))
        .part(Part::Heading2, move |s| s.text_size(px(size + h2_add)))
        .part(Part::Heading3, move |s| s.text_size(px(size + h3_add)))
        .part(Part::Strong, |s| s.font_weight(FontWeight::SEMIBOLD))
        .part(Part::Code, move |s| {
            s.font_family(FONT_MONO)
                .text_size(px(size * 0.93))
                .bg(color(Token::MdCodeBg))
                .rounded(px(3.0))
        })
        .part(Part::Link, |s| s.text_color(color(Token::MdLink)))
        .part(Part::Blockquote, |s| {
            s.border_l(px(2.0))
                .border_l_color(color(Token::MdQuoteRule))
                .pl(px(10.0))
                .text_color(color(Token::MdQuote))
        })
        .part(Part::ListMarker, |s| s.text_color(color(Token::MdBullet)))
        // Quiet leaves inline code the ink around it (a link's, a quote's) and rules NSH's own
        // hairline, as before reading themes; Colorful gives both their Markdown colours.
        .part(Part::Code, move |s| md_ink(app, s, Token::MdCodeInk))
        .part(Part::Rule, move |s| match colorful(app) {
            true => s.border_color(color(Token::MdRule)),
            false => s,
        });
    provide_context(parts);
}

/// Whether this device reads Markdown Colorful, read as each part is styled: a text view may take
/// the root's parts (`crate::frame`); a switch rebuilds the shells (`ui::tokens::redrawn`).
fn colorful(app: AppState) -> bool {
    app.reading
        .with_untracked(|choice| choice.markdown == crate::model::reading::MarkdownStyle::Colorful)
}

fn md_ink(app: AppState, style: StyleRefinement, ink: Token) -> StyleRefinement {
    if colorful(app) {
        style.text_color(color(ink))
    } else {
        style
    }
}

/// A terminal keeps its own type; under Colorful Markdown its headings, links, list markers and
/// inline code take their Markdown inks (shown only under the original theme there).
fn terminal_styles(app: AppState) {
    let mut parts = TextViewParts::new();
    for (part, ink) in [
        (Part::Heading, Token::MdHeading),
        (Part::Code, Token::MdCodeInk),
        (Part::Link, Token::MdLink),
        (Part::ListMarker, Token::MdBullet),
    ] {
        parts = parts.part(part, move |s| md_ink(app, s, ink));
    }
    provide_context(parts);
}

/// Each table among `blocks` (and inside quotes and list items) as one paragraph per record:
/// every field on its own line, the header bold before the cell.
fn records(blocks: Vec<Block>) -> Vec<Block> {
    blocks
        .into_iter()
        .flat_map(|block| match block {
            Block::Table(table) => record_blocks(&table),
            Block::Blockquote { children, alert } => vec![Block::Blockquote {
                children: records(children),
                alert,
            }],
            Block::Details {
                summary,
                children,
                open,
            } => vec![Block::Details {
                summary,
                children: records(children),
                open,
            }],
            Block::List {
                ordered,
                start,
                loose,
                mut items,
            } => {
                for item in &mut items {
                    item.children = records(std::mem::take(&mut item.children));
                }
                vec![Block::List {
                    ordered,
                    start,
                    loose,
                    items,
                }]
            }
            other => vec![other],
        })
        .collect()
}

/// Every image of `document`, in its blocks and its footnotes, replaced by its alt text.
fn without_images(document: &mut Document) {
    blocks_without_images(&mut document.blocks);
    for note in &mut document.footnotes {
        blocks_without_images(&mut note.children);
    }
}

/// Every image among `blocks`, at any depth, replaced by its alt text.
fn blocks_without_images(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Paragraph { content } | Block::Heading { content, .. } => {
                inlines_without_images(content);
            }
            Block::Blockquote { children, .. } => blocks_without_images(children),
            Block::List { items, .. } => {
                for item in items {
                    blocks_without_images(&mut item.children);
                }
            }
            Block::Table(table) => {
                for cell in table.head.iter_mut().chain(table.rows.iter_mut().flatten()) {
                    inlines_without_images(&mut cell.content);
                }
            }
            Block::Details {
                summary, children, ..
            } => {
                inlines_without_images(summary);
                blocks_without_images(children);
            }
            _ => {}
        }
    }
}

fn inlines_without_images(inlines: &mut [Inline]) {
    for inline in inlines {
        if let Inline::Image(image) = inline {
            let alt = std::mem::take(&mut image.alt);
            *inline = Inline::text(alt);
            continue;
        }
        match inline {
            Inline::Strong { content }
            | Inline::Emphasis { content }
            | Inline::Strikethrough { content }
            | Inline::Underline { content }
            | Inline::Superscript { content }
            | Inline::Small { content }
            | Inline::Subscript { content }
            | Inline::Highlight { content, .. }
            | Inline::Link { content, .. } => inlines_without_images(content),
            _ => {}
        }
    }
}

// Match NSH's standalone-image paragraph rule, including linked groups of images.
fn only_images(content: &[Inline]) -> bool {
    fn walk(content: &[Inline], found: &mut bool) -> bool {
        content.iter().all(|inline| match inline {
            Inline::Image(_) => {
                *found = true;
                true
            }
            Inline::Link { content, .. } => walk(content, found),
            _ => false,
        })
    }
    let mut found = false;
    walk(content, &mut found) && found
}

fn record_blocks(table: &Table) -> Vec<Block> {
    if table.rows.is_empty() {
        return table
            .head
            .iter()
            .map(|cell| Block::paragraph(cell.content.clone()))
            .collect();
    }
    table
        .rows
        .iter()
        .flat_map(|row| record_row(&table.head, row))
        .collect()
}

/// One row of a table with header `head` as records: each field on its own line, the header
/// in bold before the cell.
fn record_row(head: &[TableCell], row: &[TableCell]) -> Vec<Block> {
    let mut content = Vec::new();
    let mut blocks = Vec::new();
    for (at, cell) in row.iter().enumerate() {
        if !content.is_empty() && !head.get(at).is_some_and(|head| only_images(&head.content)) {
            content.push(Inline::Break);
        }
        if let Some(head) = head.get(at) {
            if only_images(&head.content) {
                if !content.is_empty() {
                    blocks.push(Block::paragraph(std::mem::take(&mut content)));
                }
                blocks.push(Block::paragraph(head.content.clone()));
            } else {
                content.push(Inline::Strong {
                    content: head.content.clone(),
                });
                content.push(Inline::Text { text: "  ".into() });
            }
        }
        // Standalone image paragraphs retain NSH's natural sizing.
        if only_images(&cell.content) {
            if !content.is_empty() {
                blocks.push(Block::paragraph(std::mem::take(&mut content)));
            }
            blocks.push(Block::paragraph(cell.content.clone()));
        } else {
            content.extend(cell.content.iter().cloned());
        }
    }
    if !content.is_empty() {
        blocks.push(Block::paragraph(content));
    }
    blocks
}

/// A fenced code block without its fences: the language muted on its own row, then the code in
/// mono, scrolling sideways on the code fill; a terminal indents the code two Cells. Every
/// Markdown view (a chat message, an artifact, a note) draws its fences with this one block.
fn code_block(app: AppState, code: &CodeBlock) -> AnyElement {
    plain_code(app, code.language.as_deref(), &code.code)
}

/// [`code_block`] from its language and code: a language with a lexer here
/// (`model::reading::syntax`) in its syntax roles, any other in the plain code ink.
pub(crate) fn plain_code(app: AppState, language: Option<&str>, code: &str) -> AnyElement {
    let language = language
        .map(str::trim)
        .filter(|language| !language.is_empty())
        .map(str::to_owned);
    let body = highlighted(language.as_deref(), code);
    if app.form == Form::Terminal {
        return view()
            .children(language.map(term::quiet))
            .child(
                view()
                    .pl(term::cells(2.0))
                    .child(body.select_text().text_color(color(Token::CodeInk))),
            )
            .into_element();
    }
    let label = if app.form == Form::Phone { 12.5 } else { 11.0 };
    view()
        .rounded(px(6.0))
        .border_1()
        .border_color(color(Token::Rule))
        .bg(color(Token::CodeBg))
        .overflow_hidden()
        .children(language.map(|language| {
            view().px(px(10.0)).pt(px(6.0)).child(
                text(language)
                    .text_color(color(Token::Ink3))
                    .font_family(FONT_MONO)
                    .text_size(px(label)),
            )
        }))
        .child(
            scroll().horizontal().child(
                view().flex_shrink_0().px(px(10.0)).py(px(8.0)).child(
                    body.select_text()
                        .flex_shrink_0()
                        .font_family(FONT_MONO)
                        .text_size(px(11.5))
                        .line_height(px(17.0))
                        .text_color(color(Token::CodeInk)),
                ),
            ),
        )
        .into_element()
}

/// `code` in its language's syntax roles, each a span in its role's ink: the code's own text,
/// so a selection copies it unchanged.
fn highlighted(language: Option<&str>, code: &str) -> Text {
    let Some(spans) = syntax::spans(language, code) else {
        return text(code.to_owned());
    };
    let mut pieces = Vec::with_capacity(spans.len() * 2 + 1);
    let mut at = 0;
    for (range, role) in spans {
        if range.start > at {
            pieces.push(text(code[at..range.start].to_owned()).into_element());
        }
        pieces.push(
            text(code[range.clone()].to_owned())
                .text_color(color(role_token(role)))
                .when(role == Role::Comment, |comment| comment.italic())
                .into_element(),
        );
        at = range.end;
    }
    if at < code.len() {
        pieces.push(text(code[at..].to_owned()).into_element());
    }
    text("").children(pieces)
}

fn role_token(role: Role) -> Token {
    match role {
        Role::Comment => Token::SynComment,
        Role::Keyword => Token::SynKeyword,
        Role::Function => Token::SynFunction,
        Role::Variable => Token::SynVariable,
        Role::String => Token::SynString,
        Role::Number => Token::SynNumber,
        Role::Type => Token::SynType,
        Role::Operator => Token::SynOperator,
        Role::Punctuation => Token::SynPunctuation,
        Role::Inserted => Token::DiffAddInk,
        Role::Deleted => Token::DiffDelInk,
    }
}

/// `markdown` laid out; while `streaming`, syntax its end leaves open reads as closed. Text
/// and HTML-looking words stay literal, as the terminal shows them: no formulas, no markup.
pub(crate) fn markdown(app: AppState, markdown: &str, streaming: bool) -> AnyElement {
    cited(app, markdown, streaming, true, false)
}

/// A chat message's words: each table is the app's grid, its prose columns wrapping, where the
/// width this message really has holds it comfortably, and records otherwise (and before it is first laid out), as
/// [`chat_markdown_streaming`]'s are. A terminal's are records at every width.
pub(crate) fn chat_markdown(
    app: AppState,
    markdown: &str,
    streaming: bool,
    cap: Option<f32>,
) -> AnyElement {
    let markdown = markdown.to_owned();
    chat_markdown_streaming(
        app,
        computed(move || markdown.clone()),
        computed(move || streaming),
        cap,
    )
}

/// `markdown` laid out, every image as its alt text: for stored words someone else wrote (a
/// reviewer's note), which must not make the device fetch a URL just by being shown.
pub(crate) fn markdown_without_images(app: AppState, markdown: &str) -> AnyElement {
    cited(app, markdown, false, false, false)
}

/// A guide's Markdown (`model::help`): every image as its alt text and nothing looked up, no
/// citation or file mention, since a guide names no workspace and reads with no connection.
pub(crate) fn guide_markdown(app: AppState, markdown: &str) -> AnyElement {
    let marking = app
        .reading
        .with_untracked(|choice| Marking::new(choice.cues, &choice.phrases));
    let shape = Shape {
        streaming: false,
        images: false,
        diagrams: false,
        guide: true,
    };
    laid_out(app, markdown, shape, &[], &marking, None)
}

/// A saved artifact's Markdown: laid out as `markdown` is, with each Mermaid fence drawn as
/// its diagram where the form can draw one and read as its source otherwise, and every other
/// fence as the app's code block a chat message draws, in its language's syntax roles.
pub(crate) fn artifact_markdown(app: AppState, markdown: &str) -> AnyElement {
    cited(app, markdown, false, true, true)
}

/// Laid out with every citation that resolves as a link to what it cites and this device's
/// reading marks, drawn again when a citation starts or stops resolving or the marks change.
fn cited(
    app: AppState,
    markdown: &str,
    streaming: bool,
    images: bool,
    diagrams: bool,
) -> AnyElement {
    let origin = mentions::scope();
    let cites = cite::cites(markdown);
    if !cites.is_empty() {
        keep_cited(app, &cites);
    }
    let open = computed(move || {
        if cites.is_empty() {
            Vec::new()
        } else {
            app.feed.with(|feed| cite::opening(feed, &cites))
        }
    });
    let marking = marking(app);
    let markdown = markdown.to_owned();
    dynamic(move || {
        let open = open.get();
        let marking = marking.get();
        untracked(|| {
            let shape = Shape {
                streaming,
                images,
                diagrams,
                guide: false,
            };
            laid_out(app, &markdown, shape, &open, &marking, origin)
        })
    })
    .into_element()
}

/// What this device marks in prose, followed as its reading choices change.
fn marking(app: AppState) -> Memo<Marking> {
    computed(move || {
        app.reading
            .with(|choice| Marking::new(choice.cues, &choice.phrases))
    })
}

/// How a Markdown view lays its words out.
#[derive(Clone, Copy)]
struct Shape {
    /// Syntax the end leaves open reads as closed, and the last block stays unmarked.
    streaming: bool,
    /// Images are drawn rather than their alt text.
    images: bool,
    /// Mermaid fences are drawn as diagrams and a desktop's tables as the app's grid.
    diagrams: bool,
    /// Product guides open embedded guide links instead of project files or citations.
    guide: bool,
}

/// Chat words still being written, in a view that stays while they grow: the text view keeps
/// the blocks a beat leaves as they were and lays out only the one being written, where
/// drawing the words again would make every block anew on each beat. A citation is linked
/// once it resolves, and its details are kept loaded for as long as the words name it. A
/// Mermaid fence is drawn as its diagram once its closing fence arrives (its source shows
/// until then), so a finished diagram stays put while later words stream in, and the same
/// words read back later draw the same diagram. `cap` is the paragraphs' measure: a table may
/// reach past it to the message's width and the room its transcript leaves beside it.
pub(crate) fn chat_markdown_streaming(
    app: AppState,
    markdown: Memo<String>,
    streaming: Memo<bool>,
    cap: Option<f32>,
) -> AnyElement {
    let origin = mentions::scope();
    let linking = origin.is_some();
    let cites = computed(move || markdown.with(|markdown| cite::cites(markdown)));
    let open = computed(move || {
        cites.with(|cites| {
            if cites.is_empty() {
                Vec::new()
            } else {
                app.feed.with(|feed| cite::opening(feed, cites))
            }
        })
    });
    let kept = dynamic(move || {
        let cites = cites.get();
        if !cites.is_empty() {
            untracked(|| keep_cited(app, &cites));
        }
        None::<AnyElement>
    });
    let parsed = computed(move || markdown.with(|source| parse(source, streaming.get())));
    let marking = marking(app);
    // Which blocks a beat has settled, on the parse before links: a probe parse per beat.
    let settled = computed(move || {
        streaming.get().then(|| {
            markdown.with(|source| parsed.with(|document| marks::settled(source, document)))
        })
    });
    let terminal = app.form == Form::Terminal;
    let minimums = computed(move || {
        if terminal {
            Vec::new()
        } else {
            parsed.with(tables::minimums)
        }
    });
    // Resizing does not reparse Markdown or replace unchanged blocks. Update the document only
    // when a table changes presentation, the words change, or a link resolves.
    let measure = Measure::new(cap);
    let plan = computed(move || minimums.with(|widths| measure.plan(widths)));
    let reach = computed(move || measure.reach());
    let lifted = Lifted::default();
    let drawn = lifted.clone();
    let words = shown(
        app,
        text_view().document(move || {
            let mut document = parsed.get();
            open.with(|open| {
                if !open.is_empty() {
                    link_blocks(&mut document.blocks, open);
                }
            });
            if linking {
                mentions::link_document(&mut document);
            }
            settled.with(|settled| {
                marking.with(|marking| marks::apply(&mut document, marking, settled.as_deref()));
            });
            diagram_nodes(&mut document.blocks);
            for note in &mut document.footnotes {
                diagram_nodes(&mut note.children);
            }
            if streaming.get()
                && let Some(open) =
                    markdown.with(|source| fence::open_at_end(source, |text| parse(text, false)))
            {
                fence::reopen(&mut document, &open, DIAGRAM);
            }
            tables::apply(&mut document, &plan.get());
            // The tables kept as grids are the app's, their prose columns wrapping.
            if !terminal {
                *drawn.borrow_mut() = grid::lift(&mut document, true);
            }
            document
        }),
        Some((lifted, Some(reach))),
        origin,
        false,
    );
    // Paragraphs keep their measure; a table may reach past it (`grid::table`).
    let words = match cap {
        Some(cap) => view()
            .min_w(px(0.0))
            .max_w(px(cap))
            .child(words)
            .into_element(),
        None => words,
    };
    view()
        .min_w(px(0.0))
        .when(!terminal, |wrapper| measure.track(wrapper))
        .child(kept)
        .child(words)
        .into_element()
}

fn laid_out(
    app: AppState,
    markdown: &str,
    shape: Shape,
    open: &[String],
    marking: &Marking,
    origin: Option<Memo<Option<Origin>>>,
) -> AnyElement {
    let mut document = document(markdown, shape.streaming, open);
    if origin.is_some() {
        mentions::link_document(&mut document);
    }
    // Marks read the tables' own cells, before a narrow form makes them records, and an image
    // as one opaque character, before a note shows it as its alt text.
    let settled = shape
        .streaming
        .then(|| marks::settled(markdown, &parse(markdown, true)));
    marks::apply(&mut document, marking, settled.as_deref());
    if !shape.images {
        without_images(&mut document);
        // Link the alt text's citations and mentions; linked words and marks stay as they are.
        if !open.is_empty() {
            link_blocks(&mut document.blocks, open);
        }
        if origin.is_some() {
            mentions::link_document(&mut document);
        }
    }
    as_records(app, &mut document);
    if !shape.diagrams {
        return shown(
            app,
            text_view().document(document),
            None,
            origin,
            shape.guide,
        );
    }
    diagram_nodes(&mut document.blocks);
    for note in &mut document.footnotes {
        diagram_nodes(&mut note.children);
    }
    // A phone's tables are records by now; a terminal keeps the text view's box-drawn table.
    let tables = if app.form == Form::Desktop {
        grid::lift(&mut document, false)
    } else {
        Rc::from([])
    };
    let tables = Rc::new(RefCell::new(tables));
    shown(
        app,
        text_view().document(document),
        Some((tables, None)),
        origin,
        false,
    )
}

/// `markdown` as the parser reads it, its open ends closed while `streaming`.
fn parse(markdown: &str, streaming: bool) -> Document {
    let options = MarkdownOptions {
        math: false,
        html: false,
        alerts: false,
        streaming,
        ..MarkdownOptions::default()
    };
    // Soft line breaks stay line breaks until `marks::apply` has read them as barriers.
    Parser::new()
        .options(options)
        .plugin(marks::SoftBreaks)
        .markdown(markdown)
}

/// `markdown` read as the app shows it, the citations among `open` as links.
fn document(markdown: &str, streaming: bool, open: &[String]) -> Document {
    let mut document = parse(markdown, streaming);
    if !open.is_empty() {
        link_blocks(&mut document.blocks, open);
    }
    document
}

/// `document`'s tables as records where they would not fit: on a phone, and in a narrow
/// terminal.
fn as_records(app: AppState, document: &mut Document) {
    if app.form == Form::Phone
        || (app.form == Form::Terminal && term::page_columns(app) < TABLE_CELLS)
    {
        document.blocks = records(std::mem::take(&mut document.blocks));
        for note in &mut document.footnotes {
            note.children = records(std::mem::take(&mut note.children));
        }
    }
}

/// The name of the node a Mermaid fence becomes in an artifact's or a chat message's document.
const DIAGRAM: &str = "corral-mermaid";

/// Every Mermaid fence among `blocks`, at any depth, as a [`DIAGRAM`] node holding its source,
/// so the app draws it while every other fence stays the app's code block.
pub(crate) fn diagram_nodes(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::CodeBlock(code) if mermaid::is_mermaid(code.language.as_deref()) => {
                *block = Block::Custom(
                    CustomNode::new(DIAGRAM)
                        .with_text(std::mem::take(&mut code.code))
                        .with_attribute("language", code.language.clone().unwrap_or_default()),
                );
            }
            Block::Blockquote { children, .. } | Block::Details { children, .. } => {
                diagram_nodes(children);
            }
            Block::List { items, .. } => {
                for item in items {
                    diagram_nodes(&mut item.children);
                }
            }
            _ => {}
        }
    }
}

/// A [`DIAGRAM`] node drawn as its diagram (or its source where it cannot be), any other custom
/// node as its text in a code block.
fn diagram_or_code(
    app: AppState,
    node: &CustomNode,
    opened: &super::mermaid::Opened,
) -> AnyElement {
    let language = node
        .attributes
        .get("language")
        .map(String::as_str)
        .filter(|language| !language.is_empty());
    if node.name == DIAGRAM {
        super::mermaid::block(app, &node.text, language, opened)
    } else {
        plain_code(app, language, &node.text)
    }
}

/// A text view of the app's: its words select and copy with the platform's own gestures and
/// commands (a drag selects without following a link; a press on one still opens it), its
/// links open what they cite, its code blocks are the app's in their syntax roles (for an
/// artifact, with its lifted `tables`, each lifted table is the app's grid), a Mermaid fence is
/// its diagram, and its reading marks are painted by the `marks::Painter` its styles provide.
fn shown(
    app: AppState,
    words: TextViewElement,
    artifact: Option<(Lifted, Option<Memo<Reach>>)>,
    origin: Option<Memo<Option<Origin>>>,
    guide: bool,
) -> AnyElement {
    install_link_selection_tracking();
    // A reader that gave no type of its own takes the app's, so Quiet and Colorful reach it,
    // and every Markdown view paints its reading marks.
    if use_context::<TextViewParts>().is_none() {
        provide_styles(app);
    }
    provide_context(MarkdownPlugins::new().with(marks::Painter {
        terminal: app.form == Form::Terminal,
    }));
    // In a transcript's item, the choice outlives the item's view (`kept`).
    let opened = super::kept::opened("mermaid").unwrap_or_default();
    let also = opened.clone();
    let pressed = origin;
    let words = words
        .selectable(true)
        .on_link_press(move |press: &TextViewLinkPressEvent| {
            if link_press_is_selection() {
                return;
            }
            if guide {
                if let Some(id) = crate::model::help::link_target(&press.url) {
                    app.open_guide(id);
                } else {
                    activate_link(
                        &press.url,
                        |_| {},
                        |url| {
                            drop(nsh_core::element::open_url(url.to_owned()));
                        },
                    );
                }
                return;
            }
            // The app's own file links open the file over this page, not a browser tab.
            if let Some(link) = crate::model::files::link(&press.url)
                && link.opens_here(app.page_origin().as_deref())
            {
                app.open_file(link.target);
                return;
            }
            // A file the text mentions opens where the text was written against; a mention is
            // linked only where the text names that origin.
            if press.url.starts_with(mention::SCHEME) {
                let origin = pressed.and_then(|origin| untracked(|| origin.get()));
                match (origin, Mention::from_url(&press.url)) {
                    (Some(origin), Some(found)) => app.open_file(origin.target(&found)),
                    _ => app.toast("This text names no project to open the file in"),
                }
                return;
            }
            activate_link(
                &press.url,
                |spelled| app.open_cite(spelled),
                |url| {
                    drop(nsh_core::element::open_url(url.to_owned()));
                },
            );
        });
    let rendered = if let Some((tables, reach)) = artifact {
        words
            .render_code_block(move |code: &CodeBlock| code_block(app, code))
            .render_custom(move |node: &CustomNode| {
                let tables = tables.borrow().clone();
                if node.name == grid::TABLE
                    && let Some(table) = grid::table(&tables, node, reach, |document, classes| {
                        grid::cell(app, document, classes, origin)
                    })
                {
                    return table;
                }
                diagram_or_code(app, node, &opened)
            })
            .into_element()
    } else {
        words
            .render_code_block(move |code: &CodeBlock| code_block(app, code))
            .render_custom(move |node: &CustomNode| diagram_or_code(app, node, &also))
            .into_element()
    };
    if app.form == Form::Terminal {
        crate::ui::composer::terminal_selectable(app, view().selectable(true))
            .child(rendered)
            .into_element()
    } else {
        rendered
    }
}

#[cfg(test)]
#[path = "markdown_tests.rs"]
mod tests;
