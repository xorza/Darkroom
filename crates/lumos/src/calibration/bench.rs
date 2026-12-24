//! The calibration of one light by a session's masters: the bias, the dark and the flat removed
//! and the defects repaired, as every light of the session is; and the masters built from a
//! session's frames, end to end.

use std::cell::OnceCell;
use std::time::Duration;

use common::bench::{self, Kind, Scale};
use common::{CancelToken, TempDir};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::files::{LIGHTS, MasterFiles};
use crate::bench::scene::{self, FRAME, Field};
use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::master_build::MastersConfig;
use crate::calibration::{cosmic_ray, defect_map, prepared_flat};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::ingest::ingest_config::IngestConfig;
use crate::progress::progress_monitor::ProgressMonitor;

pub(crate) fn atomic(c: &mut Criterion) {
    apply(c);
    defect_map::bench::atomic(c);
    cosmic_ray::bench::atomic(c);
    prepared_flat::bench::atomic(c);
}

/// A session's masters behind `cfa_type`'s filters, made ready to calibrate its lights.
pub(crate) fn session_masters(cfa_type: CfaType) -> CalibrationMasters {
    CalibrationMasters::from_images(
        scene::masters(FRAME, cfa_type),
        SigmaThreshold::DEFAULT,
        &CancelToken::never(),
    )
    .unwrap()
}

fn apply(c: &mut Criterion) {
    let field = Field::Typical;
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let masters = OnceCell::new();
    let light = OnceCell::new();
    let mut group = Kind::Atomic.group(c, "calibration/apply/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    group.bench_function(BenchmarkId::new("light/rggb", field.name()), |b| {
        let masters: &CalibrationMasters = masters.get_or_init(|| session_masters(cfa_type));
        let light: &CfaImage = light.get_or_init(|| field.light(FRAME, cfa_type));
        b.iter_batched_ref(
            || light.clone(),
            |light| masters.calibrate(light).unwrap(),
            bench::fresh_copies(size_of_val(light.data().pixels())),
        );
    });
}

/// `CalibrationMasters::build` over a session's bias, dark and flat frames, 16-bit mosaics as the
/// camera writes them, with no master cache.
pub(crate) fn integration(c: &mut Criterion) {
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let files = OnceCell::new();
    // The bench's median iteration on a mobile AMD CPU, x86-64-v3.
    let iteration = Duration::from_millis(6620);
    let mut group = Kind::Integration.group(c, "pipeline/masters", Scale::Slow { iteration });
    group.throughput(Throughput::Elements(
        (3 * LIGHTS * FRAME.pixel_count()) as u64,
    ));
    group.bench_function(BenchmarkId::new("build/rggb", format!("{LIGHTS}x3")), |b| {
        let files: &MasterFiles = files.get_or_init(|| MasterFiles::of(cfa_type));
        let dir = TempDir::new("lumos-bench-masters-cache");
        let ingest = IngestConfig::with_cache_dir(dir.path().to_path_buf());
        let frames = CalibrationSet {
            dark: files.frames.dark.as_slice(),
            flat: files.frames.flat.as_slice(),
            bias: files.frames.bias.as_slice(),
            flat_dark: &[][..],
        };
        b.iter(|| {
            CalibrationMasters::build(
                frames,
                &MastersConfig::default(),
                &ingest,
                ProgressMonitor::unattended(),
            )
            .unwrap()
        });
    });
}
