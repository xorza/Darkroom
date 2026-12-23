//! [`InteriorWindow`]: an output pixel's window held in registers, for the common case of one
//! vector of taps per axis, wholly inside the source with no null under it.
//!
//! The sums are [`TapWindow`](crate::registration::resample::tap_window::TapWindow)'s for such a
//! window; only the order of their additions differs.

use crate::registration::resample::source_image::SourcePlane;
use crate::registration::resample::source_pos::SourceAt;
use crate::registration::resample::tap_window::{AxisSums, RowLanes, WindowWeights};
use crate::registration::resample::warp_kernel::WarpKernel;
use crate::registration::resample::warp_kernel::phase_table::PhaseTable;
use glam::USizeVec2;
use simd::{F32_LANES, F32x8, Isa, Mask8};

/// A window of at most [`F32_LANES`] taps per axis, wholly inside the source.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InteriorWindow<V: F32x8> {
    first: USizeVec2,
    rows: usize,
    /// The x weights, cleared past the window's taps.
    wx: V,
    lanes: RowLanes<V>,
    wy: [f32; F32_LANES],
    weights: WindowWeights,
}

impl<V: F32x8> InteriorWindow<V> {
    /// The window of `kernel`, read from its `phases` where it has them, at a position in its source;
    /// `None` when its taps there span more than a vector on either axis, or some tap lies outside
    /// the source.
    #[inline(always)]
    pub(crate) fn new<S: Isa<F32 = V>>(
        isa: S,
        kernel: &WarpKernel,
        phases: Option<&PhaseTable>,
        at: SourceAt,
    ) -> Option<Self> {
        let SourceAt { pos, size } = at;
        let (x, y) = match phases {
            Some(phases) => (phases.taps(), phases.taps()),
            None => (kernel.taps(pos.fx), kernel.taps(pos.fy)),
        };
        if x.count > F32_LANES || y.count > F32_LANES {
            return None;
        }
        let first_x = usize::try_from(pos.cell_x + x.first).ok()?;
        let first_y = usize::try_from(pos.cell_y + y.first).ok()?;
        if first_x + x.count > size.width || first_y + y.count > size.height {
            return None;
        }
        let lanes = RowLanes::first(isa, x.count);
        let (wx, wy_lanes) = if let Some(phases) = phases {
            (
                phases.weight_lanes(isa, pos.fx),
                phases.weight_lanes(isa, pos.fy),
            )
        } else {
            let weights = |lanes: RowLanes<V>, first, frac| {
                lanes.keep().keep(kernel.weight_lanes(isa, first, frac))
            };
            (
                weights(lanes, x.first, pos.fx),
                weights(RowLanes::first(isa, y.count), y.first, pos.fy),
            )
        };
        Some(Self {
            first: USizeVec2::new(first_x, first_y),
            rows: y.count,
            wx,
            lanes,
            wy: wy_lanes.to_array(),
            weights: AxisSums::of_lanes(wx).window(AxisSums::of_lanes(wy_lanes)),
        })
    }

    /// The window's weight sums, as [`TapWindow::weights`] gives them for the same taps.
    ///
    /// [`TapWindow::weights`]: crate::registration::resample::tap_window::TapWindow::weights
    pub(crate) const fn weights(&self) -> WindowWeights {
        self.weights
    }

    #[inline(always)]
    pub(crate) fn total<S: Isa<F32 = V>>(&self, isa: S, plane: SourcePlane<'_>) -> f32 {
        let mut sum = isa.splat_f32(0.0);
        for (j, &wy) in self.wy[..self.rows].iter().enumerate() {
            let on_row = self.lanes.load(isa, plane.pixels, self.row(plane, j)) * self.wx;
            sum = on_row.mul_add(isa.splat_f32(wy), sum);
        }
        sum.reduce_sum()
    }

    #[inline(always)]
    const fn row(&self, plane: SourcePlane<'_>, j: usize) -> usize {
        (self.first.y + j) * plane.width + self.first.x
    }
}
