//! [`ClippedCentre`]: the centre of a star whose core the converter clipped.

use common::{Buffer2, USize2};
use glam::{DVec2, USizeVec2};

use crate::bit_buffer2::BitBuffer2;

/// The furthest a clipped star may reach from its peak above half its height, in pixels, on each
/// axis: past it a plateau is a blown sky or nebula, not a star, and its walk would have no bound.
const REACH: usize = 64;

/// The centre of a star with a clipped core: the barycentre of its pixels above half way from the
/// sky to the clip, each weighed by its height there and 1 where saturated.
///
/// The windowed centroid has none to find: on a plateau wider than its window the peak is the
/// noise's, and the Newton gain diverges. Siril walks a plateau's edge to its centre for the same
/// reason ([star_finder.c](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/star_finder.c)).
/// The saturated pixels weigh alike, so the plateau's own unevenness, a flat's or the clip's noise,
/// moves nothing, and the ramp below them places the edge between pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClippedCentre {
    pub(super) pos: DVec2,
}

impl ClippedCentre {
    /// The position σ of every such centre: the largest rms error over Gaussian stars of a FWHM of
    /// 3 px or more, demosaiced and clipped out to 1 to 12 px from their centre, which the pixels
    /// make, not the noise. A mono frame's stays within 0.05. Narrower ones err further, by up to
    /// 0.1 at a FWHM of 2.5 px and 0.13 at 2 px.
    pub(crate) const SIGMA: f64 = 0.07;

    /// The saturated pixel nearest `peak` among it and its eight neighbours, `None` for a star
    /// whose peak is not clipped. A detection's peak is a filtered plane's, a pixel off at most.
    pub(super) fn seed(saturation: &BitBuffer2, peak: USizeVec2) -> Option<USizeVec2> {
        let size = saturation.size();
        let near = |at: usize, len: usize| at.saturating_sub(1)..(at + 2).min(len);
        near(peak.y, size.height)
            .flat_map(|y| near(peak.x, size.width).map(move |x| USizeVec2::new(x, y)))
            .filter(|&at| saturation.get_at(at))
            .min_by_key(|at| at.x.abs_diff(peak.x).pow(2) + at.y.abs_diff(peak.y).pow(2))
    }

    /// The centre of the plateau `seed` lies on, in `residual` above a sky of `offset`; `None`
    /// where it is not above the sky, or reaches past [`REACH`] or to the frame's edge.
    ///
    /// The clip is the mean of the plateau's own samples: a calibration scales each by its flat.
    pub(super) fn measure(
        residual: &Buffer2<f32>,
        saturation: &BitBuffer2,
        seed: USizeVec2,
        offset: f32,
        walk: &mut PlateauWalk,
    ) -> Option<Self> {
        let height = |at: USizeVec2| f64::from(residual.row(at.y)[at.x] - offset);
        let size = residual.size();
        let (mut sum, mut count) = (0.0, 0usize);
        walk.connected(
            size,
            seed,
            |at| saturation.get_at(at),
            |at| {
                sum += height(at);
                count += 1;
            },
        )?;
        let clip = sum / count as f64;
        if clip <= 0.0 {
            return None;
        }
        let half = clip / 2.0;
        let (mut weight_sum, mut moment) = (0.0, DVec2::ZERO);
        walk.connected(
            size,
            seed,
            |at| saturation.get_at(at) || height(at) > half,
            |at| {
                let weight = if saturation.get_at(at) {
                    1.0
                } else {
                    ((height(at) - half) / half).min(1.0)
                };
                weight_sum += weight;
                moment += weight * (at.as_dvec2() - seed.as_dvec2());
            },
        )?;
        Some(Self {
            pos: seed.as_dvec2() + moment / weight_sum,
        })
    }
}

/// The scratch of a walk over connected pixels, kept by each worker.
#[derive(Debug)]
pub(super) struct PlateauWalk {
    /// The pixels met of the window of [`REACH`] about the seed.
    met: BitBuffer2,
    pending: Vec<USizeVec2>,
}

impl PlateauWalk {
    pub(super) const fn new() -> Self {
        Self {
            met: BitBuffer2::empty(),
            pending: Vec::new(),
        }
    }

    /// Visit once each pixel connected to `seed`, diagonals included, through pixels `inside`
    /// holds for, `seed` among them; `None` where one lies past [`REACH`] or on the frame's edge.
    fn connected(
        &mut self,
        size: USize2,
        seed: USizeVec2,
        inside: impl Fn(USizeVec2) -> bool,
        mut visit: impl FnMut(USizeVec2),
    ) -> Option<()> {
        const SIDE: usize = 2 * REACH + 1;
        debug_assert!(inside(seed));
        self.met.clear_to(USize2::new(SIDE, SIDE));
        self.met.set_at(USizeVec2::splat(REACH), true);
        self.pending.clear();
        self.pending.push(seed);
        while let Some(at) = self.pending.pop() {
            let edge = |at: usize, seed: usize, len: usize| {
                at == 0 || at + 1 == len || at.abs_diff(seed) == REACH
            };
            if edge(at.x, seed.x, size.width) || edge(at.y, seed.y, size.height) {
                return None;
            }
            visit(at);
            for y in at.y - 1..=at.y + 1 {
                for x in at.x - 1..=at.x + 1 {
                    let near = USizeVec2::new(x, y);
                    let in_window = near + USizeVec2::splat(REACH) - seed;
                    if !self.met.get_at(in_window) && inside(near) {
                        self.met.set_at(in_window, true);
                        self.pending.push(near);
                    }
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use common::{Buffer2, USize2};
    use glam::{DVec2, USizeVec2};

    use crate::bit_buffer2::BitBuffer2;
    use crate::star_detection::centroid::clipped_centre::{ClippedCentre, PlateauWalk};

    const SIZE: USize2 = USize2::new(200, 160);

    /// `height` over a zero sky, clipped at 1, and the pixels clipped.
    fn clipped(height: impl Fn(DVec2) -> f64) -> (Buffer2<f32>, BitBuffer2) {
        let plane = Buffer2::from_fn(SIZE, |at| height(at.as_dvec2()).min(1.0) as f32);
        let mut saturation = BitBuffer2::new_default(SIZE);
        for y in 0..SIZE.height {
            for x in 0..SIZE.width {
                saturation.set_at(USizeVec2::new(x, y), plane[(x, y)] >= 1.0);
            }
        }
        (plane, saturation)
    }

    fn centre(plane: &Buffer2<f32>, saturation: &BitBuffer2, seed: USizeVec2) -> Option<DVec2> {
        let mut walk = PlateauWalk::new();
        ClippedCentre::measure(plane, saturation, seed, 0.0, &mut walk).map(|centre| centre.pos)
    }

    /// Three pixels at the clip of 1 in a row beside one of 0.75, on a sky of 0: half way is 0.5,
    /// so the last weighs (0.75 − 0.5)/0.5 = ½, and the centre lies at (0 + 1 + 2 + 3·½)/3.5 past
    /// the first. A pixel of 0.5 beyond weighs nothing, and one of 0.9 apart from them is not met.
    /// The sky's offset of 0.5 moves half way to 0.75, where the fourth weighs nothing: 3/3.
    #[test]
    fn each_pixel_weighs_its_height_above_half_way() {
        let mut plane = Buffer2::new_filled(SIZE, 0.0f32);
        let mut saturation = BitBuffer2::new_default(SIZE);
        for (x, value) in [
            (50, 1.0),
            (51, 1.0),
            (52, 1.0),
            (53, 0.75),
            (54, 0.5),
            (57, 0.9),
        ] {
            plane[(x, 40)] = value;
            saturation.set_at(USizeVec2::new(x, 40), value == 1.0);
        }
        let seed = USizeVec2::new(51, 40);
        assert_eq!(
            centre(&plane, &saturation, seed),
            Some(DVec2::new(50.0 + 4.5 / 3.5, 40.0))
        );
        let mut walk = PlateauWalk::new();
        assert_eq!(
            ClippedCentre::measure(&plane, &saturation, seed, 0.5, &mut walk)
                .map(|centre| centre.pos),
            Some(DVec2::new(51.0, 40.0))
        );
        assert!(ClippedCentre::measure(&plane, &saturation, seed, 1.0, &mut walk).is_none());
    }

    /// The seed is the peak where it is clipped, else the nearest clipped neighbour, and none two
    /// pixels away.
    #[test]
    fn the_seed_lies_within_a_pixel_of_the_peak() {
        let mut saturation = BitBuffer2::new_default(SIZE);
        let at = USizeVec2::new;
        saturation.set_at(at(10, 10), true);
        saturation.set_at(at(11, 11), true);
        saturation.set_at(at(0, 0), true);
        assert_eq!(
            ClippedCentre::seed(&saturation, at(10, 10)),
            Some(at(10, 10))
        );
        assert_eq!(
            ClippedCentre::seed(&saturation, at(12, 11)),
            Some(at(11, 11))
        );
        assert_eq!(
            ClippedCentre::seed(&saturation, at(10, 11)),
            Some(at(10, 10))
        );
        assert_eq!(ClippedCentre::seed(&saturation, at(13, 11)), None);
        assert_eq!(ClippedCentre::seed(&saturation, at(0, 1)), Some(at(0, 0)));
    }

    /// A disc 1.0 high of radius 62 within the reach of 64 has a centre, one of 64 does not, nor
    /// does one that touches the frame's edge.
    #[test]
    fn a_plateau_past_the_reach_or_at_the_edge_has_no_centre() {
        let disc = |centre: DVec2, radius: f64| {
            clipped(move |at| {
                if at.distance(centre) <= radius {
                    1.0
                } else {
                    0.0
                }
            })
        };
        let middle = DVec2::new(90.0, 80.0);
        for (radius, expected) in [(62.0, Some(middle)), (64.0, None)] {
            let (plane, saturation) = disc(middle, radius);
            assert_eq!(
                centre(&plane, &saturation, USizeVec2::new(90, 80)),
                expected
            );
        }
        for (seed, has_centre) in [
            (USizeVec2::new(6, 80), true),
            (USizeVec2::new(5, 80), false),
        ] {
            let (plane, saturation) = disc(seed.as_dvec2(), 5.0);
            assert_eq!(
                centre(&plane, &saturation, seed),
                has_centre.then_some(seed.as_dvec2())
            );
        }
    }
}
