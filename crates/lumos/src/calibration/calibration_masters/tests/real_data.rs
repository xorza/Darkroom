//! Real-data calibration-master checks over the bundled
//! `test_data/lumos_data/{Bias,Darks,Flats}` Fuji X-Trans RAF set.
//!
//! These drive the master-build path `lens` calls, including the libraw RAW decode of every
//! calibration frame. Gated behind the `real-data` feature (the dataset is gitignored; fetch it
//! with `scripts/fetch-test-data.sh`).

use std::cmp::Ordering;
use std::path::PathBuf;

use common::CancelToken;
use glam::USizeVec2;

use crate::calibration::calibration_masters::test_internals::masters_from_files;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::defect_map::HotPixels;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::master_role::MasterRole;
use crate::calibration::master_stack::MasterStack;
use crate::combine::stack_config::StackConfig;
use crate::image::cfa::cfa_image::CfaImage;
use crate::ingest::ingest_config::IngestConfig;
use crate::internals::{init_tracing, real_data};
use crate::io::load_ctx::LoadCtx;
use crate::io::raw;
use crate::progress::progress_monitor::ProgressMonitor;
use common::USize2;

#[test]
fn raw_frame_info_matches_full_decode() {
    // The stack sizes its memory budget from `raw::cfa_peek` (a header peek, no decode), so the
    // peek must report exactly the dims a full decode produces.
    let paths = real_data::calibration_frames();
    let path = &paths.darks[0];
    let ctx = LoadCtx::default();
    let peek = raw::cfa_peek(path, &ctx).expect("peek frame info");
    let loaded = raw::load_cfa(path, &ctx).expect("full decode");
    let from_peek = raw::load_cfa_read(peek.read, path, &ctx).expect("decode of the peek's file");
    assert_eq!(from_peek.data().pixels(), loaded.data().pixels());
    let peeked = peek.info;
    assert_eq!(
        peeked.desc.size(),
        loaded.data().size(),
        "peeked header dims must match the decoded frame"
    );
    assert_eq!(
        peeked.cfa_type,
        Some(loaded.cfa_type()),
        "the peeked sensor pattern must be the decoded frame's"
    );
}

#[test]
fn builds_full_master_set() {
    init_tracing();
    let paths = real_data::calibration_frames();

    let masters = masters_from_files(
        CalibrationSet {
            dark: &paths.darks,
            flat: &paths.flats,
            bias: &paths.bias,
            flat_dark: &[],
        },
        SigmaThreshold::DEFAULT,
    );

    // The flat-dark is spent on the flat and not kept.
    let dark = masters.additive.dark().expect("master dark");
    let flat = masters
        .flat
        .as_ref()
        .expect("prepared master flat")
        .divisor();
    let bias = masters.additive.bias().expect("master bias");

    let size = dark.data().size();
    assert!(
        size.width > 0 && size.height > 0,
        "degenerate master dimensions {}x{}",
        size.width,
        size.height
    );
    assert_eq!(
        flat.data().size(),
        size,
        "flat master dimensions differ from dark"
    );
    assert_eq!(
        bias.data().size(),
        size,
        "bias master dimensions differ from dark"
    );

    // A defect map is derived whenever a dark or flat is present.
    assert!(
        masters.defect_map.is_some(),
        "defect map should be derived from dark + flat"
    );
    println!("  defects: {:?}", masters.defect_summary().unwrap());

    // Masters are unclamped, so a dark or bias keeps its signed noise: black-level subtraction
    // centers it near 0 and a few pixels dip below. Every pixel must be finite (the combine
    // reducers assume it), each master non-degenerate, and all values within a sane envelope.
    let check_master = |m: &CfaImage, name: &str| {
        let px = m.data().pixels();
        assert!(
            px.iter().all(|v| v.is_finite()),
            "{name} master has non-finite pixels"
        );
        let (min, max) = px
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        let mean = px.iter().sum::<f32>() / px.len() as f32;
        println!("  master {name}: min {min:.4}, mean {mean:.4}, max {max:.4}");
        assert!(max > min, "{name} master is degenerate (constant buffer)");
        assert!(
            (-0.5..=2.0).contains(&min) && (-0.5..=2.0).contains(&max),
            "{name} master values outside sane envelope [{min}, {max}]"
        );
    };
    check_master(dark, "dark");
    check_master(bias, "bias");

    let flat_pixels = flat.data().pixels();
    assert!(flat_pixels.iter().all(|value| value.is_finite()));
    assert!(flat_pixels.iter().all(|&value| value >= 0.1));
    let (flat_min, flat_max) = flat_pixels
        .iter()
        .fold((f32::MAX, f32::MIN), |(min, max), &value| {
            (min.min(value), max.max(value))
        });
    assert!(
        flat_max > flat_min,
        "prepared flat is degenerate (constant buffer)"
    );
}

#[derive(Debug)]
struct HotMaskMetrics {
    hot: usize,
    at_edge: usize,
    fullest_bin: usize,
}

#[derive(Debug)]
struct DetectedHotMask {
    /// Every pixel over the detection's cut.
    all: Vec<usize>,
    /// Those the cap keeps, the brightest of each color.
    kept: Vec<usize>,
    size: USize2,
}

impl DetectedHotMask {
    fn metrics(&self) -> HotMaskMetrics {
        const BINS: usize = 8;

        let size = self.size;
        let margin_x = size.width / 10;
        let margin_y = size.height / 10;
        let mut at_edge = 0;
        let mut bins = [0usize; BINS * BINS];
        for &idx in &self.kept {
            let USizeVec2 { x, y } = size.point_of(idx);
            if x < margin_x
                || x >= size.width - margin_x
                || y < margin_y
                || y >= size.height - margin_y
            {
                at_edge += 1;
            }
            let bx = (x * BINS / size.width).min(BINS - 1);
            let by = (y * BINS / size.height).min(BINS - 1);
            bins[by * BINS + bx] += 1;
        }

        HotMaskMetrics {
            hot: self.kept.len(),
            at_edge,
            fullest_bin: *bins.iter().max().unwrap(),
        }
    }
}

fn sorted_intersection_count(left: &[usize], right: &[usize]) -> usize {
    let mut left_idx = 0;
    let mut right_idx = 0;
    let mut count = 0;
    while left_idx < left.len() && right_idx < right.len() {
        match left[left_idx].cmp(&right[right_idx]) {
            Ordering::Less => left_idx += 1,
            Ordering::Equal => {
                count += 1;
                left_idx += 1;
                right_idx += 1;
            }
            Ordering::Greater => right_idx += 1,
        }
    }
    count
}

#[test]
fn hot_mask_spatial_distribution_and_repeatability() {
    let paths = real_data::calibration_frames();
    let first_paths: Vec<_> = paths
        .darks
        .iter()
        .enumerate()
        .filter_map(|(idx, path)| idx.is_multiple_of(2).then_some(path))
        .collect();
    let second_paths: Vec<_> = paths
        .darks
        .iter()
        .enumerate()
        .filter_map(|(idx, path)| (!idx.is_multiple_of(2)).then_some(path))
        .collect();
    let full_paths: Vec<_> = paths.darks.iter().collect();

    let detect = |dark_paths: &[&PathBuf]| {
        let dark = MasterStack {
            paths: dark_paths,
            role: MasterRole::Dark,
            config: StackConfig::bias_or_dark(),
            ingest: &IngestConfig::default(),
            subtract: &[],
        }
        .run(ProgressMonitor::unattended())
        .expect("master-dark stack failed");
        let size = dark.data().size();
        let all = HotPixels::detect(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .expect("hot detection failed");
        DetectedHotMask {
            all: all.idxs.clone(),
            kept: all.capped(&dark.cfa_type(), size).idxs,
            size,
        }
    };

    let first = detect(&first_paths);
    let second = detect(&second_paths);
    let full = detect(&full_paths);
    assert_eq!(second.size, first.size);
    assert_eq!(full.size, first.size);

    // Hot pixels are a property of the sensor, so of the pixels one half of the darks keeps, the
    // other half's cut finds at least 99 in 100 too. The kept masks themselves agree on far fewer:
    // the cap cuts where the excesses lie densest, 1% of the sensor in the 3% over the detection's
    // cut, and there the noise of a half moves a pixel's rank past it.
    for (name, one, other) in [("first", &first, &second), ("second", &second, &first)] {
        let found = sorted_intersection_count(&one.kept, &other.all) as f64;
        let share = found / one.kept.len() as f64;
        println!("  {name}: {share:.4} of the kept hot pixels are hot in the other half");
        assert!(
            share >= 0.99,
            "{name}: {share:.4} are hot in the other half"
        );
    }
    // They sit across the frame uniformly: the band within a tenth of each edge, 36% of the area,
    // holds its share to within 5 points (amp glow or an edge gradient would load it), and no 1/64
    // cell holds more than 1.25 times the mean (a cluster of false positives would).
    let band_share = 1.0 - 0.8 * 0.8;
    for (name, metrics) in [
        ("first", first.metrics()),
        ("second", second.metrics()),
        ("full", full.metrics()),
    ] {
        println!("  {name}: {metrics:?}");
        let edge_share = metrics.at_edge as f64 / metrics.hot as f64;
        assert!(
            (edge_share - band_share).abs() <= 0.05,
            "{name}: {edge_share:.3} of the hot pixels in the edge band"
        );
        let mean_bin = metrics.hot as f64 / 64.0;
        assert!(
            metrics.fullest_bin as f64 <= 1.25 * mean_bin,
            "{name}: busiest cell {} against a mean {mean_bin:.0}",
            metrics.fullest_bin
        );
    }
}
