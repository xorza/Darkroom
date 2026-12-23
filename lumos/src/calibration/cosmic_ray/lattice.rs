//! [`Lattice`]: the photosites a pass compares a pixel with, those of its own color around it.

use common::USize2;
use glam::USizeVec2;

use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;

/// A frame's dense grids of one color: every pixel of a mono plane, `step` 1, or the four phases
/// of a Bayer mosaic's 2×2 cell, `step` 2. A pixel's neighbours on its grid are `step` apart, and
/// past the frame's edge the grid's border pixel is replicated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lattice {
    pub(super) size: USize2,
    pub(super) step: usize,
}

impl Lattice {
    /// # Errors
    ///
    /// [`CosmicRayError::XTransUnsupported`] for an X-Trans mosaic, which has no such grid.
    pub(super) const fn of(cfa_type: &CfaType, size: USize2) -> Result<Self, CosmicRayError> {
        let step = match cfa_type {
            CfaType::Mono => 1,
            CfaType::Mosaic(Mosaic::Bayer(_)) => 2,
            CfaType::Mosaic(Mosaic::XTrans(_)) => return Err(CosmicRayError::XTransUnsupported),
        };
        Ok(Self { size, step })
    }

    /// The column `steps` along the grid from column `x`.
    #[inline(always)]
    pub(super) const fn col(self, x: usize, steps: isize) -> usize {
        along(x, steps, self.step, self.size.width)
    }

    /// The row `steps` along the grid from row `y`.
    #[inline(always)]
    pub(super) const fn row(self, y: usize, steps: isize) -> usize {
        along(y, steps, self.step, self.size.height)
    }

    /// The pixels of the grid within `reach` steps of `centre` on each axis, itself among them,
    /// that lie in the frame.
    pub(super) fn box_about(
        self,
        centre: USizeVec2,
        reach: usize,
    ) -> impl Iterator<Item = USizeVec2> {
        let Self { size, step } = self;
        let axis = move |at: usize, limit: usize| {
            let first = at - (at / step).min(reach) * step;
            (first..limit.min(at + reach * step + 1)).step_by(step)
        };
        axis(centre.y, size.height)
            .flat_map(move |y| axis(centre.x, size.width).map(move |x| USizeVec2::new(x, y)))
    }
}

#[inline(always)]
const fn along(at: usize, steps: isize, step: usize, limit: usize) -> usize {
    let distance = steps.unsigned_abs() * step;
    if steps < 0 {
        if at >= distance {
            at - distance
        } else {
            at % step
        }
    } else if at + distance < limit {
        at + distance
    } else {
        // The grid's last one below the limit.
        at + (limit - 1 - at) / step * step
    }
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use glam::USizeVec2;

    use crate::calibration::cosmic_ray::lattice::Lattice;

    /// On 7 columns and 6 rows in steps of 2: column 3 has 1 and 5 beside it, and past them 1 and 5
    /// again; column 0 stays put to the left and stops at 6. A step of 1 stops at 0 and 6. The box
    /// about (1, 4) holds the columns 1 and 3 of the rows 2 and 4, as 6 is past the last row.
    #[test]
    fn neighbours_keep_their_phase_and_stop_at_the_border() {
        let size = USize2::new(7, 6);
        let bayer = Lattice { size, step: 2 };
        for (steps, expected) in [(-2, 1), (-1, 1), (0, 3), (1, 5), (2, 5)] {
            assert_eq!(bayer.col(3, steps), expected, "{steps}");
        }
        assert_eq!((bayer.col(0, -1), bayer.col(0, 5)), (0, 6));
        assert_eq!((bayer.row(4, 1), bayer.row(5, -1)), (4, 3));
        let mono = Lattice { size, step: 1 };
        assert_eq!((mono.col(1, -3), mono.col(5, 3), mono.row(2, 1)), (0, 6, 3));
        let about: Vec<USizeVec2> = bayer.box_about(USizeVec2::new(1, 4), 1).collect();
        assert_eq!(
            about,
            [(1, 2), (3, 2), (1, 4), (3, 4)].map(|(x, y)| USizeVec2::new(x, y))
        );
    }
}
