use std::array;

use crate::combine::pixel_samples::{NoiseCols, PixelSamples};
use crate::combine::reducer::combined_sample::CombinedSample;
use crate::combine::reducer::lane_reducer::{FirstPass, LaneReducer, ReducerScratch};
use crate::combine::reducer::rejected_mean::{RejectedMean, mean_of_all};
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::batch::{BatchClip, ClipStart, Screened};
use crate::combine::rejection::rejection_scale::RejectionScale;
use crate::combine::rejection::sigma_bounds::SigmaBounds;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;
use crate::combine::sample_lanes::{LANES, Lanes, SampleLanes};
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::small_n::SmallN;
use crate::combine::stack_config::trail_growth::TrailGrowth;
use crate::internals::test_rng::TestRng;
use crate::math::statistics;

/// One pixel's samples, packed, as the scalar reducer takes them.
#[derive(Debug, Clone, Default)]
struct Pixel {
    values: Vec<f32>,
    weights: Vec<f32>,
    bg: Vec<f32>,
    sky: Vec<f32>,
    per_unit: Vec<f32>,
}

impl Pixel {
    fn samples(&mut self) -> PixelSamples<'_> {
        PixelSamples {
            values: &mut self.values,
            weights: &self.weights,
            noise: Some(NoiseCols {
                bg: &self.bg,
                sky: &self.sky,
                per_unit: &self.per_unit,
            }),
        }
    }
}

/// What the samples of a scene are.
#[derive(Debug, Clone, Copy)]
enum Scene {
    /// Gaussian noise of a σ of each frame's own, one in eight a hit up to 40σ either way.
    Noise,
    /// As `Noise` over a level of 1000, whose f32 step the noise is below.
    Coarse,
    /// Four values alone, 0 of either sign among them.
    Ties,
    /// The least and the largest f32, subnormals and zeros.
    Extremes,
}

/// `frames` frames at eight pixels, a share `present` of which cover each, with weights and
/// noise of their own; the pixels beside, packed.
fn scene(
    scene: Scene,
    frames: usize,
    present: f32,
    rng: &mut TestRng,
) -> (SampleLanes, Vec<Pixel>) {
    let mut lanes = SampleLanes::default();
    lanes.fit(frames);
    lanes.counts = [0; LANES];
    let mut pixels = vec![Pixel::default(); LANES];
    for idx in 0..frames {
        let sigma = 0.5 + 0.25 * (idx % 5) as f32;
        for (lane, pixel) in pixels.iter_mut().enumerate() {
            let bg = sigma * sigma * (1.0 + 0.1 * lane as f32);
            let (sky, per_unit) = (0.25 * lane as f32, 0.125 * (idx % 3) as f32);
            let noise = sigma * rng.next_gaussian_f32();
            let pick = |values: [f32; 4], at: f32| {
                values[[0.25, 0.5, 0.75].iter().filter(|&&step| at >= step).count()]
            };
            let draw = rng.next_f32();
            let hit = if draw < 0.125 {
                40.0 * (rng.next_f32() - 0.5)
            } else {
                0.0
            };
            let value = match scene {
                Scene::Noise => noise + hit,
                Scene::Coarse => 1000.0 + 1e-5 * (noise + hit),
                Scene::Ties => pick([-0.0, 0.0, 1.0, 8.0], draw),
                Scene::Extremes => {
                    pick([f32::MIN_POSITIVE / 4.0, 0.0, f32::MAX / 4.0, -1e30], draw)
                }
            };
            if rng.next_f32() >= present {
                lanes.values[idx][lane] = f32::INFINITY;
                continue;
            }
            // One frame in seven weighs nothing.
            let weight = if idx % 7 == 6 { 0.0 } else { 1.0 / bg };
            lanes.values[idx][lane] = value;
            lanes.weights[idx][lane] = weight;
            lanes.noise.bg[idx][lane] = bg;
            lanes.noise.sky[idx][lane] = sky;
            lanes.noise.per_unit[idx][lane] = per_unit;
            lanes.counts[lane] += 1;
            pixel.values.push(value);
            pixel.weights.push(weight);
            pixel.bg.push(bg);
            pixel.sky.push(sky);
            pixel.per_unit.push(per_unit);
        }
    }
    (lanes, pixels)
}

fn bits(sample: &CombinedSample) -> ([u32; 4], bool, [usize; 2]) {
    (
        [
            sample.value,
            sample.weight,
            sample.inverse_variance,
            sample.dispersion,
        ]
        // Every NaN is one answer, nothing measured, and so is a zero of either sign, which tied
        // zeros put in the middle in either order.
        .map(|figure| {
            if figure.is_nan() {
                f32::NAN
            } else {
                figure + 0.0
            }
            .to_bits()
        }),
        sample.small_n_fallback,
        [sample.rejected.low, sample.rejected.high],
    )
}

/// `reducer`'s reductions of `lanes`, the medians around each pixel ranging over `ranges`, those its
/// first pass settles taken from it, as the combine takes them, and by frame the pixels whose sample
/// of it was cut above the band, of those `bounded` names where `reducer` marks no other.
fn reduced(
    reducer: &LaneReducer,
    lanes: &SampleLanes,
    bounded: [bool; LANES],
    ranges: Lanes,
    scratch: &mut ReducerScratch,
) -> ([CombinedSample; LANES], Vec<u8>) {
    let FirstPass {
        mut samples,
        screened,
    } = reducer.first(lanes, bounded, scratch);
    let mut cut_high = scratch.cut_high.clone();
    if let Some(Screened {
        medians,
        units,
        cuts,
    }) = screened
    {
        let start = ClipStart {
            medians,
            units,
            waits: cuts,
            ranges,
        };
        let settled = reducer.settle(lanes, &start, bounded, scratch);
        for lane in (0..LANES).filter(|&lane| cuts[lane]) {
            samples[lane] = settled[lane];
        }
        for (cut_high, &settled) in cut_high.iter_mut().zip(&scratch.cut_high) {
            *cut_high |= settled;
        }
    }
    (samples, cut_high)
}

/// A pixel reduced on its own.
#[derive(Debug)]
struct Alone {
    sample: CombinedSample,
    /// The gather positions of the samples cut above the band.
    cut_poss: Vec<u32>,
}

impl Alone {
    const fn uncut(sample: CombinedSample) -> Self {
        Self {
            sample,
            cut_poss: Vec::new(),
        }
    }
}

/// The tolerance `rejection` gives a pixel of `samples` around which the medians range over
/// `range`.
fn tolerance_floor(rejection: Rejection, samples: &PixelSamples<'_>, range: f32) -> f32 {
    let Rejection::SigmaClip(config) = rejection else {
        return 0.0;
    };
    let count = samples.values.len();
    let median = statistics::median_mut(&mut samples.values.to_vec());
    let noise = samples.noise.expect("a scene states its noise");
    let variance_sum = (0..count).map(|idx| noise.variance_at(idx, median)).sum();
    BatchClip::new(config, count).tolerance_floor(range, variance_sum, count)
}

/// Eight pixels at once come out as each does alone, to the bit: every combine, over every mix of
/// samples a pixel may lack, ties, zeros of either sign, and values at both ends of f32, with and
/// without structure around it. The samples cut above the band are the same too, and with no trails to
/// grow, those of the bounded pixels alone.
#[test]
fn eight_pixels_reduce_as_each_does_alone() {
    let clip = |scale, sigma: SigmaBounds, max_iterations| {
        Rejection::SigmaClip(SigmaClipConfig {
            sigma,
            max_iterations,
            scale,
            ..SigmaClipConfig::DEFAULT
        })
    };
    let lopsided = SigmaBounds {
        low: 3.0,
        high: 1.5,
    };
    let rejections = [
        (
            clip(RejectionScale::Robust, SigmaBounds::symmetric(2.0), 3),
            3,
        ),
        (clip(RejectionScale::Robust, lopsided, 1), 1),
        (
            clip(RejectionScale::CcdModel, SigmaBounds::symmetric(1.0), 5),
            3,
        ),
        (clip(RejectionScale::CcdModel, lopsided, 2), 1),
        (Rejection::winsorized(2.0), 3),
        (Rejection::trim(20.0), 1),
        (Rejection::gesd(), 3),
    ];
    let mut rng = TestRng::new(0x01A9E5);
    let mut scratch = ReducerScratch::default();
    let mut rejected = 0;
    for kind in [Scene::Noise, Scene::Coarse, Scene::Ties, Scene::Extremes] {
        for frames in [1, 2, 3, 4, 5, 8, 11, 16, 30] {
            scratch.fit(frames);
            for present in [1.0, 0.7, 0.2] {
                let (lanes, pixels) = scene(kind, frames, present, &mut rng);
                for quality in [SampleQuality::Measured, SampleQuality::ValueOnly] {
                    let label = format!("{kind:?} {frames} {present} {quality:?}");
                    let check = |combine: Combine,
                                 min_survivors,
                                 ranges: Lanes,
                                 scratch: &mut ReducerScratch,
                                 alone: &mut dyn FnMut(usize, PixelSamples<'_>) -> Alone| {
                        let reducer = LaneReducer::new(combine, quality, min_survivors, frames);
                        let unbounded = [false; LANES];
                        let (together, cut_high) =
                            reduced(&reducer, &lanes, unbounded, ranges, scratch);
                        if let Combine::RejectedMean {
                            rejection, small_n, ..
                        } = combine
                        {
                            let without_trails = Combine::RejectedMean {
                                rejection,
                                small_n,
                                trails: None,
                            };
                            let reducer =
                                LaneReducer::new(without_trails, quality, min_survivors, frames);
                            let even = array::from_fn(|lane| lane % 2 == 0);
                            let (_, of_bounded) = reduced(&reducer, &lanes, even, ranges, scratch);
                            let of_even: Vec<u8> =
                                cut_high.iter().map(|cut| cut & 0b0101_0101).collect();
                            assert_eq!(of_bounded, of_even, "{label} {combine:?}");
                        }
                        let mut taken = 0;
                        for (lane, pixel) in pixels.iter().enumerate() {
                            let mut pixel = pixel.clone();
                            let Alone {
 sample: alone, mut cut_poss } = if pixel.values.is_empty() {
                                Alone::uncut(CombinedSample::uncovered())
                            } else {
                                alone(lane, pixel.samples())
                            };
                            assert_eq!(
                                bits(&together[lane]),
                                bits(&alone),
                                "{label} {combine:?} at {lane}: {pixel:?}"
                            );
                            cut_poss.sort_unstable();
                            let there = lanes.values.iter().zip(&cut_high);
                            let cut: Vec<u32> = (0u32..)
                                .zip(there.filter(|(values, _)| values[lane] < f32::INFINITY))
                                .filter(|(_, (_, cut_high))| (*cut_high >> lane) & 1 == 1)
                                .map(|(pos, _)| pos)
                                .collect();
                            assert_eq!(cut, cut_poss, "{label} {combine:?} at {lane}");
                            taken += alone.rejected.low + alone.rejected.high;
                        }
                        taken
                    };
                    let flat = [0.0; LANES];
                    check(Combine::Mean, 1, flat, &mut scratch, &mut |_, samples| {
                        Alone::uncut(mean_of_all(&samples, quality))
                    });
                    check(Combine::Median, 1, flat, &mut scratch, &mut |_, samples| {
                        let weight = samples
                            .weights
                            .iter()
                            .map(|&weight| f64::from(weight))
                            .sum();
                        let median = statistics::median_mut(samples.values);
                        Alone::uncut(CombinedSample::of_median(median, weight, quality))
                    });
                    for (rejection, min_survivors) in rejections {
                        for small_n in [None, Some(SmallN::median_below(4))] {
                            let combine = Combine::RejectedMean {
                                rejection,
                                small_n,
                                trails: Some(TrailGrowth::DEFAULT),
                            };
                            let reducer = RejectedMean {
                                rejection,
                                small_n,
                                min_survivors,
                                quality,
                            }
                            .reducer();
                            let structured = array::from_fn(|lane| 2.0 * lane as f32);
                            for ranges in [flat, structured] {
                                let mut buffers = ReducerScratch::default().buffers;
                                rejected += check(
                                    combine,
                                    min_survivors,
                                    ranges,
                                    &mut scratch,
                                    &mut |lane, samples| {
                                        let tolerance =
                                            tolerance_floor(rejection, &samples, ranges[lane]);
                                        let count = samples.values.len();
                                        let sample =
                                            reducer.reduce(samples, tolerance, &mut buffers);
                                        let high = sample.rejected.high;
                                        let cut_poss = if high > 0 {
                                            buffers.sorted.poss()[count - high..].to_vec()
                                        } else {
                                            Vec::new()
                                        };
                                        Alone { sample, cut_poss }
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        rejected > 10_000,
        "the scenes give the clips work: {rejected}"
    );
}
