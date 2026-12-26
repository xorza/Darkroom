//! [`DrizzleStage`]: the drizzle after a stack, of the frames the stack was made of.

use glam::{DMat2, DVec2};

use crate::combine::combined::FrameTerms;
use crate::combine::effective_gain::EffectiveGain;
use crate::drizzle::accumulator::Drizzler;
use crate::drizzle::accumulator::frame_source::FrameTake;
use crate::drizzle::accumulator::kernel_plan::KernelPlan;
use crate::drizzle::accumulator::output_sums::OutputSums;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::gated_product::GatedProduct;
use crate::drizzle::outlier_mask::{MaskScratch, MaskedFrame, OutlierMask};
use crate::drizzle::stack_rejection::StackRejection;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::frame::{Frame, Samples};
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::DemosaicProvenance;
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::stack_product::run_report::{CombineReport, DrizzleReport, RunReport};
use crate::stack_product::weight_plane::WeightKind;

/// What a drizzle reads of the stack before it, and what it makes.
#[derive(Debug)]
pub(crate) struct StageSpec<'a> {
    pub(crate) config: &'a DrizzleConfig,
    pub(crate) geometry: DrizzleGeometry,
    /// The registered stack of the same frames.
    pub(crate) stack: &'a StackProduct,
    /// What the frames are held to that stack by.
    pub(crate) rejection: Option<StackRejection>,
    pub(crate) planes: QualityPlanes,
    pub(crate) weight_kind: WeightKind,
}

/// A drizzle under way: each frame, on the terms the stack took it, held to that stack on its own
/// pixels and dropped into one set of sums, as DrizzlePac's final drizzle follows its median and
/// blot.
#[derive(Debug)]
pub(crate) struct DrizzleStage<'a> {
    spec: StageSpec<'a>,
    drizzler: Drizzler,
    sums: OutputSums,
    masks: MaskScratch,
    frame_count: usize,
    unconverged_points: u64,
    masked_pixels: u64,
    effective_gain: EffectiveGain,
    /// Whether a frame states no gain, so that its variance is its background's alone.
    gainless: bool,
}

impl<'a> DrizzleStage<'a> {
    pub(crate) fn new(spec: StageSpec<'a>) -> Self {
        let StageSpec {
            config,
            geometry,
            planes,
            ..
        } = spec;
        Self {
            spec,
            drizzler: Drizzler::new(geometry, KernelPlan::new(config.sampling)),
            sums: OutputSums::new(geometry.output.size(), geometry.deposit, planes),
            masks: MaskScratch::default(),
            frame_count: 0,
            unconverged_points: 0,
            masked_pixels: 0,
            effective_gain: EffectiveGain::default(),
            gainless: false,
        }
    }

    /// Drizzle `frame`, which the stack took on `terms`.
    pub(crate) fn add(&mut self, frame: &DrizzleFrame<Frame<impl Samples>>, terms: &FrameTerms) {
        let mask = OutlierMask::of(
            &MaskedFrame {
                frame,
                idx: self.frame_count,
                terms,
            },
            &self.spec.stack.image,
            self.spec.rejection.as_ref(),
            &mut self.masks,
        );
        let take = FrameTake {
            terms,
            mask: mask.as_ref(),
        };
        let unconverged = self.drizzler.scatter(frame, take, &mut self.sums);
        self.frame_count += 1;
        self.unconverged_points += unconverged as u64;
        self.masked_pixels += mask.map_or(0, |mask| mask.count());
        self.effective_gain.add(terms);
        self.gainless |= terms
            .slots
            .iter()
            .any(|slot| slot.noise.electrons_per_unit.is_none());
    }

    /// The product of the frames added: the stack's metadata and report, with the drizzle's own.
    pub(crate) fn finish(self) -> StackProduct {
        let Self {
            spec:
                StageSpec {
                    config,
                    geometry,
                    stack,
                    planes,
                    weight_kind,
                    ..
                },
            sums,
            frame_count,
            unconverged_points,
            masked_pixels,
            effective_gain,
            gainless,
            ..
        } = self;
        let mosaic = geometry.deposit.mosaic();
        let mut product = GatedProduct {
            geometry,
            config,
            planes,
            weight_kind,
        }
        .of(sums.into_planes(frame_count));
        let scale = config.sampling.scale();
        let step = DMat2::from_diagonal(DVec2::splat(1.0 / scale));
        product.image.metadata = stack.image.metadata.on_grid(step);
        // The image keeps the sky's brightness, so each of the `scale²` pixels an input pixel
        // becomes reads its light whole and holds that share of its electrons.
        product.image.metadata.state_stack_gain(
            effective_gain
                .electrons_per_unit()
                .map(|electrons| electrons / (scale * scale)),
        );
        // Each output pixel sums the drops of several input pixels.
        product.image.metadata.derived.after_resample();
        if let Some(mosaic) = mosaic {
            color_planes(&mut product.image.metadata, mosaic);
        }
        product.report = RunReport {
            combine: CombineReport {
                variance_bg_only: planes.inverse_variance && gainless,
                // A photosite dropped into its color's channel alone is a sample of it.
                aperture_variance_ratio: stack
                    .report
                    .combine
                    .aperture_variance_ratio
                    .filter(|_| mosaic.is_none()),
                ..stack.report.combine
            },
            drizzle: Some(DrizzleReport {
                unconverged_points,
                masked_pixels,
                noise_correlation: config.sampling.noise_correlation(),
            }),
            ..stack.report
        };
        product
    }
}

/// `metadata`, of a stack of demosaiced frames, as that of the color planes their `mosaic`s
/// drizzle into: sensor color with nothing interpolated.
const fn color_planes(metadata: &mut ImageMetadata, mosaic: Mosaic) {
    if let Some(provenance) = metadata.derived.provenance_mut() {
        provenance.color = mosaic.planes_color();
        provenance.demosaic = DemosaicProvenance::CfaDrizzle;
    }
}
