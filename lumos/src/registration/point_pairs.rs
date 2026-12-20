//! Matched positions in the shape the transform estimators take them.

use glam::DVec2;

use crate::registration::match_idxs::MatchIdxs;
use crate::registration::triangle::voting::PointMatch;

/// A set of matched points as two parallel position slices, paired by index.
///
/// The estimators and the distortion fitter take positions, not matches, so anything holding
/// matches must materialize the pair before fitting. RANSAC does it once per sample and
/// re-estimation, thousands of times per frame, so this refills in place rather than collecting.
#[derive(Debug, Default)]
pub(super) struct PointPairs {
    pub(super) reference: Vec<DVec2>,
    pub(super) target: Vec<DVec2>,
}

impl PointPairs {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            reference: Vec::with_capacity(capacity),
            target: Vec::with_capacity(capacity),
        }
    }

    pub(super) fn from_matches(
        matches: &[PointMatch],
        reference: &[DVec2],
        target: &[DVec2],
    ) -> Self {
        let mut pairs = Self::default();
        pairs.refill(matches.iter().map(|m| m.idxs), reference, target);
        pairs
    }

    /// Refill from the points `idxs` selects on both sides, a RANSAC sample or inlier set.
    pub(super) fn gather(&mut self, idxs: &[usize], reference: &[DVec2], target: &[DVec2]) {
        self.refill(
            idxs.iter().map(|&idx| MatchIdxs {
                reference: idx,
                target: idx,
            }),
            reference,
            target,
        );
    }

    /// Both sides are filled in one walk so a pair can never reach one and not the other, a
    /// correspondence the estimators rely on and cannot check.
    fn refill(
        &mut self,
        matched: impl ExactSizeIterator<Item = MatchIdxs>,
        reference: &[DVec2],
        target: &[DVec2],
    ) {
        self.reference.clear();
        self.target.clear();
        self.reference.reserve_exact(matched.len());
        self.target.reserve_exact(matched.len());
        for pair in matched {
            self.reference.push(reference[pair.reference]);
            self.target.push(target[pair.target]);
        }
        debug_assert_eq!(self.reference.len(), self.target.len());
    }
}
