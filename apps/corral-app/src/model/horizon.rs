//! How long text derived from the feed's clock (`Feed::now`) stays as it was built. A view that
//! formats times notes, while [`watch`] records, the first `now` at which its words may read
//! differently; a cached build of that view stays valid while `now` is before it. Notes made
//! outside a recording are dropped, so formatting code can note unconditionally.
use std::cell::Cell;

thread_local! {
    static UNTIL: Cell<Option<Option<u64>>> = const { Cell::new(None) };
}

/// The words being built may read differently once `now` reaches `until`.
pub fn note(until: u64) {
    UNTIL.with(|cell| {
        if let Some(current) = cell.get() {
            cell.set(Some(Some(
                current.map_or(until, |current| current.min(until)),
            )));
        }
    });
}

/// `build`'s result and the first `now` at which it may differ (none when it read no clock).
/// Recordings nest: an inner one's notes also bound the outer one.
pub fn watch<R>(build: impl FnOnce() -> R) -> (R, Option<u64>) {
    /// Puts the outer recording back, with this one's notes, even when `build` unwinds.
    struct Restore(Option<Option<u64>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let until = UNTIL.with(|cell| cell.replace(self.0)).flatten();
            if let Some(until) = until {
                note(until);
            }
        }
    }
    let restore = Restore(UNTIL.with(|cell| cell.replace(Some(None))));
    let value = build();
    let until = UNTIL.with(Cell::get).flatten();
    drop(restore);
    (value, until)
}

/// The next second: text that counts seconds.
pub fn next_second(now: u64) {
    note(now.saturating_add(1));
}

/// The first `now` after which `age(since, now)` (`45s`, `12m`, `3h05m`, `2d`) reads differently.
pub fn age(since: u64, now: u64) {
    let seconds = now.saturating_sub(since);
    let step = match seconds {
        0..60 => 1,
        60..86400 => 60 - seconds % 60,
        _ => 86400 - seconds % 86400,
    };
    note(now.saturating_add(step));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_earliest_note_bounds_a_recording_and_its_outer_one() {
        note(5);
        let ((), outer) = watch(|| {
            note(90);
            let ((), inner) = watch(|| next_second(40));
            assert_eq!(inner, Some(41));
        });
        assert_eq!(outer, Some(41));
        assert_eq!(watch(|| ()).1, None);
        assert_eq!(
            watch(|| age(100, 100 + 3 * 3600 + 15)).1,
            Some(100 + 3 * 3600 + 60)
        );
    }
}
