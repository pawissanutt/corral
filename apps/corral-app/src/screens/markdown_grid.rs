//! An artifact's tables on a desktop, laid out to the width they are given rather than to fixed
//! column floors: every column takes a share of the width by how much it holds, a short column
//! keeps its words on one line, a long one wraps, and the table scrolls sideways only when even
//! each column's narrowest is wider than the page. NSH's own grid keeps each column at least
//! half its widest line (up to 30 rem), so a report's table of two prose columns ran past a
//! 700-point column and hid its last column behind a scroll.
//!
//! Each table is lifted out of the document as a custom node ([`lift`]) and drawn by the
//! artifact's text view as [`table`]; its cells are text views of their own, so emphasis, code,
//! links and citations read as the artifact wrote them.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use nsh_base::text_view::{
    Block, ColumnAlign, CustomNode, Document, Inline, Table, TextViewClasses, text_view,
};
use nsh_core::{geometry::REM_SIZE, prelude::*};

use super::tables::{DETAILS_INSET, LIST_INSET, QUOTE_INSET, Reach, note_inset};
use crate::state::AppState;
use crate::ui::tokens::{Token, color};

/// The name of the node a table becomes in an artifact's document.
pub(super) const TABLE: &str = "corral-table";
/// The attribute holding the table's place among the lifted tables.
const AT: &str = "at";
/// The attribute holding a digest of the table's content.
const VERSION: &str = "v";
/// The attribute marking a chat message's table, whose long columns keep [`COMFORT`] ems; it
/// holds what the quotes, lists and notes around the table take of the message's width.
const CHAT: &str = "chat";
/// The widest a chat message's table grows to hold its lines whole, in points.
const TABLE_MOST: f32 = 1200.0;
/// A cell's padding on each side, and the room it takes of a column, in rem.
const PAD_X: f32 = 12.0;
const PADDING: f32 = 2.0 * PAD_X / 16.0;
/// A column whose widest line is at most this many ems keeps it on one line.
const SHORT: f32 = 14.0;
/// The narrowest a long column's word is kept whole for, and the most it asks of the width.
const WORD_LEAST: f32 = 4.0;
const WORD_MOST: f32 = 10.0;
/// The most share of the spare width one column asks for, in ems of its widest line.
const SHARE_MOST: f32 = 60.0;
/// The narrowest a long column reads comfortably at in a chat message's grid, in ems: about
/// four words a line at the chat's type.
const COMFORT: f32 = 11.0;

/// The tables of `document` (in its blocks, quotes, lists, disclosures and footnotes) lifted
/// out, each in its place a [`TABLE`] node naming its index in what is returned. A `chat`
/// message's nodes are marked [`CHAT`], so their long columns keep [`COMFORT`] ems.
pub(super) fn lift(document: &mut Document, chat: bool) -> Rc<[Table]> {
    let mut tables = Vec::new();
    let chat = chat.then_some(0.0);
    lift_blocks(&mut document.blocks, &mut tables, chat);
    for note in &mut document.footnotes {
        let inset = chat.map(|_| note_inset(note.index));
        lift_blocks(&mut note.children, &mut tables, inset);
    }
    tables.into()
}

/// `chat` is what the blocks around these take of a chat message's width; `None` elsewhere.
fn lift_blocks(blocks: &mut [Block], tables: &mut Vec<Table>, chat: Option<f32>) {
    let within = |inset: f32| chat.map(|outer| outer + inset);
    for block in blocks {
        match block {
            Block::Table(table) => {
                let at = tables.len();
                // The table's content in the node, so a text view that keeps unchanged blocks
                // draws a table again when a streamed row or a resolved link changes it.
                let mut hash = DefaultHasher::new();
                format!("{table:?}").hash(&mut hash);
                tables.push(std::mem::take(table));
                let mut node = CustomNode::new(TABLE)
                    .with_attribute(AT, at.to_string())
                    .with_attribute(VERSION, format!("{:x}", hash.finish()));
                if let Some(inset) = chat {
                    node = node.with_attribute(CHAT, inset.to_string());
                }
                *block = Block::Custom(node);
            }
            Block::Blockquote { children, .. } => {
                lift_blocks(children, tables, within(QUOTE_INSET));
            }
            Block::Details { children, .. } => {
                lift_blocks(children, tables, within(DETAILS_INSET));
            }
            Block::List { items, .. } => {
                for item in items {
                    lift_blocks(&mut item.children, tables, within(LIST_INSET));
                }
            }
            _ => {}
        }
    }
}

/// The table `node` names among `tables`: a grid as wide as the page, its columns sized by
/// [`tracks`], the header on a quiet fill, every cell ruled; `cell` draws a cell's words. A
/// chat message's table, given its `reach`, is at least as wide as its paragraphs and grows to
/// hold its lines whole, up to [`TABLE_MOST`] and the room beside the message.
pub(super) fn table(
    tables: &[Table],
    node: &CustomNode,
    reach: Option<Memo<Reach>>,
    cell: impl Fn(Document, TextViewClasses) -> AnyElement,
) -> Option<AnyElement> {
    let table = tables.get(node.attributes.get(AT)?.parse::<usize>().ok()?)?;
    let columns = table.columns();
    if columns == 0 {
        return None;
    }
    let (tracks, least) = tracks(table, node.attributes.contains_key(CHAT));
    let mut grid = Vec::with_capacity((columns + 1) * (table.rows.len() + 1));
    for (r, cells) in std::iter::once(&table.head).chain(&table.rows).enumerate() {
        let head = r == 0;
        let line = i16::try_from(r + 1).unwrap_or(i16::MAX);
        // Behind its cells, so the header's fill spans the row.
        grid.push(
            view()
                .row_start(line)
                .col_span_full()
                .when(head, |row| row.bg(color(Token::Surface2)))
                .into_element(),
        );
        let mut col = 0;
        let mut placed = Vec::with_capacity(columns);
        for each in cells {
            if col >= columns {
                break;
            }
            let span = each.span().max(1).min(columns - col);
            placed.push((col, span, each.content.clone()));
            col += span;
        }
        placed.extend((col..columns).map(|c| (c, 1, Vec::new())));
        for (c, span, content) in placed {
            // The paragraph's own alignment, so every wrapped line keeps it; the cell's
            // alignment places an image-only cell's picture, which is no paragraph of text.
            let align = table.align.get(c).copied().unwrap_or_default();
            let (text_align, place) = match align {
                ColumnAlign::Center => (Some("text-center"), view().items_center()),
                ColumnAlign::Right => (Some("text-right"), view().items_end()),
                ColumnAlign::Left => (Some("text-left"), view().items_start()),
                ColumnAlign::None => (None, view()),
            };
            // The header's weight is a style, not emphasis around its words, so an
            // image-only header stays a picture sized to its column.
            let paragraph = [head.then_some("font-semibold"), text_align]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            let classes = TextViewClasses {
                paragraph: (!paragraph.is_empty()).then(|| paragraph.into()),
                ..TextViewClasses::default()
            };
            let words = cell(Document::new(vec![Block::paragraph(content)]), classes);
            let place = place.flex_col().min_w(px(0.0));
            grid.push(
                place
                    .row_start(line)
                    .col_start(i16::try_from(c + 1).unwrap_or(i16::MAX))
                    .col_end(i16::try_from(c + 1 + span).unwrap_or(i16::MAX))
                    .py(px(8.0))
                    .px(px(PAD_X))
                    .border_r_1()
                    .border_b_1()
                    .border_color(color(Token::Rule))
                    .child(words)
                    .into_element(),
            );
        }
    }
    let grid = view()
        .grid()
        .grid_template_columns(SharedString::from(tracks))
        .w_full()
        .min_w(px((least * REM_SIZE.0).ceil() + 1.0))
        .border_t_1()
        .border_l_1()
        .border_color(color(Token::Rule))
        .children(grid);
    let grid = scroll().horizontal().w_full().child(grid);
    let inset = node
        .attributes
        .get(CHAT)
        .and_then(|inset| inset.parse::<f32>().ok());
    Some(match (reach, inset) {
        // Wider than the paragraphs' measure, the table reaches past their right edge.
        (Some(reach), Some(inset)) => {
            let (natural, least) = (natural(table), comfortable(table));
            view()
                .flex_shrink_0()
                .w(move || px(chat_width(natural, least, inset, reach.get())))
                .child(grid)
                .into_element()
        }
        _ => grid.into_element(),
    })
}

/// A chat table's width at `inset` within `reach`: at least the paragraphs' width and the
/// grid's comfortable `least` (which chose the grid), growing to hold its `natural` lines up
/// to [`TABLE_MOST`], and never past the room beside the message.
fn chat_width(natural: f32, least: f32, inset: f32, reach: Reach) -> f32 {
    let room = (reach.room - inset).max(0.0);
    natural
        .min(TABLE_MOST)
        .max(least)
        .max(reach.inner - inset)
        .min(room)
}

/// The width in points that holds every column's widest line whole (a long one at most
/// [`SHARE_MOST`] ems), with its padding and the outer rules.
fn natural(table: &Table) -> f32 {
    let (line, _) = measured(table);
    let rem: f32 = line.iter().map(|line| line.min(SHARE_MOST) + PADDING).sum();
    (rem * REM_SIZE.0).ceil() + 2.0
}

/// The grid's column tracks and the sum of their least widths in rem. A column whose widest
/// line is short is never narrower than that line, so it does not wrap; a longer one may narrow
/// to its longest word (within [`WORD_LEAST`] to [`WORD_MOST`]). Past their least, the columns
/// share the width by the length of their widest lines, so prose columns take most of it.
/// In a chat message (`chat`), a long column's least is [`COMFORT`] ems: the floor
/// [`comfortable`] promised when it chose the grid.
fn tracks(table: &Table, chat: bool) -> (String, f32) {
    let (line, word) = measured(table);
    let mut least_sum = 0.0;
    let tracks = line
        .iter()
        .zip(&word)
        .map(|(&line, &word)| {
            let least = if line <= SHORT {
                line
            } else if chat {
                COMFORT
            } else {
                word.clamp(WORD_LEAST, WORD_MOST)
            } + PADDING;
            least_sum += least;
            let share = line.clamp(1.0, SHARE_MOST);
            format!("minmax({least:.2}rem, {share:.2}fr)")
        })
        .collect::<Vec<_>>()
        .join(" ");
    (tracks, least_sum)
}

/// The width in points at which [`table`]'s grid reads comfortably: a short column whole on one
/// line, a longer one at least [`COMFORT`] ems, each with its
/// padding, plus the outer rules: the chat grid's least width, so a grid given this width
/// keeps every column at that measure and never scrolls; a chat message shows its table as
/// records below it.
pub(super) fn comfortable(table: &Table) -> f32 {
    (tracks(table, true).1 * REM_SIZE.0).ceil() + 2.0
}

/// Each column's widest line and widest word, in ems.
fn measured(table: &Table) -> (Vec<f32>, Vec<f32>) {
    let columns = table.columns();
    let mut line = vec![0.0f32; columns];
    let mut word = vec![0.0f32; columns];
    for row in std::iter::once(&table.head).chain(&table.rows) {
        let mut col = 0;
        for cell in row {
            if col >= columns {
                break;
            }
            // A spanning cell's width is shared by its columns; it sets none of them alone.
            if cell.span() <= 1 {
                let text: String = cell.content.iter().map(Inline::plain_text).collect();
                for part in text.lines() {
                    line[col] = line[col].max(ems(part));
                    for each in part.split_whitespace() {
                        word[col] = word[col].max(ems(each));
                    }
                }
            }
            col += cell.span().max(1);
        }
    }
    (line, word)
}

/// The ems of `text` as NSH estimates them: wide characters an em, spaces 0.3, the rest 0.6.
fn ems(text: &str) -> f32 {
    text.chars()
        .map(|c| match c as u32 {
            0x20 => 0.3,
            0x1100..=0x115f
            | 0x2e80..=0xa4cf
            | 0xac00..=0xd7a3
            | 0xf900..=0xfaff
            | 0xfe30..=0xfe4f
            | 0xff00..=0xff60
            | 0xffe0..=0xffe6
            | 0x1f300..=0x1faff
            | 0x20000..=0x3fffd => 1.0,
            _ => 0.6,
        })
        .sum()
}

/// A cell's words as an artifact's text view draws them, its paragraph styled by `classes`.
pub(super) fn cell(
    app: AppState,
    document: Document,
    classes: TextViewClasses,
    origin: Option<Memo<Option<crate::model::files::mention::Origin>>>,
) -> AnyElement {
    super::shown(
        app,
        text_view().document(document).classes(classes),
        None,
        origin,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_base::text_view::Parser;

    /// A report's table of a short label column and two prose columns must fit a narrow page:
    /// NSH's own floors (half the widest line, up to 30 rem) asked more than 60 rem of it.
    #[test]
    fn prose_columns_narrow_to_their_words_and_a_short_column_stays_whole() {
        let long = "a material feasible check should be made now if blocked report what cannot be verified";
        let document = Parser::new().markdown(&format!(
            "| Item | Result | Evidence |\n| --- | --- | --- |\n| 1. Routing | {long} | {long} |\n"
        ));
        let Some(Block::Table(table)) = document.blocks.first() else {
            panic!("a table");
        };
        let (tracks, least) = tracks(table, false);
        assert!(least < 30.0, "{least}: {tracks}");
        let first = tracks.split(" minmax").next().unwrap_or_default();
        let one_line = ems("1. Routing") + PADDING;
        assert!(
            first.starts_with(&format!("minmax({one_line:.2}rem")),
            "{tracks}"
        );
    }

    /// T-2256 review: seven prose columns need 1402 pt; in a pane that holds them the grid is
    /// chosen, so its width must not stop at the 1200 pt growth cap and scroll.
    #[test]
    fn a_chat_grid_is_never_narrower_than_the_minimum_that_chose_it() {
        let row = |cell: &str| format!("|{}\n", format!(" {cell} |").repeat(7));
        let long = "a column of prose that wraps over several lines";
        let document = Parser::new().markdown(&format!(
            "{}|{}\n{}",
            row("Heading"),
            " --- |".repeat(7),
            row(long)
        ));
        let Some(Block::Table(table)) = document.blocks.first() else {
            panic!("a table");
        };
        let least = comfortable(table);
        assert!(least > TABLE_MOST, "{least}");
        let reach = Reach {
            inner: 700.0,
            room: 1500.0,
        };
        let width = chat_width(natural(table), least, 0.0, reach);
        assert!(width >= least && width <= reach.room, "{width} for {least}");
    }

    #[test]
    fn every_table_is_lifted_and_named_in_order_even_inside_a_list() {
        let mut document = Parser::new()
            .markdown("| a | b |\n| - | - |\n| 1 | 2 |\n\n- item\n\n  | c |\n  | - |\n  | 3 |\n");
        let tables = lift(&mut document, false);
        assert_eq!(tables.len(), 2);
        let named = |block: &Block| match block {
            Block::Custom(node) if node.name == TABLE => node.attributes.get(AT).cloned(),
            _ => None,
        };
        assert_eq!(named(&document.blocks[0]).as_deref(), Some("0"));
        let Some(Block::List { items, .. }) = document.blocks.get(1) else {
            panic!("a list after the table: {:?}", document.blocks);
        };
        let nested = items[0].children.iter().find_map(named);
        assert_eq!(nested.as_deref(), Some("1"));
    }
}
