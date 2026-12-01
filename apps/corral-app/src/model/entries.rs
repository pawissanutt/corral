//! A feed map whose entries carry content revisions, and a recorder of which entries a build
//! reads. Every write takes a fresh revision from one process-wide counter for the entries it
//! may change (the one key, or every key for a bulk write), so equal revisions of a key imply
//! equal contents; an absent key's revision is 0. A clone keeps its revisions until either copy
//! is written. Reads are this type's own methods (it has no `Deref`), and each one notes what it
//! read while [`watch`] records, so a cached build (the transcript) compares the revisions of
//! exactly the entries it read: a write to another session's entries keeps it.
use std::borrow::Borrow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, btree_map};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

fn fresh() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Which feed map an entry belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Map {
    Details,
    Items,
    Live,
}

/// The values of a feed map that records its reads.
pub trait Tracked {
    const MAP: Map;
}

impl Tracked for super::daemon::DetailCache {
    const MAP: Map = Map::Details;
}
impl Tracked for super::session::transcript::ItemFetch {
    const MAP: Map = Map::Items;
}
impl Tracked for super::session::transcript::LiveSession {
    const MAP: Map = Map::Live;
}

/// One read: an entry by key (present or not), or the whole map (`key` none).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Read {
    pub map: Map,
    pub key: Option<String>,
    pub revision: u64,
}

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static READS: RefCell<Option<Vec<Read>>> = const { RefCell::new(None) };
}

fn note_key(map: Map, key: &str, revision: u64) {
    if !ACTIVE.with(Cell::get) {
        return;
    }
    READS.with(|reads| {
        if let Some(reads) = reads.borrow_mut().as_mut() {
            // Replay reads the same entry once per row: skip the copy of an unchanged repeat.
            if reads.last().is_some_and(|last| {
                last.map == map && last.revision == revision && last.key.as_deref() == Some(key)
            }) {
                return;
            }
            reads.push(Read {
                map,
                key: Some(key.to_owned()),
                revision,
            });
        }
    });
}

/// Notes `reads` in the current recording, as a kept build's reads bound whatever includes it.
pub fn renote(reads: &[Read]) {
    if !ACTIVE.with(Cell::get) {
        return;
    }
    READS.with(|current| {
        if let Some(current) = current.borrow_mut().as_mut() {
            current.extend_from_slice(reads);
        }
    });
}

/// `build`'s result and the entries it read, sorted and without repeats. Recordings nest: an
/// inner one's reads are also the outer one's, even when `build` unwinds.
pub fn watch<R>(build: impl FnOnce() -> R) -> (R, Vec<Read>) {
    struct Restore(Option<Vec<Read>>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let inner = READS.with(|reads| reads.replace(self.0.take()));
            ACTIVE.with(|active| active.set(self.1));
            renote(&inner.unwrap_or_default());
        }
    }
    let outer = READS.with(|reads| reads.replace(Some(Vec::new())));
    let restore = Restore(outer, ACTIVE.with(|active| active.replace(true)));
    let value = build();
    let mut reads = READS
        .with(|reads| reads.borrow_mut().as_mut().map(std::mem::take))
        .unwrap_or_default();
    reads.sort();
    reads.dedup();
    drop(restore);
    // An outer recording's too; nothing is copied when there is none.
    renote(&reads);
    (value, reads)
}

/// `read`'s result, its reads not recorded: for a value the cached build's key already holds.
pub fn unrecorded<R>(read: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ACTIVE.with(|active| active.set(self.0));
        }
    }
    let _restore = Restore(ACTIVE.with(|active| active.replace(false)));
    read()
}

#[derive(Debug, Clone)]
pub struct Entries<K, V> {
    map: BTreeMap<K, V>,
    /// Each present key's last write; a key written by a bulk write reads `epoch`.
    revisions: BTreeMap<K, u64>,
    epoch: u64,
    /// The whole map's last write.
    revision: u64,
}

impl<K: Ord, V> Default for Entries<K, V> {
    fn default() -> Self {
        Self {
            map: BTreeMap::new(),
            revisions: BTreeMap::new(),
            epoch: 0,
            revision: fresh(),
        }
    }
}

impl<K: Ord + Clone, V> From<BTreeMap<K, V>> for Entries<K, V> {
    fn from(map: BTreeMap<K, V>) -> Self {
        let epoch = fresh();
        Self {
            map,
            revisions: BTreeMap::new(),
            epoch,
            revision: epoch,
        }
    }
}

impl<K: Ord, V: PartialEq> PartialEq for Entries<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision || self.map == other.map
    }
}

impl<K: Ord + Clone + Borrow<str>, V: Tracked> Entries<K, V> {
    /// The whole map's revision, without noting a read.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The revision of `key`'s entry (0 when absent), without noting a read.
    pub fn revision_of(&self, key: &str) -> u64 {
        if !self.map.contains_key(key) {
            return 0;
        }
        self.revisions
            .get(key)
            .copied()
            .unwrap_or(0)
            .max(self.epoch)
    }

    fn read_key(&self, key: &str) {
        if ACTIVE.with(Cell::get) {
            note_key(V::MAP, key, self.revision_of(key));
        }
    }

    fn read_all(&self) {
        if ACTIVE.with(Cell::get) {
            READS.with(|reads| {
                if let Some(reads) = reads.borrow_mut().as_mut() {
                    reads.push(Read {
                        map: V::MAP,
                        key: None,
                        revision: self.revision,
                    });
                }
            });
        }
    }

    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Ord + AsRef<str> + ?Sized,
    {
        self.read_key(key.as_ref());
        self.map.get(key)
    }

    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + AsRef<str> + ?Sized,
    {
        self.read_key(key.as_ref());
        self.map.contains_key(key)
    }

    pub fn iter(&self) -> btree_map::Iter<'_, K, V> {
        self.read_all();
        self.map.iter()
    }

    pub fn keys(&self) -> btree_map::Keys<'_, K, V> {
        self.read_all();
        self.map.keys()
    }

    pub fn values(&self) -> btree_map::Values<'_, K, V> {
        self.read_all();
        self.map.values()
    }

    pub fn len(&self) -> usize {
        self.read_all();
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.read_all();
        self.map.is_empty()
    }

    fn write(&mut self, key: K) {
        let revision = fresh();
        self.revisions.insert(key, revision);
        self.revision = revision;
    }

    fn write_all(&mut self) {
        self.epoch = fresh();
        self.revision = self.epoch;
    }

    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let owned = self.map.get_key_value(key)?.0.clone();
        self.write(owned);
        self.map.get_mut(key)
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.write(key.clone());
        self.map.insert(key, value)
    }

    pub fn entry(&mut self, key: K) -> btree_map::Entry<'_, K, V> {
        self.write(key.clone());
        self.map.entry(key)
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.revisions.remove(key);
        self.revision = fresh();
        self.map.remove(key)
    }

    pub fn values_mut(&mut self) -> btree_map::ValuesMut<'_, K, V> {
        self.write_all();
        self.map.values_mut()
    }

    pub fn iter_mut(&mut self) -> btree_map::IterMut<'_, K, V> {
        self.write_all();
        self.map.iter_mut()
    }

    pub fn retain(&mut self, keep: impl FnMut(&K, &mut V) -> bool) {
        self.write_all();
        self.map.retain(keep);
        let map = &self.map;
        self.revisions.retain(|key, _| map.contains_key::<K>(key));
    }

    pub fn clear(&mut self) {
        self.write_all();
        self.map.clear();
        self.revisions.clear();
    }
}

impl<'a, K: Ord + Clone + Borrow<str>, V: Tracked> IntoIterator for &'a Entries<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = btree_map::Iter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K, V, Q> std::ops::Index<&Q> for Entries<K, V>
where
    K: Ord + Clone + Borrow<str> + Borrow<Q>,
    V: Tracked,
    Q: Ord + AsRef<str> + ?Sized,
{
    type Output = V;
    /// Panics when absent, as `BTreeMap`'s index does.
    fn index(&self, key: &Q) -> &V {
        self.read_key(key.as_ref());
        &self.map[key]
    }
}

impl<K: Ord + Clone + Borrow<str>, V: Tracked> Extend<(K, V)> for Entries<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, items: I) {
        self.write_all();
        self.map.extend(items);
    }
}

#[cfg(test)]
#[path = "entries_tests.rs"]
mod tests;
