//! Which message rows of a transcript are drawn: those the reader is within a view of, and those
//! the keyboard can reach next. A row further away is an empty view of the height it was last
//! laid out at, so it is neither mounted nor measured (expanding, folding or a new width) while
//! the scroll content keeps its length.
//!
//! Tab and Shift+Tab only reach views that exist, so the rows between the focus and the nearest
//! row on either side that surely holds a stop stay drawn, as do the rows from each end of the
//! transcript to its first and last such row, where the focus comes in from around it: the
//! keyboard reaches the same controls in the same order as with every row drawn.

use std::cell::Cell;
use std::collections::HashSet;
use std::hash::Hash;

use nsh_core::prelude::*;

use super::{Reader, anchors};

/// The row the keyboard focus is in, and the rows Tab and Shift+Tab can reach from it.
pub(super) struct Keyboard<K: 'static> {
    focused: Signal<Option<K>>,
    kept: Memo<HashSet<K>>,
}

impl<K: 'static> Clone for Keyboard<K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<K: 'static> Copy for Keyboard<K> {}

impl<K: Clone + Eq + Hash + 'static> Keyboard<K> {
    /// Over `rows`: each row's key and whether it surely holds a stop of the focus.
    pub(super) fn new(rows: impl Fn() -> Vec<(K, bool)> + 'static) -> Self {
        let focused = signal(None::<K>);
        let kept = computed(move || {
            let at = focused.get();
            reachable(&rows(), at.as_ref())
        });
        Self { focused, kept }
    }

    /// Watches the focus leaving `transcript`: no row of it has the focus then.
    pub(super) fn leaves(self, transcript: ElementRef) {
        transcript.on_focus_out(move || self.focused.set(None));
    }
}

/// The rows the keyboard can reach next with the focus in row `focused`, given each row's key and
/// whether it surely holds a stop: from the nearest such row before it to the nearest after it,
/// and from each end to the first and last such row. With none, every row.
pub(super) fn reachable<K: Clone + Eq + Hash>(
    rows: &[(K, bool)],
    focused: Option<&K>,
) -> HashSet<K> {
    let Some(end) = rows.len().checked_sub(1) else {
        return HashSet::new();
    };
    let stop = |i: &usize| rows[*i].1;
    let first = (0..=end).find(stop).unwrap_or(end);
    let last = (0..=end).rev().find(stop).unwrap_or(0);
    let mut kept: Vec<std::ops::RangeInclusive<usize>> = vec![0..=first, last..=end];
    if let Some(at) = focused.and_then(|key| rows.iter().position(|(k, _)| k == key)) {
        let before = (0..at).rev().find(stop).unwrap_or(0);
        let after = (at + 1..=end).find(stop).unwrap_or(end);
        kept.push(before..=after);
    }
    kept.into_iter()
        .flatten()
        .map(|i| rows[i].0.clone())
        .collect()
}

/// Message `anchor`'s row (`key` among the rows), placed among the transcript's rows by its anchor
/// so the reading position can hold on to it, and drawn while the reader is within a view of it
/// or the keyboard can reach it next. Whether it is near is read from this row's own place, as
/// laid out now: a fold or a new width that moves it into view mounts it without a scroll. It
/// keeps its key, so it is mounted again as the reader nears it, with its disclosures as they are
/// then.
pub(super) fn windowed<K: Clone + Eq + Hash + 'static>(
    reader: &Reader,
    scope: &str,
    anchor: &str,
    key: K,
    keyboard: Keyboard<K>,
    row: impl Fn(String) -> AnyElement + 'static,
) -> AnyElement {
    let (reader, scope, anchor) = (reader.clone(), scope.to_owned(), anchor.to_owned());
    let token = anchors::token();
    {
        let (scope, anchor) = (scope.clone(), anchor.clone());
        cleanup(move || anchors::forget(&scope, &anchor, token));
    }
    // Top in the transcript and height, as this row was last laid out.
    let place = signal(None::<(f32, f32)>);
    let reached = {
        let key = key.clone();
        computed(move || keyboard.kept.with(|kept| kept.contains(&key)))
    };
    let near = {
        let (reader, scope, anchor) = (reader.clone(), scope.clone(), anchor.clone());
        let drawn = Cell::new(true);
        computed(move || {
            let extent = place
                .get()
                .map(|(top, height)| (anchors::prefix(&scope) + top, height));
            let near = reached.get() || reader.near(&anchor, extent, drawn.get());
            drawn.set(near);
            near
        })
    };
    let drawn = {
        let scope = scope.clone();
        dynamic(move || {
            if near.get() {
                return untracked(|| row(scope.clone()));
            }
            let height = place.get_untracked().map_or(0.0, |(_, height)| height);
            view().min_w(px(0.0)).h(px(height)).into_element()
        })
    };
    // Only the focus coming in moves it: leaving one row for another sets the other, and
    // leaving the transcript clears it (`Keyboard::leaves`), so the row the focus reached is
    // never retired between the two.
    let holder = element_ref();
    holder.on_focus_in(move || {
        if keyboard
            .focused
            .with_untracked(|at| at.as_ref() != Some(&key))
        {
            keyboard.focused.set(Some(key.clone()));
        }
    });
    view()
        .min_w(px(0.0))
        .element_ref(&holder)
        .on_layout(move |frame: &Bounds<Points>| {
            let (top, height) = (frame.origin.y.0, frame.size.height.0);
            anchors::placed(&scope, &anchor, token, top, height);
            let moved = place.with_untracked(|was| {
                was.is_none_or(|(t, h)| (t - top).abs() > 0.5 || (h - height).abs() > 0.5)
            });
            if moved {
                place.set(Some((top, height)));
            }
        })
        .child(drawn)
        .into_element()
}
