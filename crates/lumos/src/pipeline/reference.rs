//! [`Reference`]: what the lights are aligned to.

use std::cmp::Reverse;

use crate::pipeline::anchor::Anchor;

/// What the lights are aligned to, whose pixel grid the master takes.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Reference {
    /// The sharpest frame most of the others register to, its median FWHM weighed by how many
    /// unsaturated stars it has beside the frame with the most.
    #[default]
    Auto,
    /// A specific frame, by index into the input slice.
    Idx(usize),
    /// An image outside the run, by its stars. The lights' scales and backgrounds are matched to
    /// the light [`Self::Auto`] would try first of those that register to it.
    Anchor(Anchor),
}

/// What a light offers as the reference.
#[derive(Debug, Clone, Copy)]
pub(super) struct ReferenceCandidate {
    /// The light's place among the run's.
    pub(super) idx: usize,
    /// Its unsaturated stars, the ones a fit reads.
    pub(super) usable: usize,
    /// `None` for a light whose stars registration refuses.
    pub(super) median_fwhm: Option<f32>,
    pub(super) median_eccentricity: Option<f32>,
}

impl ReferenceCandidate {
    /// The most usable stars of any of `candidates` registration accepts; `None` when it accepts
    /// none.
    pub(super) fn most_usable(candidates: &[Self]) -> Option<usize> {
        candidates
            .iter()
            .filter(|candidate| candidate.median_fwhm.is_some())
            .map(|candidate| candidate.usable)
            .max()
    }

    /// The light's median FWHM, raised by up to three times as its usable stars fall short of
    /// `most`, as Siril's weighted FWHM is; `None` for a light registration refuses.
    pub(super) fn score(&self, most: usize) -> Option<f64> {
        let fwhm = f64::from(self.median_fwhm?);
        let missing = (most - self.usable) as f64 / most as f64;
        Some(fwhm * (1.0 + 2.0 * missing))
    }
}

impl Reference {
    /// The light the caller names.
    pub(super) const fn named(&self) -> Option<usize> {
        match self {
            Self::Idx(idx) => Some(*idx),
            Self::Auto | Self::Anchor(_) => None,
        }
    }

    pub(super) const fn anchor(&self) -> Option<&Anchor> {
        match self {
            Self::Anchor(anchor) => Some(anchor),
            Self::Auto | Self::Idx(_) => None,
        }
    }

    /// The places among `candidates` of the lights to try as the reference, best first. An
    /// [`Self::Idx`] is that light alone; it is among them, as the run validated it against the
    /// lights and no filter leaves it out.
    ///
    /// `Auto` ranks every light registration accepts by its [`ReferenceCandidate::score`]: every
    /// other frame is warped onto the reference, so its seeing is what the stack is resampled to,
    /// but a light behind haze is a poor one however sharp. Lights with under half the most come
    /// after all others, not never: the most may be of a stray on a denser field. Ties go to the
    /// lowest index. When registration accepts no light, the one with the most usable stars is
    /// tried, which it then refuses with the count. An anchor ranks as `Auto` does.
    pub(super) fn ranked(&self, candidates: &[ReferenceCandidate]) -> Vec<usize> {
        debug_assert!(!candidates.is_empty());
        if let Some(named) = self.named() {
            let pos = candidates
                .iter()
                .position(|candidate| candidate.idx == named)
                .expect("a named light is one of the run's, and never left out");
            return vec![pos];
        }
        let Some(most) = ReferenceCandidate::most_usable(candidates) else {
            return (0..candidates.len())
                .max_by_key(|&pos| (candidates[pos].usable, Reverse(pos)))
                .into_iter()
                .collect();
        };
        let mut ranked: Vec<(bool, f64, usize)> = candidates
            .iter()
            .enumerate()
            .filter_map(|(pos, candidate)| {
                Some((2 * candidate.usable < most, candidate.score(most)?, pos))
            })
            .collect();
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        ranked.into_iter().map(|(_, _, pos)| pos).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::pipeline::reference::{Reference, ReferenceCandidate};

    const fn candidate(idx: usize, usable: usize, median_fwhm: Option<f32>) -> ReferenceCandidate {
        ReferenceCandidate {
            idx,
            usable,
            median_fwhm,
            median_eccentricity: None,
        }
    }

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
                .enumerate()
                .map(|(idx, &(usable, median_fwhm))| candidate(idx, usable, median_fwhm))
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
        // The light named 4 of the run's lights 1, 2 and 4.
        let candidates = [1, 2, 4].map(|idx| candidate(idx, 100, Some(3.0)));
        assert_eq!(Reference::Idx(4).ranked(&candidates), [2]);
    }
}
