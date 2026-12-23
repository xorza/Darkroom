//! [`RingingFloor`]: the least a sample may read, which a kernel's undershoot crosses.

use glam::USizeVec2;
use simd::{F32_LANES, F32x8, Isa, Mask8};

use crate::registration::resample::flagged_sources::Validity;
use crate::registration::resample::source_image::SourcePlane;
use crate::registration::resample::source_pos::SourceAt;
use crate::registration::resample::tap_window::{Clip, RowLanes};
use crate::registration::resample::warp_kernel::WarpKernel;

/// The source pixels whose least value holds a sample from below: the 4 × 4 around its position,
/// widened by the kernel's stretch.
///
/// A kernel with negative lobes undershoots beside a bright source: Lanczos3 reads a single bright
/// pixel under its first negative lobe at about −13% of its value. A sample under every pixel
/// around it is that undershoot; a star's wing over a low sky is not, and keeps the plain kernel's
/// value. The floor of `a·f + b` is `a` times the floor of `f` plus `b` for `a > 0`, so a star
/// gains the same share of its flux at any brightness over any sky.
#[derive(Debug, Clone, Copy)]
pub(super) struct RingingFloor {
    first: USizeVec2,
    size: USizeVec2,
}

impl RingingFloor {
    #[inline(always)]
    pub(super) fn of(kernel: &WarpKernel, at: SourceAt) -> Self {
        let SourceAt { pos, size } = at;
        let clip = |cell: i32, frac: f32, length: usize| {
            let near = kernel.near(frac);
            Clip::of(cell + near.first, near.count, length)
                .expect("a position in the footprint has a source pixel beside it")
        };
        let x = clip(pos.cell_x, pos.fx, size.width);
        let y = clip(pos.cell_y, pos.fy, size.height);
        Self {
            first: USizeVec2::new(x.first, y.first),
            size: USizeVec2::new(x.to - x.from, y.to - y.from),
        }
    }

    /// `value`, or the least of the pixels here that hold data when it is below them all.
    #[inline(always)]
    pub(super) fn hold<S: Isa>(
        self,
        isa: S,
        plane: SourcePlane<'_>,
        validity: Option<Validity<'_>>,
        value: f32,
    ) -> f32 {
        let unbounded = isa.splat_f32(f32::INFINITY);
        let mut least = unbounded;
        for start in (0..self.size.x).step_by(F32_LANES) {
            let lanes = RowLanes::first(isa, (self.size.x - start).min(F32_LANES));
            for y in self.first.y..self.first.y + self.size.y {
                let idx = y * plane.width + self.first.x + start;
                let measured = match validity {
                    Some(validity) => lanes.keep().and(lanes.valid(isa, validity, idx)),
                    None => lanes.keep(),
                };
                let values = lanes.load(isa, plane.pixels, idx);
                least = least.min(measured.select(values, unbounded));
            }
        }
        let least = least
            .to_array()
            .into_iter()
            .fold(
                f32::INFINITY,
                |least, lane| {
                    if lane < least { lane } else { least }
                },
            );
        if value < least && least < f32::INFINITY {
            least
        } else {
            value
        }
    }
}
