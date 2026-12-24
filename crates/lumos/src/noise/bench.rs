//! The noise estimators on whole frames, and the gain binning they share: a frame's samples
//! binned one by one, then grouped and measured bin by bin.

use std::cell::OnceCell;
use std::hint::black_box;

use common::Buffer2;
use common::bench::{self, Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::fixture;
use crate::image::flat_gain::gain_bins::GainBins;
use crate::noise::binned_samples::BinnedSamples;
use crate::noise::mrs_noise::{NoisePlane, PixelGains};
use common::USize2;

/// One tile of the MRS grid, and a frame the 4 × 4 grid covers in part.
const SIDES: [usize; 2] = [1_024, 4_096];
/// The samples one gain-binned estimate measures at most.
const SAMPLES: usize = 1_000_000;
const GAINS: usize = 4_096;

pub(crate) fn atomic(c: &mut Criterion) {
    let mut group = Kind::Atomic.group(c, "noise", Scale::Micros);
    group.throughput(Throughput::Elements(GAINS as u64));
    group.bench_function(BenchmarkId::new("gain_bin", GAINS), |b| {
        let bins = GainBins::of(&mut vignette(GAINS));
        let gains = vignette(GAINS);
        b.iter(|| {
            black_box(&gains)
                .iter()
                .map(|&gain| bins.bin(gain))
                .sum::<usize>()
        });
    });
    group.finish();

    let mut group = Kind::Atomic.group(c, "noise/frame", Scale::Millis);
    group.throughput(Throughput::Elements(SAMPLES as u64));
    group.bench_function(BenchmarkId::new("binned_measure", SAMPLES), |b| {
        let samples = fixture::sky(SAMPLES, 4);
        let gains = vignette(SAMPLES);
        let bins = GainBins::of(&mut gains.clone());
        b.iter_batched(
            || {
                let mut binned = BinnedSamples::with_capacity(SAMPLES);
                for (&sample, &gain) in samples.iter().zip(&gains) {
                    binned.push(&bins, gain, sample);
                }
                binned
            },
            |binned| binned.measure(|run| run.iter().map(|&v| f64::from(v * v)).sum::<f64>()),
            bench::fresh_copies(SAMPLES * (size_of::<f32>() + size_of::<u8>())),
        );
    });
    for side in SIDES {
        let size = USize2::new(side, side);
        let plane = OnceCell::new();
        let plane = || {
            plane.get_or_init(|| Buffer2::new((side, side), fixture::sky(size.pixel_count(), 5)))
        };
        group.throughput(Throughput::Elements(size.pixel_count() as u64));
        group.bench_function(BenchmarkId::new("mrs_estimate", side), |b| {
            let plane = plane();
            b.iter(|| {
                NoisePlane {
                    samples: black_box(plane),
                    excluded: |_| false,
                }
                .sigma()
            });
        });
        group.bench_function(BenchmarkId::new("mrs_estimate_split", side), |b| {
            let plane = plane();
            let gains = vignette(size.pixel_count());
            let bins = GainBins::of(&mut gains.clone());
            b.iter(|| {
                NoisePlane {
                    samples: black_box(plane),
                    excluded: |_| false,
                }
                .bg(Some(PixelGains {
                    gain: |idx| gains[idx],
                    bins: &bins,
                }))
            });
        });
    }
    group.finish();
}

/// `len` flat gains rising from 1 at the first sample to 1.3 at the last, as a vignette spreads
/// them.
fn vignette(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| 1.0 + 0.3 * i as f32 / len as f32)
        .collect()
}
