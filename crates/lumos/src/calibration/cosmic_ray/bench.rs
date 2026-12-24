//! The cosmic-ray rejection of one calibrated light, in place, on a mono and on a Bayer sensor:
//! the two layouts it detects on.

use std::cell::OnceCell;

use common::bench::{self, Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{FRAME, Field};
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;
use crate::calibration::cosmic_ray::cosmic_ray_detector::CosmicRayDetector;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;

pub(crate) fn atomic(c: &mut Criterion) {
    let mut group = Kind::Atomic.group(c, "calibration/cosmic_ray/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    for (operation, cfa_type) in [
        ("reject/mono", CfaType::Mono),
        (
            "reject/rggb",
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        ),
    ] {
        for field in [Field::Typical, Field::Dense] {
            let mosaic = OnceCell::new();
            group.bench_function(BenchmarkId::new(operation, field.name()), |b| {
                let mosaic: &CfaImage = mosaic.get_or_init(|| field.mosaic(FRAME, cfa_type));
                let config = CosmicRayConfig::default();
                let mut detector = CosmicRayDetector::new();
                b.iter_batched_ref(
                    || mosaic.clone(),
                    |mosaic| detector.reject(mosaic, &config).unwrap(),
                    bench::fresh_copies(size_of_val(mosaic.data().pixels())),
                );
            });
        }
    }
}
