//! [`GatedProduct`]: a drizzle's planes as a stack product, the pixels too little landed on filled.

use arrayvec::ArrayVec;
use common::Buffer2;
use imaginarium::PlanarImage;

use crate::bit_buffer2::BitBuffer2;
use crate::drizzle::accumulator::output_sums::DrizzledPlanes;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::image::frame::sealed::Planes;
use crate::image::linear_image::LinearImage;
use crate::image::quality_map::QualityMap;
use crate::stack_product::StackProduct;
use crate::stack_product::coverage::Coverage;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::stack_product::run_report::RunReport;
use crate::stack_product::weight_plane::{WeightKind, WeightPlane};

#[derive(Debug)]
pub(super) struct GatedProduct<'a> {
    pub(super) geometry: DrizzleGeometry,
    pub(super) config: &'a DrizzleConfig,
    pub(super) planes: QualityPlanes,
    pub(super) weight_kind: WeightKind,
}

impl GatedProduct<'_> {
    /// `planes` as a product, with no metadata and an empty report: a pixel whose weight is below
    /// the config's share of its channel's deepest is held at the fill value.
    pub(super) fn of(self, planes: DrizzledPlanes) -> StackProduct {
        let Self {
            geometry: DrizzleGeometry {
                output, deposit, ..
            },
            config,
            planes: asked,
            weight_kind,
        } = self;
        let DrizzledPlanes {
            pixels,
            weight,
            inverse_variance,
            dispersion,
            coverage,
            flags,
        } = planes;
        // Floored at the smallest positive float, so "reached at all" and "reached enough" are one
        // comparison. A mosaic's green photosites outnumber its red and blue ones, so each channel
        // has its own depth.
        let thresholds: ArrayVec<f32, 3> = weight
            .iter()
            .map(|weight| {
                let deepest = weight.pixels().iter().copied().fold(0.0f32, f32::max);
                (config.min_weight_fraction * deepest).max(f32::MIN_POSITIVE)
            })
            .collect();
        let thin = |channel: usize, idx: usize| weight[channel][idx] < thresholds[channel];
        // A frame's pixel reaches every channel at once, so its channels fill together.
        let empty: ArrayVec<BitBuffer2, 3> = (0..deposit.coverage_planes())
            .map(|plane| {
                let mut empty = BitBuffer2::new_default(output.size());
                match deposit {
                    Deposit::Channels(_) => empty.fill_from_predicate(|idx| {
                        (0..output.channel_count()).any(|channel| thin(channel, idx))
                    }),
                    Deposit::Mosaic(_) => empty.fill_from_predicate(|idx| thin(plane, idx)),
                }
                empty
            })
            .collect();

        let mut image =
            LinearImage::from_planar_channels(output, pixels.into_iter().map(Buffer2::into_vec));
        image.set_flags(flags);
        let mut product = StackProduct {
            image,
            coverage: coverage.map(|planes| Coverage::PerPixel(map_of(planes))),
            weight: asked.weight.then(|| WeightPlane {
                map: map_of(weight),
                kind: weight_kind,
            }),
            inverse_variance: inverse_variance.map(map_of),
            dispersion: dispersion.map(map_of),
            cfa_type: None,
            report: RunReport::default(),
        };
        product.fill_where(
            |channel, idx| empty[channel.min(empty.len() - 1)].get(idx),
            config.fill_value,
        );
        product
    }
}

fn map_of(planes: ArrayVec<Buffer2<f32>, 3>) -> QualityMap {
    QualityMap::from(PlanarImage::from_planes(planes, ()))
}
