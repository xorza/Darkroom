use std::array;

use simd::IsaTier;

use crate::combine::reducer::sample_lanes::{LANES, Lanes, NoiseLanes};
use crate::combine::rejection::batch::BatchClip;
use crate::combine::rejection::batch::simd::{Band, Cut, Middles, Residual, Sort, Standardize};
use crate::combine::rejection::batch::sort_network::{MedianNetwork, SortNetwork};
use crate::combine::rejection::sigma_bounds::SigmaBounds;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;

/// Eleven frames at eight pixels whose samples are of every kind a clip meets: ordinary, tied, zero
/// of either sign, subnormal, the largest, and absent or cut at either end.
fn columns() -> Vec<Lanes> {
    let kinds = [
        1.0,
        -2.5,
        0.0,
        -0.0,
        1.0,
        f32::MIN_POSITIVE / 8.0,
        f32::MAX,
        -f32::MAX,
        f32::INFINITY,
        f32::NEG_INFINITY,
        3.25,
    ];
    (0..kinds.len())
        .map(|idx| array::from_fn(|lane| kinds[(idx * (lane + 1) + lane) % kinds.len()]))
        .collect()
}

fn noise(frames: usize) -> NoiseLanes {
    let column = |scale: f32| -> Vec<Lanes> {
        (0..frames)
            .map(|idx| array::from_fn(|lane| scale * (1 + idx * 3 + lane) as f32))
            .collect()
    };
    NoiseLanes {
        bg: column(0.125),
        sky: column(0.0625),
        per_unit: column(0.03125),
    }
}

fn bits(columns: &[Lanes]) -> Vec<[u32; LANES]> {
    columns.iter().map(|row| row.map(f32::to_bits)).collect()
}

/// Every step of a clip gives the same bits on each tier the CPU has as on the portable one, the
/// special values of its samples included.
#[test]
fn every_tier_clips_to_the_same_bits() {
    let samples = columns();
    let frames = samples.len();
    let noise = noise(frames);
    let median = MedianNetwork::of_count(frames);
    let sort = SortNetwork::of_count(frames);
    let steps = |tier: IsaTier| {
        let mut out: Vec<Vec<[u32; LANES]>> = Vec::new();
        let mut work = samples.clone();
        out.push(bits(&tier.run(Middles {
            values: &samples,
            network: &median,
            work: &mut work,
        })));
        out.push(bits(&work));
        for residual in [Residual::Magnitude, Residual::Signed] {
            let mut ratios = samples.clone();
            let mut residuals = samples.clone();
            let summary = tier.run(Standardize {
                values: &samples,
                noise: &noise,
                centre: array::from_fn(|lane| 0.5 * lane as f32),
                resolution: [1e-7; LANES],
                residual,
                ratios: &mut ratios,
                residuals: &mut residuals,
            });
            out.push(bits(&[summary.least_sigma, summary.variance_sum]));
            out.push(bits(&ratios));
            tier.run(Sort {
                columns: &mut residuals,
                network: &sort,
            });
            out.push(bits(&residuals));
            let mut band = Band::OPEN;
            for lane in 0..LANES - 1 {
                let bounds = SigmaBounds {
                    low: 1.0,
                    high: 0.5,
                };
                band.close(lane, 0.5, bounds, 1.0, 0.25 * lane as f32);
            }
            let mut kept = samples.clone();
            let cut = tier.run(Cut {
                values: &mut kept,
                ratios: &ratios,
                band,
            });
            out.push(bits(&kept));
            out.push(bits(&[cut.low, cut.high]));
            assert_eq!([cut.low[LANES - 1], cut.high[LANES - 1]], [0.0; 2]);
        }
        out
    };
    let portable = steps(IsaTier::portable());
    for tier in IsaTier::supported() {
        assert_eq!(steps(tier), portable, "{tier}");
    }
}

/// The noise of the medians is allowed for: four samples of variance 1 give a mean a σ of
/// √4/4 = 0.5, which lets nine medians range over 4.39 · 1.2533 · 0.5 = 2.751. So a range of 2 widens
/// nothing and one of 4 by the 1.249 left, times the structure's share.
#[test]
fn noise_alone_widens_nothing() {
    let tolerance = |structure, range| {
        let config = SigmaClipConfig {
            structure,
            ..SigmaClipConfig::DEFAULT
        };
        BatchClip::new(config, 4).tolerance_floor(range, 4.0, 4)
    };
    assert_eq!(tolerance(1.0, 2.0), 0.0);
    let left = 4.0 - 4.39 * 1.253_314_1 * 0.5f32;
    assert_eq!(tolerance(1.0, 4.0), left);
    assert_eq!(tolerance(0.5, 4.0), 0.5 * left);
    assert_eq!(tolerance(0.0, 4.0), 0.0);
}
