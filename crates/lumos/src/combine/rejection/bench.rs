//! The combine of one block of pixels, eight at a time, as each of the combine's tasks reduces its
//! share of a chunk: by a mean, a median, and under every rejection the configuration offers, over the 30
//! frames of the light preset's typical stack and the 300 of a long one. The samples are gathered
//! beforehand; the quality is what the standard planes read.

use std::array;
use std::hint::black_box;

use common::bench::{Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{Field, STACKED_LIGHTS};
use crate::combine::pixel_samples::{NoiseCols, PixelSamples};
use crate::combine::reducer::lane_reducer::{LaneReducer, ReducerScratch};
use crate::combine::reducer::rejected_mean::RejectedMean;
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::batch::ClipStart;
use crate::combine::rejection::scratch_buffers::ScratchBuffers;
use crate::combine::rejection::trim_config::TrimConfig;
use crate::combine::sample_lanes::{LANES, SampleLanes};
use crate::combine::stack_config::DEFAULT_MIN_SURVIVORS;
use crate::combine::stack_config::combine::Combine;
use crate::internals::test_rng::TestRng;
use common::USize2;

/// The pixels of a block: one 64 × 64 tile.
const BLOCK: USize2 = USize2::new(64, 64);

/// A full well's electrons, in which the samples' shot noise is counted.
const FULL_WELL_E: f32 = 50_000.0;

/// The read noise, in electrons.
const READ_NOISE_E: f32 = 3.0;

/// Every rejection the configuration offers, at the settings a user starts from, and its name.
pub(crate) fn rejections() -> [(&'static str, Rejection); 4] {
    [
        ("sigma_clip", Rejection::sigma_clip(3.0)),
        ("winsorized", Rejection::winsorized(3.0)),
        ("trim", Rejection::Trim(TrimConfig::default())),
        ("gesd", Rejection::gesd()),
    ]
}

pub(crate) fn atomic(c: &mut Criterion) {
    let mut group = Kind::Atomic.group(c, "combine/rejection", Scale::Micros);
    for frames in [STACKED_LIGHTS, 300] {
        group.throughput(Throughput::Elements((BLOCK.pixel_count() * frames) as u64));
        let combines = rejections().map(|(name, rejection)| {
            let combine = Combine::RejectedMean {
                rejection,
                small_n: None,
                trails: None,
            };
            (name, combine)
        });
        for (name, combine) in [("mean", Combine::Mean), ("median", Combine::Median)]
            .into_iter()
            .chain(combines)
        {
            group.bench_function(BenchmarkId::new(name, frames), |b| {
                let lanes = Block::of(frames).lanes();
                let mut scratch = ReducerScratch::default();
                scratch.fit(frames);
                let reducer = LaneReducer::new(
                    combine,
                    SampleQuality::Measured,
                    DEFAULT_MIN_SURVIVORS,
                    frames,
                );
                b.iter(|| {
                    for samples in &lanes {
                        let first = reducer.first(samples, [false; LANES], &mut scratch);
                        if let Some(screened) = &first.screened
                            && screened.cuts != [false; LANES]
                        {
                            let start = ClipStart {
                                medians: screened.medians,
                                units: screened.units,
                                waits: screened.cuts,
                                ranges: [0.0; LANES],
                            };
                            black_box(reducer.settle(
                                samples,
                                &start,
                                [false; LANES],
                                &mut scratch,
                            ));
                        }
                        black_box(first);
                    }
                });
            });
        }
        // The scalar reference of the batch clip, which takes the pixels it hands back.
        group.bench_function(BenchmarkId::new("sigma_clip_scalar", frames), |b| {
            let block = Block::of(frames);
            let mut scratch = ScratchBuffers::default();
            scratch.reserve(frames);
            let mut values = vec![0.0; frames];
            let reducer = RejectedMean {
                rejection: Rejection::sigma_clip(3.0),
                small_n: None,
                min_survivors: DEFAULT_MIN_SURVIVORS,
                quality: SampleQuality::Measured,
            }
            .reducer();
            b.iter(|| {
                for pixel in block.samples.chunks_exact(frames) {
                    values.copy_from_slice(pixel);
                    let samples = PixelSamples {
                        values: &mut values,
                        weights: &block.weights,
                        noise: Some(block.noise()),
                    };
                    black_box(reducer.reduce(samples, 0.0, &mut scratch));
                }
            });
        });
    }
}

/// A block's samples across a stack's frames, normalized, as the combine gathers them: each
/// pixel's level from a tile of a typical field that holds a star, each frame's sample of it off
/// by that frame's noise, and one sample in a hundred hit by a cosmic ray or a satellite. The
/// frames' sky variance differs by up to 10% either way, and their weights are its inverse, as
/// noise weighting gives them.
#[derive(Debug)]
struct Block {
    /// Pixel by pixel, each pixel's samples frame by frame.
    samples: Vec<f32>,
    weights: Vec<f32>,
    bg: Vec<f32>,
    sky: Vec<f32>,
    per_unit: Vec<f32>,
}

impl Block {
    fn of(frames: usize) -> Self {
        let tile = Field::Typical.tile(BLOCK.width);
        let read = READ_NOISE_E / FULL_WELL_E;
        let sky = 0.1;
        let bg: Vec<f32> = (0..frames)
            .map(|frame| (read * read + sky / FULL_WELL_E) * (0.9 + 0.05 * (frame % 5) as f32))
            .collect();
        let mut rng = TestRng::new(0xB10C);
        let mut samples = Vec::with_capacity(BLOCK.pixel_count() * frames);
        for &level in tile.pixels() {
            samples.extend(bg.iter().map(|&variance| {
                let sigma = (variance + (level - sky).max(0.0) / FULL_WELL_E).sqrt();
                let hit = if rng.next_f32() < 0.01 {
                    0.3 + 0.7 * rng.next_f32()
                } else {
                    0.0
                };
                level + sigma * rng.next_gaussian_f32() + hit
            }));
        }
        Self {
            samples,
            weights: bg.iter().map(|variance| 1.0 / variance).collect(),
            sky: vec![sky; frames],
            per_unit: vec![1.0 / FULL_WELL_E; frames],
            bg,
        }
    }

    /// The block's pixels, eight at a time, as the gather hands them over.
    fn lanes(&self) -> Vec<SampleLanes> {
        let frames = self.weights.len();
        self.samples
            .chunks_exact(LANES * frames)
            .map(|pixels| {
                let mut lanes = SampleLanes::default();
                lanes.fit(frames);
                lanes.counts = [frames; LANES];
                for idx in 0..frames {
                    lanes.values[idx] = array::from_fn(|lane| pixels[lane * frames + idx]);
                    lanes.weights[idx] = [self.weights[idx]; LANES];
                    lanes.noise.bg[idx] = [self.bg[idx]; LANES];
                    lanes.noise.sky[idx] = [self.sky[idx]; LANES];
                    lanes.noise.per_unit[idx] = [self.per_unit[idx]; LANES];
                }
                lanes
            })
            .collect()
    }

    fn noise(&self) -> NoiseCols<'_> {
        NoiseCols {
            bg: &self.bg,
            sky: &self.sky,
            per_unit: &self.per_unit,
        }
    }
}
