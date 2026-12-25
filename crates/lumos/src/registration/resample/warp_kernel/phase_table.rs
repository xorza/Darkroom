//! [`PhaseTable`]: a kernel's weights at every phase of a warp, for the windows of one vector an
//! axis.

use simd::{F32_LANES, F32x8, Isa, Kernel};

use crate::registration::resample::warp_kernel::{TapRange, WarpKernel};

/// Phases a source pixel is split into, the resolution of the Lanczos table itself: unstretched,
/// each row holds the table's own entries, and a line between two rows is the table's own.
const PHASES: usize = 4096;

/// The weights of a Lanczos kernel's taps at [`PHASES`] + 1 fractions, read by a line between two.
///
/// Speed alone: a pixel reads two rows an axis where the kernel's own table takes sixteen reads.
#[derive(Debug)]
pub(crate) struct PhaseTable {
    /// Every tap a window can hold at any fraction; one past the reach weighs zero.
    taps: TapRange,
    rows: Vec<[f32; F32_LANES]>,
}

impl PhaseTable {
    /// `None` for a kernel whose weights are read straight from their formula, and for one of more
    /// than a vector of taps.
    pub(crate) fn of(kernel: &WarpKernel) -> Option<Self> {
        let taps = kernel.widest_taps();
        if !kernel.reads_table() || taps.count > F32_LANES {
            return None;
        }
        Some(Self {
            taps,
            rows: PhaseRows {
                kernel,
                first: taps.first,
            }
            .dispatch(),
        })
    }

    pub(crate) const fn taps(&self) -> TapRange {
        self.taps
    }

    /// The weights of [`Self::taps`] for a sample `frac` past its cell, zero in the lanes past
    /// them.
    #[inline(always)]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a fraction in [0, 1] times the phase count, cut to its whole part"
    )]
    pub(crate) fn weight_lanes<S: Isa>(&self, isa: S, frac: f32) -> S::F32 {
        let pos = frac * PHASES as f32;
        let below = (pos as usize).min(PHASES - 1);
        let low = isa.load_f32(&self.rows[below]);
        let high = isa.load_f32(&self.rows[below + 1]);
        (high - low).mul_add(isa.splat_f32(pos - below as f32), low)
    }
}

#[derive(Debug)]
struct PhaseRows<'a> {
    kernel: &'a WarpKernel,
    first: i32,
}

impl Kernel for PhaseRows<'_> {
    type Output = Vec<[f32; F32_LANES]>;

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) -> Self::Output {
        (0..=PHASES)
            .map(|phase| {
                let frac = phase as f32 / PHASES as f32;
                self.kernel.weight_lanes(isa, self.first, frac).to_array()
            })
            .collect()
    }
}

#[cfg(test)]
mod test_internals {
    use crate::registration::resample::warp_kernel::phase_table::PhaseTable;

    impl PhaseTable {
        pub(crate) const fn heap_bytes(&self) -> usize {
            size_of_val(self.rows.as_slice())
        }
    }
}
