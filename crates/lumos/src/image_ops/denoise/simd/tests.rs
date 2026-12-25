//! Every tier against the scalar rule.

use std::array;

use crate::image_ops::denoise::simd::{REACH, ShrinkRow, WINDOW};
use crate::internals::assertions::assert_close;
use crate::internals::simd_check::{SWEEP_WIDTHS, ScalarSimd, assert_simd_matches_scalar};
use ::simd::Kernel;

impl ShrinkRow<'_> {
    #[expect(
        clippy::imprecise_flops,
        reason = "the reference takes the kernel's steps, and a vector has no hypot"
    )]
    fn run_scalar(self) {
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

/// One coefficient by hand, in a window of its own: `w = 0.5` everywhere, so `E[w²] = 0.25`, and
/// with `s² = 0.09` the signal's spread is `√0.16 = 0.4` and the shrink `√3·0.09/0.4 = 0.3897114`.
/// A parent of 1.2 gives `r = 1.3` and keeps `0.9102886/1.3 = 0.7002220` of `w`; none gives
/// `r = 0.5` and keeps `0.1102886/0.5 = 0.2205772`. Half the strength takes half of the rest. A
/// noise above the window's energy keeps nothing.
#[test]
fn a_coefficient_shrinks_by_hand() {
    let (fine, smooth) = ([0.75f32; 9], [0.25f32; 9]);
    for (coarse, noise_variance, strength, expected) in [
        (-0.95f32, 0.09f32, 1.0f32, 2.0 - 0.5 * (1.0 - 0.700_222_0)),
        (0.25, 0.09, 1.0, 2.0 - 0.5 * (1.0 - 0.220_577_2)),
        (0.25, 0.09, 0.5, 2.0 - 0.25 * (1.0 - 0.220_577_2)),
        (-0.95, 0.3, 1.0, 1.5),
    ] {
        let mut out = [2.0f32; 9];
        ShrinkRow {
            fine: [&fine; WINDOW],
            smooth: [&smooth; WINDOW],
            coarse: &[coarse; 9],
            noise_variance,
            strength,
            energy: &mut [0.0; ShrinkRow::scratch_len(9)],
            out: &mut out,
        }
        .dispatch();
        for value in out {
            assert_close!(value, expected, 4.0 * f32::EPSILON);
        }
    }
}

#[test]
fn shrink_kernel_matches_scalar() {
    // A noise the shapes' layers stand above, one that takes all of them, and none.
    for noise_variance in [1e-6, 10.0, 0.0] {
        for strength in [1.0, 0.4] {
            assert_simd_matches_scalar(SWEEP_WIDTHS, |tier, shape, width| {
                let fine: [Vec<f32>; WINDOW] = array::from_fn(|row| shape.row(width, row));
                let smooth: [Vec<f32>; WINDOW] =
                    array::from_fn(|row| shape.row(width, WINDOW + row));
                let coarse = shape.row(width, 2 * WINDOW);
                let mut scalar = shape.row(width, 2 * WINDOW + 1);
                let mut simd = scalar.clone();
                let mut energy = vec![0.0; ShrinkRow::scratch_len(width)];
                let mut scalar_energy = energy.clone();
                ShrinkRow {
                    fine: fine.each_ref().map(Vec::as_slice),
                    smooth: smooth.each_ref().map(Vec::as_slice),
                    coarse: &coarse,
                    noise_variance,
                    strength,
                    energy: &mut scalar_energy,
                    out: &mut scalar,
                }
                .run_scalar();
                tier.run(ShrinkRow {
                    fine: fine.each_ref().map(Vec::as_slice),
                    smooth: smooth.each_ref().map(Vec::as_slice),
                    coarse: &coarse,
                    noise_variance,
                    strength,
                    energy: &mut energy,
                    out: &mut simd,
                });
                scalar.extend(scalar_energy);
                simd.extend(energy);
                ScalarSimd::new(scalar, simd)
            });
        }
    }
}
