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

/// Every item's choices of one reader, by the item and what they are about.
#[derive(Clone, Default)]
pub(crate) struct Kept(Rc<RefCell<HashMap<(Item, &'static str), Opened>>>);

impl Kept {
    /// The reader shows another transcript: as before rows were retired, what was opened in
    /// the last one is not opened again.
    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// The transcript item being drawn, by what does not change when rows or items arrive above
/// or below it: its scope, its message's anchor and that anchor's occurrence among the rows,
/// then its recorded key, else what it shows (`content`, a hash) and its occurrence among the
/// message's items showing the same.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Item {
    pub(crate) scope: String,
    pub(crate) anchor: String,
    pub(crate) row: usize,
    pub(crate) key: Option<String>,
    pub(crate) content: u64,
    pub(crate) count: usize,
}

/// The item a transcript row draws, as it is now: a row kept for an item index can come to
/// draw another item when items arrive before it, and its views are made again then.
#[derive(Clone, Copy)]
pub(crate) struct Placed(pub(crate) Memo<Item>);

/// The choices about `what` (`"mermaid"`, `"image"`) of the item being drawn, kept across its
/// remounts; none outside a reader's items, which then hold their own. An item's entry goes with
/// its view while nothing is opened in it.
pub(crate) fn opened(what: &'static str) -> Option<Opened> {
    let Kept(kept) = use_context::<Kept>()?;
    let item = use_context::<Placed>()?.0.get_untracked();
    let key = (item, what);
    let opened = kept.borrow_mut().entry(key.clone()).or_default().clone();
    cleanup(move || {
        let mut kept = kept.borrow_mut();
        if kept.get(&key).is_some_and(|set| set.borrow().is_empty()) {
            kept.remove(&key);
        }
    });
    Some(opened)
}
