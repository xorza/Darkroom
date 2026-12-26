//! A session's flat made into the divisor calibration applies: normalized per color and floored.

use std::cell::OnceCell;

use common::bench::{self, Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{self, FRAME};
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::master_role::MasterRole;
use crate::calibration::prepared_flat::PreparedFlat;
use crate::calibration::subtraction;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;

pub(crate) fn atomic(c: &mut Criterion) {
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let flat = OnceCell::new();
    let mut group = Kind::Atomic.group(c, "calibration/prepared_flat/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    group.bench_function(BenchmarkId::new("prepare/rggb", "masters"), |b| {
        let flat: &CfaImage = flat.get_or_init(|| {
            let CalibrationSet { bias, flat, .. } = scene::masters(FRAME, cfa_type);
            let (bias, flat) = (bias.unwrap(), flat.unwrap());
            subtraction::without_own_bias(MasterRole::Flat, flat, Some(&bias)).unwrap()
        });
        b.iter_batched(
            || flat.clone(),
            |flat| PreparedFlat::new(flat).unwrap(),
            bench::fresh_copies(size_of_val(flat.data().pixels())),
        );
    });
}
