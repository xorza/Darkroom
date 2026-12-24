//! The demosaic of a calibrated light, through `CfaImage::demosaic` as production calls it, with
//! the camera's white balance applied as the tiles read. The `flagged` case is a light whose
//! defects are repaired and whose brightest photosites are clipped, as calibration leaves one.

use std::cell::OnceCell;

use common::bench::{self, Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::bench::scene::{FRAME, Field};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::quality_flags::QualityFlags;
use crate::internals::cfa::XTRANS_PATTERN;

/// One photosite in so many is a repaired defect, and one in so many clipped: primes, so neither
/// falls in columns or on one color.
const DEFECT_SPACING: usize = 1_009;
const CLIPPED_SPACING: usize = 1_000_003;

/// The photosites of a light that carry a flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flagged {
    None,
    /// Repaired defects and clipped photosites, [`DEFECT_SPACING`] and [`CLIPPED_SPACING`] apart.
    Typical,
}

/// Flag `mosaic` as [`Flagged::Typical`] names it.
fn flag(mosaic: &mut CfaImage) {
    let count = mosaic.data().pixels().len();
    let repaired = QualityFlags::DEFECT.union(QualityFlags::REPAIRED);
    for (flags, first, spacing) in [
        (repaired, 0, DEFECT_SPACING),
        (QualityFlags::SATURATED, 1, CLIPPED_SPACING),
    ] {
        let idxs: Vec<usize> = (first..count).step_by(spacing).collect();
        mosaic.add_flags_at(flags, &idxs);
    }
}

pub(crate) fn atomic(c: &mut Criterion) {
    let field = Field::Typical;
    let mut group = Kind::Atomic.group(c, "image/demosaic/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    // RCD on a Bayer sensor (no pass count), and Markesteijn on an X-Trans one at both counts.
    for (cfa_type, flagged, operations) in [
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            Flagged::None,
            &[("rcd/rggb", MarkesteijnPasses::One)][..],
        ),
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            Flagged::Typical,
            &[("rcd/rggb_flagged", MarkesteijnPasses::One)],
        ),
        (
            CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
            Flagged::None,
            &[
                ("markesteijn/xtrans_1pass", MarkesteijnPasses::One),
                ("markesteijn/xtrans_3pass", MarkesteijnPasses::Three),
            ],
        ),
    ] {
        let mosaic = OnceCell::new();
        for &(operation, passes) in operations {
            group.bench_function(BenchmarkId::new(operation, field.name()), |b| {
                let mosaic: &CfaImage = mosaic.get_or_init(|| {
                    let mut mosaic = field.mosaic(FRAME, cfa_type);
                    if flagged == Flagged::Typical {
                        flag(&mut mosaic);
                    }
                    mosaic
                });
                b.iter_batched(
                    || mosaic.clone(),
                    |mosaic| mosaic.demosaic_measured(passes),
                    bench::fresh_copies(size_of_val(mosaic.data().pixels())),
                );
            });
        }
    }
}
