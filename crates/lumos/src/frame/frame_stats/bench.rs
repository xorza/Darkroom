//! The statistics every light is measured by as it enters a stack: each slot's level and white
//! noise, on a mono frame by multiresolution support, on a mosaic per color, and on a mosaic a
//! flat divided, with the share of its noise the flat amplified.

use std::cell::OnceCell;

use common::bench::{Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{FRAME, Field};
use crate::calibration;
use crate::frame::frame_stats::FrameStats;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;

pub(crate) fn atomic(c: &mut Criterion) {
    let field = Field::Typical;
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let (mono, mosaic, calibrated) = (OnceCell::new(), OnceCell::new(), OnceCell::new());
    let mut group = Kind::Atomic.group(c, "frame/frame_stats/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    group.bench_function(BenchmarkId::new("measure/mono", field.name()), |b| {
        let image = mono.get_or_init(|| field.render(FRAME).image);
        b.iter(|| FrameStats::measure(image));
    });
    group.bench_function(BenchmarkId::new("measure/rggb", field.name()), |b| {
        let mosaic = mosaic.get_or_init(|| field.mosaic(FRAME, rggb));
        b.iter(|| FrameStats::measure(mosaic));
    });
    // A light its masters calibrated carries the flat's gain, which splits its noise.
    group.bench_function(BenchmarkId::new("measure_split/rggb", field.name()), |b| {
        let light = calibrated.get_or_init(|| {
            let mut light = field.light(FRAME, rggb);
            calibration::bench::session_masters(rggb)
                .calibrate(&mut light)
                .unwrap();
            light
        });
        b.iter(|| FrameStats::measure(light));
    });
}
