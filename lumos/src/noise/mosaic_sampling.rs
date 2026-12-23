//! [`MosaicSampling`]: the photosites of a sensor's frame a noise statistic samples.

use common::Libm;
use std::f32::consts::SQRT_2;

use arrayvec::ArrayVec;
use common::Buffer2;

use crate::image::cfa::cfa_type::CfaType;
use crate::image::flat_gain::FlatGain;
use crate::image::metadata::bg_split::BgSplit;
use crate::noise::binned_samples::BinnedSamples;
use crate::noise::{CLIP_SIGMAS, K_SIGMA_RESPONSE, bg_from_gain};
use common::USize2;
use glam::USizeVec2;

/// The photosites of a `size` frame under `cfa` a statistic samples: those of the rows
/// [`CfaType::sampled_rows`] takes for about `per_color` samples a color, less the pixels
/// `excluded` names.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MosaicSampling<E> {
    pub(crate) size: USize2,
    pub(crate) cfa: CfaType,
    pub(crate) excluded: E,
    pub(crate) per_color: usize,
}

/// A photosite and the nearest same-color photosite to its right.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pair {
    x: usize,
    neighbour: usize,
    y: usize,
    pub(crate) color: usize,
}

impl Pair {
    /// The photosite's sample less its neighbour's, in the `mosaic` sampled.
    pub(crate) fn difference(self, mosaic: &Buffer2<f32>) -> f32 {
        let row = mosaic.row(self.y);
        row[self.x] - row[self.neighbour]
    }

    /// The flat indices of the photosite and its neighbour in a frame of `width`.
    pub(crate) const fn idxs(self, width: usize) -> [usize; 2] {
        [self.y * width + self.x, self.y * width + self.neighbour]
    }

    /// The flat `gain` of the pair: the mean of its two photosites' gains.
    pub(crate) fn gain(self, gain: &FlatGain) -> f32 {
        let y = self.y as f32;
        f32::midpoint(
            gain.at(self.color, self.x as f32, y),
            gain.at(self.color, self.neighbour as f32, y),
        )
    }
}

impl<E: Fn(usize) -> bool> MosaicSampling<E> {
    pub(super) fn for_each_photosite(&self, mut visit: impl FnMut(usize, usize)) {
        let USize2 { width, .. } = self.size;
        for y in self.cfa.sampled_rows(self.size, self.per_color) {
            for x in 0..width {
                let idx = y * width + x;
                if !(self.excluded)(idx) {
                    visit(idx, self.cfa.slot_at(USizeVec2::new(x, y)));
                }
            }
        }
    }

    pub(super) fn photosite_counts(&self) -> [usize; 3] {
        let mut counts = [0; 3];
        self.for_each_photosite(|_, color| counts[color] += 1);
        counts
    }

    /// Every pair of a sampled photosite and the nearest same-color photosite to its right in its
    /// row; a pair touching an excluded pixel is skipped.
    pub(crate) fn for_each_pair(&self, mut visit: impl FnMut(Pair)) {
        let USize2 { width, .. } = self.size;
        for y in self.cfa.sampled_rows(self.size, self.per_color) {
            for x in 0..width {
                let color = self.cfa.slot_at(USizeVec2::new(x, y));
                // Every color recurs within a period on every row of its own.
                let Some(neighbour) = (x + 1..(x + 1 + CfaType::MAX_PERIOD).min(width))
                    .find(|&nx| self.cfa.slot_at(USizeVec2::new(nx, y)) == color)
                else {
                    continue;
                };
                if (self.excluded)(y * width + x) || (self.excluded)(y * width + neighbour) {
                    continue;
                }
                visit(Pair {
                    x,
                    neighbour,
                    y,
                    color,
                });
            }
        }
    }

    pub(super) fn pair_counts(&self) -> ArrayVec<usize, 3> {
        let mut counts: ArrayVec<usize, 3> = (0..self.cfa.color_count()).map(|_| 0).collect();
        self.for_each_pair(|pair| counts[pair.color] += 1);
        counts
    }

    /// The noise standard deviation of each color of `mosaic` over the pairs sampled, indexed by
    /// color, from differences of same-color neighbours. A color with fewer than two pairs reads
    /// `0`.
    ///
    /// A smoothing kernel on a mosaic mixes colors, so the multiresolution estimator does not
    /// apply. The difference of a photosite and the nearest same-color photosite to its right
    /// cancels any slowly changing signal and leaves the two noises, `√2·σ` for white noise; a clip
    /// takes out the stars and hits ([`sigma`]). A color recurs within
    /// [`CfaType::MAX_PERIOD`] photosites on every row that holds it, so the neighbour is at most
    /// six away.
    pub(crate) fn noise(&self, mosaic: &Buffer2<f32>) -> ArrayVec<f32, 3> {
        debug_assert_eq!(mosaic.size(), self.size, "the mosaic sampled");
        let mut differences: ArrayVec<Vec<f32>, 3> = self
            .pair_counts()
            .into_iter()
            .map(Vec::with_capacity)
            .collect();
        self.for_each_pair(|pair| {
            differences[pair.color].push(pair.difference(mosaic));
        });
        differences.iter().map(|color| sigma(color)).collect()
    }

    /// Each color's background under the flat `gain` divided `mosaic` by: [`Self::noise`] measured
    /// over each of the color's gain bins on its own, a pair at the mean of its two photosites'
    /// gain, and fitted by [`bg_from_gain::fit`]; unflattened, of [`Self::noise`], for a mosaic no
    /// flat divided.
    pub(crate) fn bgs(
        &self,
        mosaic: &Buffer2<f32>,
        gain: Option<&FlatGain>,
    ) -> ArrayVec<BgSplit, 3> {
        let Some(gain) = gain else {
            return self
                .noise(mosaic)
                .into_iter()
                .map(BgSplit::of_sigma)
                .collect();
        };
        debug_assert_eq!(mosaic.size(), self.size, "the mosaic sampled");
        let mut binned: ArrayVec<BinnedSamples<Vec<f32>>, 3> = self
            .pair_counts()
            .into_iter()
            .map(BinnedSamples::with_capacity)
            .collect();
        self.for_each_pair(|pair| {
            binned[pair.color].push(
                gain.bins(pair.color),
                pair.gain(gain),
                pair.difference(mosaic),
            );
        });
        binned
            .into_iter()
            .map(|color| {
                bg_from_gain::fit(
                    &color.measure(|differences| f64::from(sigma(differences)).libm_powi(2)),
                )
            })
            .collect()
    }

    /// The most bytes an estimate holds: every pair of every color, as [`Self::bgs`] holds them.
    pub(super) fn noise_heap_bytes(&self) -> usize {
        self.pair_counts()
            .into_iter()
            .map(BinnedSamples::<Vec<f32>>::heap_bytes)
            .sum()
    }
}

/// The relative change of the clipped RMS that ends its passes: a tenth of the 0.1% the scatter of
/// a full sample leaves on it, and each pass moves it by under a tenth of the last.
const CLIP_TOLERANCE: f64 = 1e-4;
/// The lanes a pass sums in, fixed so that the sum has the same bits on every CPU.
const SUM_LANES: usize = 8;
/// A bound on the clip passes; the RMS of a normal settles in five.
const MAX_CLIP_PASSES: usize = 50;

/// The white noise σ of `differences`, each the difference of two independent samples: their RMS
/// about 0, refitted on those within 3 of it until it settles, over what that reads of a normal;
/// `0` for fewer than two.
///
/// A MAD would step: the differences of a mosaic of integers are integers, and so is their median
/// magnitude, which moves σ by 1.05 of the ADC's step at a time. The RMS moves with every
/// difference, a zero one too, as Siril takes a FITS image's noise (`quantize.c`).
fn sigma(differences: &[f32]) -> f32 {
    if differences.len() < 2 {
        return 0.0;
    }
    let mut rms = rms_within(differences, f64::INFINITY);
    for _ in 0..MAX_CLIP_PASSES {
        let clipped = rms_within(differences, CLIP_SIGMAS * rms);
        let settled = (rms - clipped).abs() <= CLIP_TOLERANCE * rms;
        rms = clipped;
        if settled {
            break;
        }
    }
    (rms / K_SIGMA_RESPONSE / f64::from(SQRT_2)) as f32
}

/// The RMS about 0 of the `differences` within `reach` of it, of which there is one: no RMS is
/// above three times itself.
fn rms_within(differences: &[f32], reach: f64) -> f64 {
    let mut lanes = [Squares::default(); SUM_LANES];
    let (chunks, rest) = differences.as_chunks::<SUM_LANES>();
    let within = reach * reach;
    for chunk in chunks {
        for (lane, &difference) in lanes.iter_mut().zip(chunk) {
            lane.add(difference, within);
        }
    }
    for (lane, &difference) in lanes.iter_mut().zip(rest) {
        lane.add(difference, within);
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
    /// Take the square of `difference` when it is at most `within`, with no branch.
    #[inline(always)]
    fn add(&mut self, difference: f32, within: f64) {
        let square = f64::from(difference) * f64::from(difference);
        let kept = f64::from(u8::from(square <= within));
        self.sum += square * kept;
        self.count += kept;
    }
}

#[cfg(test)]
mod tests {
    use common::Buffer2;

    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::internals::test_rng::TestRng;
    use crate::math::statistics::subsample::MAX_STATISTIC_SAMPLES;
    use crate::noise::mosaic_sampling::{MosaicSampling, sigma};
    use common::USize2;

    /// The noise of samples rounded to whole steps is the noise before them and the rounding's,
    /// `√(σ² + 1/12)`, at every σ: a MAD of the integer differences reads 1.048, 2.097 and 2.097 for
    /// the first three, from 21% under to 29% over. Over 200 000 independent pairs the RMS has a standard error of
    /// `σ/√(2n)`, 0.16%, and the rounding is uniform to better than 1e-3 from σ = 1 up. The bound is
    /// 0.6%.
    #[test]
    fn integer_noise_reads_what_it_is() {
        let mut rng = TestRng::new(41);
        for noise in [1.3f32, 1.6, 2.3, 3.5] {
            let mut sample = || (1000.0 + noise * rng.next_gaussian_f32()).round();
            let differences: Vec<f32> = (0..200_000).map(|_| sample() - sample()).collect();
            let truth = (noise * noise + 1.0 / 12.0).sqrt();
            let read = sigma(&differences);
            assert!((read / truth - 1.0).abs() < 0.006, "{noise}: {read}");
        }
    }

    /// Stars and hits leave the estimate where it was: one difference in fifty at 100σ, which
    /// raises the first RMS to 14σ, is out of the settled clip, so the rest read what they read
    /// alone, to the clip's tolerance. No difference, one, and none but zeros read 0.
    #[test]
    fn the_clip_drops_the_hits() {
        let mut rng = TestRng::new(43);
        let clean: Vec<f32> = (0..50_000).map(|_| rng.next_gaussian_f32()).collect();
        let mut hit = clean.clone();
        hit.extend([100.0; 500]);
        hit.extend([-100.0; 500]);
        let alone = sigma(&clean);
        assert!((sigma(&hit) - alone).abs() < 1e-4 * alone);
        assert_eq!(sigma(&[]), 0.0);
        assert_eq!(sigma(&[3.0]), 0.0);
        assert_eq!(sigma(&[0.0; 8]), 0.0);
    }

    /// Each color of a Bayer mosaic reads its own noise, through a gradient the differences
    /// cancel. σ = 0.01 red, 0.02 green, 0.03 blue on a 512² mosaic: every row holds 255 pairs of
    /// each of its two colors, so red and blue keep 256 · 255 = 65 280 pairs each, green 130 560.
    /// At 43 690 samples a color the rows step by ⌊262 144 / 131 070⌋ = 2 periods, half the rows,
    /// where a step of 2 single rows would read no blue row at all: 32 640 pairs of red and blue.
    /// The clip keeps nearly all of a normal, whose RMS has a standard error of σ/√(2n), the pairs
    /// sharing photosites raising its variance by half: 3 of them is at most 1.44% of σ.
    #[test]
    fn each_bayer_color_reads_its_own_noise() {
        let size = USize2::new(512, 512);
        let rggb = Mosaic::Bayer(BayerPattern::Rggb);
        let sigmas = [0.01f32, 0.02, 0.03];
        let mut rng = TestRng::new(9);
        let mosaic = Buffer2::from_fn((512, 512), |at| {
            let color = rggb.slot_at(at);
            0.2 + 0.3 * (at.x as f32 / 512.0) + sigmas[color] * rng.next_gaussian_f32()
        });
        for per_color in [MAX_STATISTIC_SAMPLES, 43_690] {
            let sampling = MosaicSampling {
                size,
                cfa: rggb.into(),
                excluded: |_| false,
                per_color,
            };
            let estimates = sampling.noise(&mosaic);
            for (color, (&estimate, &sigma)) in estimates.iter().zip(&sigmas).enumerate() {
                assert!(
                    (estimate - sigma).abs() < 0.0144 * sigma,
                    "{per_color} a color, color {color}: {estimate}"
                );
            }
        }
    }
}
