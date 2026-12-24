//! [`clipped_rms`]: the σ of zero-mean noise, whatever outliers lie in it.

use crate::noise::{CLIP_SIGMAS, K_SIGMA_RESPONSE};

/// The relative change of the clipped RMS that ends its passes: a tenth of the 0.1% the scatter of
/// a full sample leaves on it, and each pass moves it by under a tenth of the last.
const CLIP_TOLERANCE: f64 = 1e-4;
/// The lanes a pass sums in, fixed so that the sum has the same bits on every CPU.
const SUM_LANES: usize = 8;
/// A bound on the clip passes; the RMS of a normal settles in five.
const MAX_CLIP_PASSES: usize = 50;

/// The σ of the Gaussian noise in `values`, whose mean is 0: their RMS about 0, refitted on those
/// within 3 of it until it settles, over what that reads of a normal; `0` for no value.
///
/// A MAD would step: the differences of a mosaic of integers are integers, and so is their median
/// magnitude, which moves σ by 1.05 of the ADC's step at a time. The RMS moves with every
/// difference, a zero one too, as Siril takes a FITS image's noise (`quantize.c`).
pub(crate) fn clipped_rms(values: &[f32]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut rms = rms_within(values, f64::INFINITY);
    for _ in 0..MAX_CLIP_PASSES {
        let clipped = rms_within(values, CLIP_SIGMAS * rms);
        let settled = (rms - clipped).abs() <= CLIP_TOLERANCE * rms;
        rms = clipped;
        if settled {
            break;
        }
    }
    rms / K_SIGMA_RESPONSE
}

/// The RMS about 0 of the `values` within `reach` of it, of which there is one: no RMS is
/// above three times itself.
fn rms_within(values: &[f32], reach: f64) -> f64 {
    let mut lanes = [Squares::default(); SUM_LANES];
    let (chunks, rest) = values.as_chunks::<SUM_LANES>();
    let within = reach * reach;
    for chunk in chunks {
        for (lane, &value) in lanes.iter_mut().zip(chunk) {
            lane.add(value, within);
        }
    }
    for (lane, &value) in lanes.iter_mut().zip(rest) {
        lane.add(value, within);
    }
    let sum: f64 = lanes.iter().map(|lane| lane.sum).sum();
    let count: f64 = lanes.iter().map(|lane| lane.count).sum();
    (sum / count).sqrt()
}

/// One lane's squares: their sum, and how many it kept.
#[derive(Debug, Clone, Copy, Default)]
struct Squares {
    sum: f64,
    count: f64,
}

impl Squares {
    /// Take the square of `value` when it is at most `within`, with no branch.
    #[inline(always)]
    fn add(&mut self, value: f32, within: f64) {
        let square = f64::from(value) * f64::from(value);
        let kept = f64::from(u8::from(square <= within));
        self.sum += square * kept;
        self.count += kept;
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::SQRT_2;

    use crate::internals::test_rng::TestRng;
    use crate::noise::K_SIGMA_RESPONSE;
    use crate::noise::clipped_rms::clipped_rms;

    /// Of values of one magnitude the clip takes none, so they read it over the response; no value
    /// and none but zeros read 0.
    #[test]
    fn equal_magnitudes_read_what_they_are() {
        let read = clipped_rms(&[2.0, -2.0, 2.0, 2.0, -2.0, 2.0, -2.0, -2.0, 2.0]);
        let expected = 2.0 / K_SIGMA_RESPONSE;
        assert!((read / expected - 1.0).abs() < 1e-12, "{read}");
        assert_eq!(clipped_rms(&[]), 0.0);
        assert_eq!(clipped_rms(&[0.0; 8]), 0.0);
    }

    /// The noise of samples rounded to whole steps is the noise before them and the rounding's,
    /// `√(σ² + 1/12)`, at every σ, and their differences hold √2 of it: a MAD of the integer
    /// differences reads 1.048, 2.097 and 2.097 for the first three, from 21% under to 29% over.
    /// Over 200 000 independent pairs the RMS has a standard error of `σ/√(2n)`, 0.16%, and the
    /// rounding is uniform to better than 1e-3 from σ = 1 up. The bound is 0.6%.
    #[test]
    fn integer_noise_reads_what_it_is() {
        let mut rng = TestRng::new(41);
        for noise in [1.3f32, 1.6, 2.3, 3.5] {
            let mut sample = || (1000.0 + noise * rng.next_gaussian_f32()).round();
            let differences: Vec<f32> = (0..200_000).map(|_| sample() - sample()).collect();
            let truth = f64::from(noise * noise + 1.0 / 12.0).sqrt();
            let read = clipped_rms(&differences) / SQRT_2;
            assert!((read / truth - 1.0).abs() < 0.006, "{noise}: {read}");
        }
    }

    /// Stars and hits leave the estimate where it was: one value in fifty at 100σ, which raises the
    /// first RMS to 14σ, is out of the settled clip, so the rest read what they read alone, to the
    /// clip's tolerance.
    #[test]
    fn the_clip_drops_the_hits() {
        let mut rng = TestRng::new(43);
        let clean: Vec<f32> = (0..50_000).map(|_| rng.next_gaussian_f32()).collect();
        let mut hit = clean.clone();
        hit.extend([100.0; 500]);
        hit.extend([-100.0; 500]);
        let alone = clipped_rms(&clean);
        assert!((clipped_rms(&hit) - alone).abs() < 1e-4 * alone);
    }
}
