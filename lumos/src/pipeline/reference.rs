//! [`Reference`]: which light the others are aligned to.

use std::cmp::Reverse;

/// How the reference frame (the alignment anchor) is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reference {
    /// The sharpest frame most of the others register to, its median FWHM weighed by how many
    /// unsaturated stars it has beside the frame with the most.
    #[default]
    Auto,
    /// A specific frame, by index into the input slice.
    Idx(usize),
}

/// What a light offers as the reference.
#[derive(Debug, Clone, Copy)]
pub(super) struct ReferenceCandidate {
    /// Its unsaturated stars, the ones a fit reads.
    pub(super) usable: usize,
    /// `None` for a light whose stars registration refuses.
    pub(super) median_fwhm: Option<f32>,
}

impl Reference {
    /// The lights to try as the reference (the alignment anchor), best first, among `candidates`,
    /// one per light. An [`Self::Idx`] is that light alone; it is in range, as the run validated it
    /// against the lights.
    ///
    /// `Auto` ranks every light registration accepts by its median FWHM, raised by up to three
    /// times as its usable stars fall short of the most, as Siril's weighted FWHM is: every other
    /// frame is warped onto the reference, so its seeing is what the stack is resampled to, but a
    /// light behind haze is a poor one however sharp. Lights with under half the most come after
    /// all others, not never: the most may be of a stray on a denser field. Ties go to the lowest
    /// index. When registration accepts no light, the one with the most usable stars is tried,
    /// which it then refuses with the count.
    pub(super) fn ranked(self, candidates: &[ReferenceCandidate]) -> Vec<usize> {
        debug_assert!(!candidates.is_empty());
        if let Self::Idx(idx) = self {
            debug_assert!(idx < candidates.len());
            return vec![idx];
        }
        let accepted = || {
            candidates
                .iter()
                .enumerate()
                .filter_map(|(idx, candidate)| {
                    Some((idx, candidate.usable, candidate.median_fwhm?))
                })
        };
        let Some(most) = accepted().map(|(_, usable, _)| usable).max() else {
            return (0..candidates.len())
                .max_by_key(|&idx| (candidates[idx].usable, Reverse(idx)))
                .into_iter()
                .collect();
        };
        let mut ranked: Vec<(bool, f64, usize)> = accepted()
            .map(|(idx, usable, fwhm)| {
                let missing = (most - usable) as f64 / most as f64;
                (
                    2 * usable < most,
                    f64::from(fwhm) * (1.0 + 2.0 * missing),
                    idx,
                )
            })
            .collect();
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        ranked.into_iter().map(|(_, _, idx)| idx).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::pipeline::reference::{Reference, ReferenceCandidate};

    /// A light of 100 stars at 3.0 px scores 3.0. Beside it 60 stars at 2.9 score
    /// `2.9·(1 + 2·0.4) = 5.22` and lose, 98 at 2.8 score `2.8·1.04 = 2.912` and win. 50 at 1.4,
    /// half the most, score `1.4·2 = 2.8` and win, where 49 at 1.0 score 2.02 and still come after,
    /// under half. A light registration refuses is not tried, whatever its stars; a tie goes to the
    /// lowest index; and when all are refused, the one with the most usable stars is tried alone.
    #[test]
    fn auto_ranks_by_the_fwhm_and_the_stars_a_fit_reads() {
        let auto = |lights: &[(usize, Option<f32>)]| {
            let candidates: Vec<ReferenceCandidate> = lights
                .iter()
                .map(|&(usable, median_fwhm)| ReferenceCandidate {
                    usable,
                    median_fwhm,
                })
                .collect();
            Reference::Auto.ranked(&candidates)
        };
        let best = (100, Some(3.0));
        assert_eq!(auto(&[best, (60, Some(2.9))]), [0, 1]);
        assert_eq!(auto(&[best, (98, Some(2.8))]), [1, 0]);
        assert_eq!(auto(&[best, (50, Some(1.4))]), [1, 0]);
        assert_eq!(auto(&[(49, Some(1.0)), best]), [1, 0]);
        assert_eq!(auto(&[(7, None), best, (500, None), best]), [1, 3]);
        assert_eq!(auto(&[(5, None), (7, None), (7, None)]), [1]);
        let candidates = [ReferenceCandidate {
            usable: 100,
            median_fwhm: Some(3.0),
        }; 3];
        assert_eq!(Reference::Idx(2).ranked(&candidates), [2]);
    }
}
