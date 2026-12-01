//! A value with a content revision. Every mutable access takes a fresh revision from one
//! process-wide counter, so equal revisions imply equal contents: a clone keeps its source's
//! revision until either copy is written. Readers that derive a costly view from large feed
//! state (the transcript) compare this number instead of the contents.
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

fn fresh() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub struct Revised<T> {
    value: T,
    revision: u64,
}

impl<T> Revised<T> {
    pub fn new(value: T) -> Self {
        Self {
            value,
            revision: fresh(),
        }
    }

    /// Changes whenever the value may have changed; equal revisions mean equal values.
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

impl<T: Default> Default for Revised<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: PartialEq> PartialEq for Revised<T> {
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision || self.value == other.value
    }
}

impl<T> Deref for Revised<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Revised<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.revision = fresh();
        &mut self.value
    }
}

impl<T> From<T> for Revised<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<'a, T> IntoIterator for &'a Revised<T>
where
    &'a T: IntoIterator,
{
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;
    fn into_iter(self) -> Self::IntoIter {
        (&self.value).into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn every_write_takes_a_fresh_revision_and_a_clone_keeps_it() {
        let mut map = Revised::new(BTreeMap::<u8, u8>::new());
        let first = map.revision();
        let copy = map.clone();
        assert_eq!(copy.revision(), first);
        let _ = map.len();
        assert_eq!(map.revision(), first);
        map.insert(1, 1);
        assert_ne!(map.revision(), first);
        assert_eq!(copy.revision(), first);
    }
}
