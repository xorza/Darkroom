//! The disjoint sets that resolve provisional run labels into components.

/// Disjoint sets of labels, 0 on in the order they were made; a set's root is its least label, and
/// each label's parent is no larger than it.
#[derive(Debug, Default)]
pub(super) struct UnionFind {
    parent: Vec<u32>,
}

impl UnionFind {
    pub(super) fn clear(&mut self) {
        self.parent.clear();
    }

    #[inline]
    pub(super) fn make_set(&mut self) -> u32 {
        let label = u32::try_from(self.parent.len()).expect("a mask holds under 2³² runs");
        self.parent.push(label);
        label
    }

    /// The root of `label`'s set, each label on the way moved to its grandparent.
    #[inline]
    fn find(&mut self, mut label: u32) -> u32 {
        loop {
            let parent = self.parent[label as usize];
            if parent == label {
                return label;
            }
            let grandparent = self.parent[parent as usize];
            self.parent[label as usize] = grandparent;
            label = grandparent;
        }
    }

    /// Join the sets of `a` and `b`, the larger root under the smaller.
    pub(super) fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        self.parent[a.max(b) as usize] = a.min(b);
    }

    /// Take in the sets of `strip` after these, and return the offset its labels take.
    pub(super) fn append(&mut self, strip: &Self) -> u32 {
        let offset = u32::try_from(self.parent.len()).expect("a mask holds under 2³² runs");
        self.parent
            .extend(strip.parent.iter().map(|&parent| offset + parent));
        offset
    }

    /// Number the sets from 1 by their least label, and return how many there are. [`Self::numbers`]
    /// then holds each label's; the sets themselves are gone.
    ///
    /// A parent is no larger than its label, so in one ascending pass each finds its parent's entry
    /// numbered already, where a walk up each chain would be quadratic on a comb-shaped mask.
    pub(super) fn number(&mut self) -> usize {
        let mut count = 0;
        for label in 0..self.parent.len() {
            let parent = self.parent[label] as usize;
            debug_assert!(parent <= label, "parent {parent} of label {label}");
            self.parent[label] = if parent == label {
                count += 1;
                count
            } else {
                self.parent[parent]
            };
        }
        count as usize
    }

    /// The number of each label's set, after [`Self::number`].
    pub(super) fn numbers(&self) -> &[u32] {
        &self.parent
    }
}

#[cfg(test)]
mod tests {
    use crate::star_detection::labeling::union_find::UnionFind;

    fn of_labels(count: u32) -> UnionFind {
        let mut sets = UnionFind::default();
        for label in 0..count {
            assert_eq!(sets.make_set(), label);
        }
        sets
    }

    /// Six labels with 4-1, 5-4 and 2-0 joined are three sets, {0, 2}, {1, 4, 5} and {3}, numbered
    /// by their least label.
    #[test]
    fn sets_are_numbered_by_their_least_label() {
        let mut sets = of_labels(6);
        for (a, b) in [(4, 1), (5, 4), (2, 0)] {
            sets.union(a, b);
        }
        assert_eq!(sets.number(), 3);
        assert_eq!(sets.numbers(), [1, 2, 1, 3, 2, 2]);

        sets.clear();
        assert_eq!((sets.number(), sets.numbers()), (0, [].as_slice()));
    }

    /// Unions in descending order build the longest chain the linking rule allows, each label under
    /// the one before it, down to 0: one set.
    #[test]
    fn a_descending_chain_is_one_set() {
        let mut sets = of_labels(1000);
        for label in (1..1000).rev() {
            sets.union(label, label - 1);
        }
        assert_eq!(sets.number(), 1);
        assert_eq!(sets.numbers(), [1; 1000]);
    }

    /// A strip's sets keep to themselves after the ones before, their labels moved by the offset,
    /// until one is joined to theirs: {0, 1} and {0}, {1, 2} moved by 2 are three sets, and two with
    /// 1 and 3 joined.
    #[test]
    fn a_strips_sets_follow_those_before() {
        let mut strip = of_labels(3);
        strip.union(1, 2);
        for (joined, expected) in [
            (None, [1, 1, 2, 3, 3].as_slice()),
            (Some((1, 3)), &[1, 1, 2, 1, 1]),
        ] {
            let mut sets = of_labels(2);
            sets.union(0, 1);
            assert_eq!(sets.append(&strip), 2);
            if let Some((a, b)) = joined {
                sets.union(a, b);
            }
            assert_eq!(
                sets.number(),
                expected.iter().max().map_or(0, |&max| max as usize)
            );
            assert_eq!(sets.numbers(), expected);
        }
    }
}
