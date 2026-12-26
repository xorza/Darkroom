//! The defect map of a session's masters: hot pixels from the dark, dead ones from the flat, and
//! the one-color sample the dark's statistics are taken on.

use std::cell::OnceCell;
use std::hint::black_box;

use common::CancelToken;
use common::bench::{Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{self, FRAME};
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::defect_map::{DefectMap, sampling};
use crate::calibration::master_role::MasterRole;
use crate::calibration::subtraction;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;

/// The masters the map's defects are found on.
#[derive(Debug)]
struct Detected {
    dark: CfaImage,
    /// With the bias taken out.
    flat: CfaImage,
}

pub(crate) fn atomic(c: &mut Criterion) {
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let masters = OnceCell::new();
    let mut group = Kind::Atomic.group(c, "calibration/defect_map/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    // As `CalibrationMasters::from_images` builds it: hot pixels from the dark as stacked, dead
    // ones from the flat with the bias taken out.
    group.bench_function(BenchmarkId::new("build/rggb", "masters"), |b| {
        let Detected { dark, flat } = masters.get_or_init(|| {
            let CalibrationSet {
                bias, dark, flat, ..
            } = scene::masters(FRAME, cfa_type);
            let (bias, dark, flat) = (bias.unwrap(), dark.unwrap(), flat.unwrap());
            Detected {
                dark,
                flat: subtraction::without_own_bias(MasterRole::Flat, flat, Some(&bias)).unwrap(),
            }
        });
        b.iter_with_large_drop(|| {
            DefectMap::new(FRAME)
                .detect_hot(
                    dark,
                    dark.cfa_type(),
                    SigmaThreshold::DEFAULT,
                    &CancelToken::never(),
                )
                .unwrap()
                .detect_cold(flat, &CancelToken::never())
                .unwrap()
        });
    });
    let size = format!("{}x{}", FRAME.width, FRAME.height);
    group.bench_function(BenchmarkId::new("color_sample_indices/rggb", size), |b| {
        b.iter_with_large_drop(|| sampling::color_sample_idxs(black_box(FRAME), cfa_type, 0));
    });
}
