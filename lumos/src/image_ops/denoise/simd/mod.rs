//! One row of [`Threshold::Bivariate`](crate::image_ops::denoise::Threshold::Bivariate) as a vector
//! kernel.

use simd::{F32_LANES, F32x8, Isa, Kernel, Mask8};

use crate::math::wavelet;

/// The side in pixels of the window a coefficient's local energy is read over: Şendur and
/// Selesnick's 7 × 7.
pub(super) const WINDOW: usize = 7;
const REACH: usize = WINDOW / 2;

/// Takes from `out` the noise one row of a detail layer holds.
///
/// A coefficient `w = fine − smooth` with its parent `p = smooth − coarse`, the next layer's at the
/// same pixel, keeps the share `max(r − √3·s²/σ_w, 0)/r` of itself, where `r = √(w² + p²)`, `s` is
/// the noise and `σ_w = √max(E[w²] − s², 0)` the signal's own spread over the window.
#[derive(Debug)]
pub(super) struct ShrinkRow<'a> {
    /// The rows of the window's height about the row, of the layer's fine and smooth planes.
    pub(super) fine: [&'a [f32]; WINDOW],
    pub(super) smooth: [&'a [f32]; WINDOW],
    /// The next smooth's row; the layer's own smooth's gives a parent of 0.
    pub(super) coarse: &'a [f32],
    /// `s²`.
    pub(super) noise_variance: f32,
    pub(super) strength: f32,
    /// A row's column energies with [`REACH`] more at each end, [`Self::scratch_len`] long.
    pub(super) energy: &'a mut [f32],
    pub(super) out: &'a mut [f32],
}

impl ShrinkRow<'_> {
    pub(super) const fn scratch_len(width: usize) -> usize {
        width + 2 * REACH
    }

    /// The window's energies past the row's ends, mirrored as the transform mirrors its samples.
    #[inline(always)]
    fn mirror_ends(energy: &mut [f32], width: usize) {
        for step in 1..=REACH {
            let (before, after) = (-(step as isize), (width + step - 1) as isize);
            energy[REACH - step] = energy[REACH + wavelet::reflect(before, width as isize)];
            energy[REACH + width + step - 1] =
                energy[REACH + wavelet::reflect(after, width as isize)];
        }
    }
}

impl Kernel for ShrinkRow<'_> {
    type Output = ();

    #[inline(always)]
    fn run<S: Isa>(self, isa: S) {
        let Self {
            fine,
            smooth,
            coarse,
            noise_variance,
            strength,
            energy,
            out,
        } = self;
        let width = out.len();
        debug_assert_eq!(energy.len(), Self::scratch_len(width));
        debug_assert!(fine.iter().all(|row| row.len() == width));
        debug_assert!(smooth.iter().all(|row| row.len() == width));
        debug_assert_eq!(coarse.len(), width);
        for x in (0..width).step_by(F32_LANES) {
            let len = F32_LANES.min(width - x);
            let mut sum = isa.splat_f32(0.0);
            for (fine, smooth) in fine.iter().zip(&smooth) {
                let w = isa.load_f32_partial(&fine[x..x + len])
                    - isa.load_f32_partial(&smooth[x..x + len]);
                sum = sum + w * w;
            }
            sum.store_partial(&mut energy[REACH + x..REACH + x + len]);
        }
        Self::mirror_ends(energy, width);

        let zero = isa.splat_f32(0.0);
        let share = isa.splat_f32(1.0 / (WINDOW * WINDOW) as f32);
        let variance = isa.splat_f32(noise_variance);
        let shrink = isa.splat_f32(3.0f32.sqrt() * noise_variance);
        let strength = isa.splat_f32(strength);
        for x in (0..width).step_by(F32_LANES) {
            let len = F32_LANES.min(width - x);
            let mut sum = zero;
            for column in 0..WINDOW {
                sum = sum + isa.load_f32_partial(&energy[x + column..x + column + len]);
            }
            let signal = (sum * share - variance).max(zero).sqrt();
            let at = isa.load_f32_partial(&smooth[REACH][x..x + len]);
            let w = isa.load_f32_partial(&fine[REACH][x..x + len]) - at;
            let parent = at - isa.load_f32_partial(&coarse[x..x + len]);
            let r = (w * w + parent * parent).sqrt();
            let kept = r.lanes_gt(zero).keep((r - shrink / signal).max(zero) / r);
            let removed = strength * (w - w * kept);
            (isa.load_f32_partial(&out[x..x + len]) - removed).store_partial(&mut out[x..x + len]);
        }
    }
}

#[cfg(test)]
mod internals {
    use crate::image_ops::denoise::simd::{REACH, ShrinkRow, WINDOW};

    impl ShrinkRow<'_> {
        #[expect(
            clippy::imprecise_flops,
            reason = "the reference takes the kernel's steps, and a vector has no hypot"
        )]
        pub(super) fn run_scalar(self) {
            let width = self.out.len();
            let layer = |row: usize, x: usize| self.fine[row][x] - self.smooth[row][x];
            for x in 0..width {
                self.energy[REACH + x] = (0..WINDOW).fold(0.0, |sum, row| {
                    let w = layer(row, x);
                    sum + w * w
                });
            }
            Self::mirror_ends(self.energy, width);
            for x in 0..width {
                let sum = (0..WINDOW).fold(0.0, |sum, column| sum + self.energy[x + column]);
                let mean = sum * (1.0 / (WINDOW * WINDOW) as f32);
                let signal = (mean - self.noise_variance).max(0.0).sqrt();
                let w = layer(REACH, x);
                let parent = self.smooth[REACH][x] - self.coarse[x];
                let r = (w * w + parent * parent).sqrt();
                let kept = if r > 0.0 {
                    (r - 3.0f32.sqrt() * self.noise_variance / signal).max(0.0) / r
                } else {
                    0.0
                };
                self.out[x] -= self.strength * (w - w * kept);
            }
        }
    }
}

#[cfg(test)]
mod tests;
