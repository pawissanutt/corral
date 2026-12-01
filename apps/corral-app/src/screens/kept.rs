//! What the owner opened inside a transcript's items (a diagram's source, an image at full
//! size), kept by each item's stable identity for as long as the reader showing it lives. Rows
//! far from the reader are unmounted and drawn again, and older history can renumber them; the
//! choices come back with the item they were made in. Items keep theirs apart, as when each
//! item's view held its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use nsh_core::prelude::*;

use super::mermaid::Opened;

/// Every item's choices of one reader, by the item's identity and what they are about.
#[derive(Clone, Default)]
pub(crate) struct Kept(Rc<RefCell<HashMap<(String, &'static str), Opened>>>);

/// The transcript item being drawn: its scope, its message's anchor and its item key, which
/// stay the same when rows are added above it.
#[derive(Clone)]
pub(crate) struct Item(pub(crate) String);

/// The choices about `what` (`"mermaid"`, `"image"`) of the item being drawn, kept across its
/// remounts; none outside a reader's keyed items, which then hold their own.
pub(crate) fn opened(what: &'static str) -> Option<Opened> {
    let kept = use_context::<Kept>()?;
    let Item(item) = use_context::<Item>()?;
    Some(kept.0.borrow_mut().entry((item, what)).or_default().clone())
}
