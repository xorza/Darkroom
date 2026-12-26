//! [`CheckedDrizzle`]: the one drizzle every run makes after its stack.

use common::USize2;
use imaginarium::PlanarDesc;

use crate::combine::combined::Combined;
use crate::combine::stack_config::StackConfig;
use crate::drizzle::blot_rejection::BlotRejection;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::drizzle_stage::{DrizzleStage, StageSpec};
use crate::drizzle::drop_source::DropSource;
use crate::drizzle::planned_drizzle::PlannedDrizzle;
use crate::drizzle::stack_rejection::StackRejection;
use crate::error::{Cancelled, InvalidConfigField};
use crate::image::error::FrameDescError;
use crate::ingest::ingest_run::IngestRun;
use crate::progress::stacking_progress::StackingStage;
use crate::progress::stage_counter::StageCounter;
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;

/// A [`DrizzleConfig`] whose every field is in its range, for the frames of one stack.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CheckedDrizzle<'a> {
    config: &'a DrizzleConfig,
    /// What the frames are held to their stack by.
    rejection: Option<BlotRejection>,
    /// Whether the rejection leaves out the trails the stack grew.
    trails: bool,
    /// The planes the drizzle makes.
    planes: QualityPlanes,
    /// The planes of the stack that stay with it.
    stacked: QualityPlanes,
}

impl<'a> CheckedDrizzle<'a> {
    /// `config` after a stack by `stack`, which hands back its planes `stacked`.
    ///
    /// # Errors
    ///
    /// The first field of `config` outside its range.
    pub(crate) fn checked(
        config: &'a DrizzleConfig,
        stack: &StackConfig,
        stacked: QualityPlanes,
    ) -> Result<Self, InvalidConfigField> {
        config.validate()?;
        // A stack that leaves no outlier out holds a share of each hit, and holding a frame to
        // it would reject the good pixels beside the bad ones.
        let rejection = config.rejection.filter(|_| stack.combine.clips());
        Ok(Self {
            config,
            rejection,
            trails: rejection.is_some() && stack.combine.trails().is_some(),
            planes: stack.quality,
            stacked,
        })
    }

    /// The planes the stack before the drizzle makes: those that stay with it, and what the
    /// rejection reads.
    pub(crate) const fn combined_planes(&self) -> QualityPlanes {
        match self.rejection {
            Some(_) => self.stacked.union(QualityPlanes::SCATTER),
            None => self.stacked,
        }
    }

    /// `frame_count` frames of `input` registered onto a stack of `registered`, each reaching the
    /// output as
    /// `deposit` says, as a memory plan prices their drizzle.
    ///
    /// # Errors
    ///
    /// The output is larger than any image.
    pub(crate) fn planned(
        &self,
        input: PlanarDesc,
        registered: USize2,
        deposit: Deposit,
        frame_count: usize,
    ) -> Result<PlannedDrizzle, FrameDescError> {
        Ok(PlannedDrizzle {
            geometry: DrizzleGeometry::checked(input, registered, deposit, self.config.sampling)?,
            planes: self.planes,
            stacked: self.stacked,
            scatter: self.rejection.is_some(),
            trail_frames: if self.trails { frame_count } else { 0 },
        })
    }

    /// Drizzle `frames`, the ones `stacked` combined, in its order, and take from it the planes made
    /// for the drizzle alone.
    pub(crate) fn after(
        &self,
        stacked: &mut Combined,
        planned: PlannedDrizzle,
        frames: Vec<DrizzleFrame<DropSource>>,
        run: &IngestRun<'_>,
    ) -> Result<StackProduct, Cancelled> {
        let trails = stacked.trails.take();
        let rejection = self.rejection.map(|bands| {
            let product = &mut stacked.product;
            let dispersion = if self.stacked.dispersion {
                product.dispersion.clone()
            } else {
                product.dispersion.take()
            };
            StackRejection::against(bands, product, dispersion, trails)
        });
        stacked.product.keep(self.stacked);
        let mut stage = DrizzleStage::new(StageSpec {
            config: self.config,
            geometry: planned.geometry,
            stack: &stacked.product,
            rejection,
            planes: self.planes,
            weight_kind: stacked.weight_kind,
        });
        debug_assert_eq!(frames.len(), stacked.terms.len());
        let drizzled = StageCounter::new(&run.progress, StackingStage::Drizzling, frames.len());
        for (frame, terms) in frames.into_iter().zip(&stacked.terms) {
            Cancelled::check(&run.ctx.cancel)?;
            let DrizzleFrame {
                source,
                warp,
                pixel_weight_map,
            } = frame;
            match source {
                DropSource::Linear(image) => stage.add(
                    &DrizzleFrame {
                        source: image.into_resident(),
                        warp,
                        pixel_weight_map,
                    },
                    terms,
                ),
                DropSource::Mosaic(mosaic) => stage.add(
                    &DrizzleFrame {
                        source: mosaic.into_resident(),
                        warp,
                        pixel_weight_map,
                    },
                    terms,
                ),
            }
            drizzled.complete_one();
        }
        Ok(stage.finish())
    }
}
