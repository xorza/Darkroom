//! [`Swaps`]: what an edit leaves under each key of one kind.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::slice;

use serde::{Deserialize, Serialize};

use crate::core::edit::step::change::{Change, Direction};

/// An edit of more than one in this many of a map's keys walks the map. A lookup is some ten steps
/// of a walk, in a map of a thousand keys.
const WALK_SHARE: usize = 8;

/// What each key an edit writes held before and holds after, in key order, each key once. A
/// sorted `Vec`, as an edit of many keys names them in order and a held drag walks them each
/// frame.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Swaps<K, V>(Vec<Swap<K, V>>);

/// One key and its two values.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Swap<K, V> {
    pub(super) key: K,
    pub(super) value: Change<V>,
}

impl<K: Copy + Ord, V: Clone + PartialEq> Swaps<K, V> {
    /// What the edit leaves under `key`, to be written: what `read` says it holds, until this edit
    /// writes another.
    pub(super) fn entry(&mut self, key: K, read: impl FnOnce() -> V) -> &mut V {
        let idx = self.find(key).unwrap_or_else(|idx| {
            let from = read();
            let value = Change {
                to: from.clone(),
                from,
            };
            self.0.insert(idx, Swap { key, value });
            idx
        });
        &mut self.0[idx].value.to
    }

    /// What the edit leaves under `key`, if it names it.
    pub(super) fn get(&self, key: K) -> Option<&V> {
        let idx = self.find(key).ok()?;
        Some(&self.0[idx].value.to)
    }

    /// Fold in `next`, which went over what this left: each key keeps its first `from` and takes
    /// the last `to`.
    pub(super) fn absorb(&mut self, next: Self) {
        // The frames of a drag name the same keys, which one walk pairs.
        let mut next = next.0.into_iter().peekable();
        for open in &mut self.0 {
            if let Some(later) = next.next_if(|later| later.key == open.key) {
                open.value.to = later.value.to;
            }
        }
        for later in next {
            match self.find(later.key) {
                Ok(idx) => self.0[idx].value.to = later.value.to,
                Err(idx) => self.0.insert(idx, later),
            }
        }
    }

    /// Forget each key the edit leaves as it was.
    pub(super) fn drop_unchanged(&mut self) {
        self.0.retain(|swap| !swap.value.unchanged());
    }

    pub(super) fn changes_nothing(&self) -> bool {
        self.0.iter().all(|swap| swap.value.unchanged())
    }

    /// Assert that each key holds the half a write `dir` goes over, as `held` reads it.
    pub(super) fn assert_left(&self, dir: Direction, held: impl Fn(K) -> V)
    where
        K: Debug,
        V: Debug,
    {
        for Swap { key, value } in &self.0 {
            assert_eq!(
                held(*key),
                *value.half(dir.reversed()),
                "{key:?} does not hold what the history left there"
            );
        }
    }

    /// Where `key` is, or where it goes.
    fn find(&self, key: K) -> Result<usize, usize> {
        match self.0.last() {
            Some(last) if last.key >= key => self.0.binary_search_by_key(&key, |swap| swap.key),
            _ => Err(self.0.len()),
        }
    }
}

impl<K: Copy + Ord, V: Clone> Swaps<K, Option<V>> {
    /// Make `map` hold the half a write `dir` leaves under each key, `None` nothing.
    ///
    /// An edit of many of the map's keys, as each frame of a drag of a whole graph, writes what it
    /// can in one walk of the map: a lookup a key costs that frame half as much again.
    pub(super) fn write_into(&self, map: &mut BTreeMap<K, V>, dir: Direction) {
        let mut written = 0;
        if self.0.len() > map.len() / WALK_SHARE {
            let mut held = map.iter_mut();
            for Swap { key, value } in &self.0 {
                let (Some(to), Some((found, slot))) =
                    (value.half(dir), held.find(|(held_key, _)| *held_key >= key))
                else {
                    break;
                };
                if found != key {
                    break;
                }
                slot.clone_from(to);
                written += 1;
            }
        }
        for Swap { key, value } in &self.0[written..] {
            match value.half(dir) {
                Some(to) => map.insert(*key, to.clone()),
                None => map.remove(key),
            };
        }
    }
}

impl<K, V> Swaps<K, V> {
    /// Make room for `count` keys.
    pub(super) fn reserve(&mut self, count: usize) {
        self.0.reserve(count);
    }

    pub(super) fn iter(&self) -> slice::Iter<'_, Swap<K, V>> {
        self.0.iter()
    }
}

impl<K, V> Default for Swaps<K, V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'a, K, V> IntoIterator for &'a Swaps<K, V> {
    type Item = &'a Swap<K, V>;
    type IntoIter = slice::Iter<'a, Swap<K, V>>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::core::edit::step::change::Direction;
    use crate::core::edit::step::swaps::{Swaps, WALK_SHARE};

    /// The swaps that make `before` into `after`, entered in the order of `keys`.
    fn swaps(
        before: &BTreeMap<u32, char>,
        after: &BTreeMap<u32, char>,
        keys: impl IntoIterator<Item = u32>,
    ) -> Swaps<u32, Option<char>> {
        let mut swaps = Swaps::default();
        for key in keys {
            *swaps.entry(key, || before.get(&key).copied()) = after.get(&key).copied();
        }
        swaps
    }

    /// Each key goes in once and in order, whatever order an edit names them in, and a write gives
    /// the map after going forward and the one before going back: by a walk, by lookups, and by a
    /// walk that stops at a key that comes or goes. A case holds the map before and after, and the
    /// keys the edit names.
    #[test]
    fn a_write_gives_either_half() {
        let letters = |keys: &[u32], letter| keys.iter().map(|&key| (key, letter)).collect();
        let many: Vec<u32> = (0..100).collect();
        for (what, before, after, named) in [
            (
                "every key changed",
                letters(&[1, 2, 3], 'a'),
                letters(&[1, 2, 3], 'b'),
                vec![3, 1, 2, 1],
            ),
            (
                "one changed between two that stay",
                letters(&[1, 2, 3], 'a'),
                [(1, 'a'), (2, 'b'), (3, 'a')].into(),
                vec![2],
            ),
            (
                "one changed, one gone, one come, one changed",
                [(1, 'a'), (2, 'a'), (4, 'a')].into(),
                [(1, 'b'), (3, 'b'), (4, 'b')].into(),
                vec![4, 3, 2, 1],
            ),
            (
                "one come past the last",
                letters(&[1], 'a'),
                [(1, 'b'), (9, 'b')].into(),
                vec![9, 1],
            ),
            (
                "into an empty map",
                BTreeMap::new(),
                letters(&[5, 6], 'b'),
                vec![6, 5],
            ),
            (
                "one of a hundred, by a lookup",
                letters(&many, 'a'),
                {
                    let mut after: BTreeMap<u32, char> = letters(&many, 'a');
                    after.insert(70, 'b');
                    after
                },
                vec![70],
            ),
        ] {
            let before: BTreeMap<u32, char> = before;
            let swaps = swaps(&before, &after, named);
            assert!(swaps.iter().is_sorted_by(|a, b| a.key < b.key), "{what}");
            let mut map = before.clone();
            swaps.write_into(&mut map, Direction::Forward);
            assert_eq!(map, after, "{what}: forward");
            swaps.write_into(&mut map, Direction::Backward);
            assert_eq!(map, before, "{what}: back");
        }
        assert!(
            1 < many.len() / WALK_SHARE,
            "the last case looks its key up"
        );
    }

    /// A fold keeps each key's first `from` and takes its last `to`, takes in a key only the later
    /// edit names, and leaves one only the earlier names as it was.
    #[test]
    fn a_fold_spans_both_edits() {
        let [start, middle, end]: [BTreeMap<u32, char>; 3] = [
            [(1, 'a'), (2, 'a'), (3, 'a')].into(),
            [(1, 'b'), (2, 'b'), (3, 'a')].into(),
            [(2, 'c'), (3, 'c'), (4, 'c'), (1, 'b')].into(),
        ];
        let mut open = swaps(&start, &middle, [1, 2]);
        open.absorb(swaps(&middle, &end, [2, 3, 4]));
        assert_eq!(open, swaps(&start, &end, [1, 2, 3, 4]));
    }

    #[test]
    fn a_key_left_as_it_was_is_dropped() {
        let before: BTreeMap<u32, char> = [(1, 'a'), (2, 'a')].into();
        let after = [(1, 'a'), (2, 'b')].into();
        let mut edit = swaps(&before, &after, [1, 2]);
        assert!(!edit.changes_nothing());
        edit.drop_unchanged();
        assert_eq!(edit, swaps(&before, &after, [2]));
        assert!(swaps(&before, &before, [1, 2]).changes_nothing());
    }
}
