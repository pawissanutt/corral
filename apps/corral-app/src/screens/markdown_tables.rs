//! Which of a chat message's tables are laid out as the app's grid and which as records.
//!
//! The width that matters is the one the message really has (not the window's, not the form's):
//! the message's wrapper reports it after layout, with the room a transcript leaves beside its
//! centred column ([`Overhang`]), and each table is judged against both; paragraphs keep their
//! measure while a table may reach that far (T-2256). A table
//! is a grid (the app's, `markdown_grid.rs`, its prose columns wrapping) only where the width
//! holds each column at a comfortable measure, so it never scrolls sideways; anything else, and
//! every table before the first layout, is records: one bullet per row, each field on its own
//! line behind its bold header, wrapping in whatever width there is, so no cell is clipped or
//! reachable only by scrolling (T-2056). Only the layout changes: no cell is edited, so
//! copying, links, emphasis and code in the cells read as the message wrote them. A word wider
//! than its grid column is broken by the text engines (Pango's `WordChar`, the web's
//! `break_split`), as it is in any paragraph.
//!
//! The decisions are a memo of one `bool` per table in document order ([`Measure::plan`]); the
//! document is built again only when one of them flips, never for each pixel of a resize, and
//! the static and the streaming message share this one policy.

use nsh_base::text_view::document::ListItem;
use nsh_base::text_view::{Block, Document, Inline, Table};
use nsh_core::prelude::*;

use super::{record_blocks, record_row};
/// What a list item, a quote and a disclosure take of the message's width, in points.
pub(super) const LIST_INSET: f32 = 24.0;
pub(super) const QUOTE_INSET: f32 = 16.0;
pub(super) const DETAILS_INSET: f32 = 16.0;

/// What footnote `index`'s numbered label takes of the width: NSH places it beside the note
/// in 13 pt type, with a 6 pt gap.
pub(super) fn note_inset(index: u32) -> f32 {
    6.0 + 13.0 * (index.to_string().len() + 1) as f32
}

/// `view` reporting its width to `width`, to the half point.
fn report(view: View, width: Signal<f32>) -> View {
    view.on_layout(move |frame: &Bounds<Points>| {
        let now = frame.size.width.0;
        if (width.get_untracked() - now).abs() >= 0.5 {
            width.set(now);
        }
    })
}

/// The room beside a transcript's centred column (its conversation measure) in the pane that
/// holds it: a chat message's table may reach that far past the column's right edge, where
/// paragraphs keep their measure. Provided by the transcript; 0 where the column fills the pane.
#[derive(Clone, Copy)]
pub(crate) struct Overhang {
    pane: Signal<f32>,
    column: Signal<f32>,
}

impl Overhang {
    pub(crate) fn new() -> Self {
        Self {
            pane: signal(0.0f32),
            column: signal(0.0f32),
        }
    }

    /// The pane, reporting its width.
    pub(crate) fn pane(self, pane: View) -> View {
        report(pane, self.pane)
    }

    /// The column centred in the pane, reporting its width.
    pub(crate) fn column(self, column: View) -> View {
        report(column, self.column)
    }

    fn get(self) -> f32 {
        ((self.pane.get() - self.column.get()) / 2.0)
            .floor()
            .max(0.0)
    }
}

/// Where a chat message's tables may reach, from the message's left edge: `inner`, the
/// paragraph measure within the message's width, and `room`, the message's width with the
/// transcript's [`Overhang`].
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Reach {
    pub(super) inner: f32,
    pub(super) room: f32,
}

/// The width a message really has, as its wrapper last laid out (0 until it has), its
/// paragraphs' measure (`cap`) and the room its transcript leaves beside it.
#[derive(Clone, Copy)]
pub(super) struct Measure {
    width: Signal<f32>,
    cap: f32,
    beside: Option<Overhang>,
}

impl Measure {
    pub(super) fn new(cap: Option<f32>) -> Self {
        Self {
            width: signal(0.0f32),
            cap: cap.unwrap_or(f32::INFINITY),
            beside: use_context::<Overhang>(),
        }
    }

    /// `wrapper` as wide as its parent and reporting that width.
    pub(super) fn track(self, wrapper: View) -> View {
        report(wrapper.w_full(), self.width)
    }

    /// The width a table may take: none before the message is laid out.
    pub(super) fn reach(self) -> Reach {
        let width = self.width.get();
        if width <= 0.0 {
            return Reach {
                inner: 0.0,
                room: 0.0,
            };
        }
        Reach {
            inner: width.min(self.cap),
            room: width + self.beside.map_or(0.0, Overhang::get),
        }
    }

    pub(super) fn plan(self, minimums: &[f32]) -> Vec<bool> {
        let room = self.reach().room;
        minimums.iter().map(|minimum| room >= *minimum).collect()
    }
}

/// Minimum message width for each table, including space a surrounding list, quote or
/// disclosure consumes. Calculate once per document, not once per resize.
pub(super) fn minimums(document: &Document) -> Vec<f32> {
    fn collect(blocks: &[Block], inset: f32, widths: &mut Vec<f32>) {
        for block in blocks {
            match block {
                Block::Table(table) => widths.push(grid_width(table) + inset),
                Block::Blockquote { children, .. } => {
                    collect(children, inset + QUOTE_INSET, widths)
                }
                Block::Details { children, .. } => collect(children, inset + DETAILS_INSET, widths),
                Block::List { items, .. } => {
                    for item in items {
                        collect(&item.children, inset + LIST_INSET, widths);
                    }
                }
                _ => {}
            }
        }
    }
    let mut widths = Vec::new();
    collect(&document.blocks, 0.0, &mut widths);
    for note in &document.footnotes {
        collect(&note.children, note_inset(note.index), &mut widths);
    }
    widths
}

/// `document`'s tables as `plan` says: the grid where it holds `true`, records otherwise.
pub(super) fn apply(document: &mut Document, plan: &[bool]) {
    let mut grid = plan.iter().copied();
    document.blocks = walk(std::mem::take(&mut document.blocks), &mut grid);
    for note in &mut document.footnotes {
        note.children = walk(std::mem::take(&mut note.children), &mut grid);
    }
}

fn walk(blocks: Vec<Block>, grid: &mut impl Iterator<Item = bool>) -> Vec<Block> {
    blocks
        .into_iter()
        .flat_map(|block| match block {
            Block::Table(table) => {
                if grid.next().unwrap_or(false) {
                    vec![Block::Table(table)]
                } else {
                    records(&table)
                }
            }
            Block::Blockquote { children, alert } => vec![Block::Blockquote {
                children: walk(children, grid),
                alert,
            }],
            Block::Details {
                summary,
                children,
                open,
            } => vec![Block::Details {
                summary,
                children: walk(children, grid),
                open,
            }],
            Block::List {
                ordered,
                start,
                loose,
                mut items,
            } => {
                for item in &mut items {
                    let children = std::mem::take(&mut item.children);
                    item.children = walk(children, grid);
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

/// `table` as records, grouped: a bullet for each row, holding the row's fields as the
/// shared records give them (the header in bold before the cell, each field on its own line).
fn records(table: &Table) -> Vec<Block> {
    if table.rows.is_empty() {
        return record_blocks(table);
    }
    let items = table
        .rows
        .iter()
        .map(|row| ListItem::new(record_row(&table.head, row)))
        .collect();
    vec![Block::List {
        ordered: false,
        start: Default::default(),
        loose: true,
        items,
    }]
}

/// The width the app's grid (`markdown_grid.rs`) reads comfortably at, its columns wrapping
/// their prose: NSH's own grid kept a prose column at half its widest line, up to 30 rem, so a
/// three-column comparison asked over 1000 points and never fitted a 700-point reply (T-2256).
fn grid_width(table: &Table) -> f32 {
    if table.head.is_empty() {
        return f32::INFINITY;
    }
    let rows = || std::iter::once(&table.head).chain(&table.rows);
    // An image's alt text does not measure its attachment; a span has no single column.
    if rows()
        .flatten()
        .any(|cell| cell.span() != 1 || cell.content.iter().any(has_image))
    {
        return f32::INFINITY;
    }
    super::grid::comfortable(table)
}

fn has_image(inline: &Inline) -> bool {
    match inline {
        Inline::Image(_) => true,
        Inline::Strong { content }
        | Inline::Emphasis { content }
        | Inline::Strikethrough { content }
        | Inline::Underline { content }
        | Inline::Superscript { content }
        | Inline::Small { content }
        | Inline::Subscript { content }
        | Inline::Highlight { content, .. }
        | Inline::Link { content, .. } => content.iter().any(has_image),
        _ => false,
    }
}
