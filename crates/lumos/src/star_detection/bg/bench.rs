//! The sky and its noise over a whole frame: tile statistics, median filter and spline.

use std::cell::OnceCell;

use common::bench::{Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{FRAME, Field};
use crate::image::linear_image::LinearImage;
use crate::image::masked_plane::MaskedPlane;
use crate::star_detection::bench;
use crate::star_detection::bg::bg_estimate::BgEstimate;
use crate::star_detection::resources::DetectionResources;

pub(crate) fn atomic(c: &mut Criterion) {
    let mut group = Kind::Atomic.group(c, "detection/bg/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    for field in [Field::Typical, Field::Dense] {
        let image = OnceCell::new();
        group.bench_function(BenchmarkId::new("mesh", field.name()), |b| {
            let image: &LinearImage = image.get_or_init(|| field.render(FRAME).image);
            let config = bench::config(field).bg;
            let mut resources = DetectionResources::new(FRAME);
            b.iter(|| {
                BgEstimate::estimate(
                    MaskedPlane::from(image.channel(0)),
                    config.mesh_params(0.0),
                    &resources.surfaces,
                    &mut resources.bg,
                )
            });
        });
    }
}
