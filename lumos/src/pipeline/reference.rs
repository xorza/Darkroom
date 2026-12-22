//! [`Reference`]: which light the others are aligned to.

use std::cmp::Reverse;

/// How the reference frame (the alignment anchor) is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reference {
    /// The sharpest frame — the lowest median FWHM — among those with the stars registration
    /// needs, ties to the lowest index.
    #[default]
    Auto,
    /// A specific frame, by index into the input slice.
    Idx(usize),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ReferenceCandidate {
    pub(super) stars: usize,
    pub(super) median_fwhm: Option<f32>,
}

impl Reference {
    /// The index of the reference (alignment anchor) among `candidates`, one per light. An
    /// [`Self::Idx`] is in range: the run validated it against the lights.
    ///
    /// `Auto` takes the lowest median FWHM among those with the `required` stars registration
    /// needs, as Siril chooses, ties to the lowest index. Every other frame is warped onto it, so
    /// its seeing is what the stack is resampled to; the star count only has to clear the gate.
    /// When no frame clears it, the one with the most stars, which the reference catalog then
    /// refuses with the count.
    pub(super) fn select(self, candidates: &[ReferenceCandidate], required: usize) -> usize {
        match self {
            Self::Idx(idx) => {
                debug_assert!(idx < candidates.len());
                idx
            }
            Self::Auto => candidates
                .iter()
                .enumerate()
                .filter(|(_, candidate)| candidate.stars >= required)
                .filter_map(|(i, candidate)| candidate.median_fwhm.map(|fwhm| (i, fwhm)))
                .reduce(|best, candidate| {
                    if candidate.1 < best.1 {
                        candidate
                    } else {
                        best
                    }
                })
                .map_or_else(
                    || {
                        (0..candidates.len())
                            .max_by_key(|&i| (candidates[i].stars, Reverse(i)))
                            .expect("a run has one candidate at least")
                    },
                    |(i, _)| i,
                ),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::pipeline::reference::{Reference, ReferenceCandidate};

    /// `Auto` takes the lowest median FWHM among the frames with the stars registration needs:
    /// frame 2 at 2.5 of 2.5, 3.0 and 3.5; a tie goes to the lowest index; a frame below the gate
    /// is passed over however sharp, frame 1 at 2.0 with 30 of 40 stars; and when none clears the
    /// gate, the one with the most stars is reported.
    #[test]
    fn auto_takes_the_sharpest_frame_with_enough_stars() {
        let candidates = |counts: &[usize], fwhms: &[f32]| -> Vec<ReferenceCandidate> {
            counts
                .iter()
                .zip(fwhms)
                .map(|(&stars, &fwhm)| ReferenceCandidate {
                    stars,
                    median_fwhm: Some(fwhm),
                })
                .collect()
        };
        let auto = |counts: &[usize], fwhms: &[f32]| {
            Reference::Auto.select(&candidates(counts, fwhms), 40)
        };
        assert_eq!(auto(&[50, 80, 60], &[3.0, 3.5, 2.5]), 2);
        assert_eq!(auto(&[50, 80, 60], &[2.5, 3.0, 2.5]), 0);
        assert_eq!(auto(&[50, 30, 60], &[3.0, 2.0, 3.5]), 0);
        assert_eq!(auto(&[10, 20, 15], &[3.0, 2.0, 3.5]), 1);
    }
}
