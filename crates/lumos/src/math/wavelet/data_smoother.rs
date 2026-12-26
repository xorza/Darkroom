//! The starlet's smoothing of a plane that holds fills.

use common::{Buffer2, USize2, par};
use rayon::prelude::*;

use crate::math::wavelet;

/// The pixels a task normalizes at a time.
const BLOCK: usize = 1 << 14;

/// The starlet's smoothing over the pixels that hold data: normalized convolution (Knutsson and
/// Westin, CVPR 1993), so that a fill spreads into no pixel beside it.
#[derive(Debug)]
pub(crate) struct DataSmoother {
    /// 1 at data, 0 at a fill.
    mask: Buffer2<f32>,
    /// The mask smoothed at the step in work.
    weight: Buffer2<f32>,
}

impl DataSmoother {
    pub(crate) fn new(size: USize2, is_fill: impl Fn(usize) -> bool + Sync) -> Self {
        let mut mask = Buffer2::new_default(size);
        par::chunks_mut(mask.pixels_mut(), BLOCK)
            .enumerate()
            .for_each(|(block, mask)| {
                for (mask, idx) in mask.iter_mut().zip(block * BLOCK..) {
                    *mask = if is_fill(idx) { 0.0 } else { 1.0 };
                }
            });
        Self {
            mask,
            weight: Buffer2::new_default(size),
        }
    }

    /// Set `plane` to 0 at the fills, which [`Self::smooth`] asks of its input.
    pub(crate) fn zero_fills(&self, plane: &mut Buffer2<f32>) {
        par::chunks_mut(plane.pixels_mut(), BLOCK)
            .zip(par::chunks(self.mask.pixels(), BLOCK))
            .for_each(|(plane, mask)| {
                for (value, &mask) in plane.iter_mut().zip(mask) {
                    *value = if mask == 0.0 { 0.0 } else { *value };
                }
            });
    }

    /// `S(src)/S(mask)` at data, 0 at a fill; `S` is [`wavelet::atrous_smooth`] at hole spacing
    /// `step`. A pixel's own share, `(6/16)²`, keeps the weight at data over 0.
    pub(crate) fn smooth(&mut self, src: &Buffer2<f32>, dst: &mut Buffer2<f32>, step: usize) {
        wavelet::atrous_smooth(&self.mask, &mut self.weight, step);
        wavelet::atrous_smooth(src, dst, step);
        par::chunks_mut(dst.pixels_mut(), BLOCK)
            .zip(par::chunks(self.weight.pixels(), BLOCK))
            .zip(par::chunks(self.mask.pixels(), BLOCK))
            .for_each(|((dst, weight), mask)| {
                for ((value, &weight), &mask) in dst.iter_mut().zip(weight).zip(mask) {
                    *value = if mask == 0.0 { 0.0 } else { *value / weight };
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use crate::math::wavelet::data_smoother::*;

    /// A plane of 0.25 beside fills stays 0.25 at data, whatever the fills held, and each fill reads
    /// 0. The value's smooth and the weight's round alike, 0.25 being a power of two, so the bound
    /// of 8ε is wide. Where no fill is in reach the smooth is the plain one, bit for bit, as the
    /// taps of a whole mask sum to 1 exactly.
    #[test]
    fn fills_stay_out_of_the_data_beside_them() {
        let size = USize2::new(40, 24);
        let is_fill = |idx: usize| idx % size.width < 11 || idx == 5 * size.width + 30;
        for step in [1, 2, 4] {
            let mut data = DataSmoother::new(size, is_fill);
            let mut flat = Buffer2::new_filled(size, 0.25);
            flat[(3, 3)] = 0.9;
            data.zero_fills(&mut flat);
            let mut smooth = Buffer2::new_default(size);
            data.smooth(&flat, &mut smooth, step);
            for (idx, &value) in smooth.pixels().iter().enumerate() {
                if is_fill(idx) {
                    assert_eq!(value, 0.0, "step {step}, fill {idx}");
                } else {
                    assert!(
                        (value - 0.25).abs() <= 8.0 * f32::EPSILON * 0.25,
                        "step {step}, pixel {idx}: {value}"
                    );
                }
            }
        }

        let ramp = Buffer2::from_fn(size, |at| (at.x * at.y) as f32 / 1000.0);
        let mut plain = Buffer2::new_default(size);
        wavelet::atrous_smooth(&ramp, &mut plain, 2);
        let mut data = DataSmoother::new(size, |_| false);
        let mut smooth = Buffer2::new_default(size);
        data.smooth(&ramp, &mut smooth, 2);
        assert_eq!(smooth.pixels(), plain.pixels());
    }
}
