//! [`DrizzleRun`]: one drizzle under way, the body of the drizzle entries of [`DrizzleConfig`],
//! from paths or from frames in memory, of demosaiced or mono frames or of calibrated mosaics.
//!
//! The run goes as DrizzlePac's does. Each frame is warped onto the reference grid, a mosaic
//! demosaiced first, and the warped frames go through the combine every stack takes. That stack
//! gives each frame its scale and its weight, and is clean of what one frame alone holds, so each
//! frame is then compared with it on its own pixels and dropped onto the output grid. Refused:
//! drizzling each frame on its own and clipping the drizzled frames, as Siril does, where a star's
//! samples differ by their phase in the drop and a clip takes the peaks for outliers.
//!
//! A mosaic drizzles each photosite into the channel of its color alone, so no color of the
//! output is interpolated from another.
//!
//! One decoded input is in work at a time. Between the stack and the drizzle a frame waits where
//! the run's tier keeps it.

use std::borrow::Cow;
use std::iter;
use std::path::{Path, PathBuf};

use common::{Buffer2, USize2, par};
use imaginarium::PlanarImage;
use rayon::prelude::*;

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::stored_set::StoredSet;
use crate::drizzle::blot_rejection::BlotRejection;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::drizzle_shape::DrizzleShape;
use crate::drizzle::drizzle_stage::{DrizzleStage, StageSpec};
use crate::drizzle::error::DrizzleError;
use crate::drizzle::stack_rejection::StackRejection;
use crate::error::Cancelled;
use crate::frame::admitted::Admitted;
use crate::frame::frame_plane::FramePlane;
use crate::frame_store::run_shape::PlannedTier;
use crate::frame_store::run_storage::RunStorage;
use crate::frame_store::stored_frame::SetKind;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::frame::{Frame, Samples};
use crate::image::linear_image::LinearImage;
use crate::ingest::error::AdmissionError;
use crate::ingest::file_set::{FileSet, FilesPeek, Loaded};
use crate::ingest::frame_intake::{FrameIntake, IntakePlan};
use crate::ingest::ingest_run::IngestRun;
use crate::ingest::parked_image::ParkedImage;
use crate::io::decoder::Decoder;
use crate::noise::mosaic_noise_measure::MosaicNoiseMeasure;
use crate::progress::stacking_progress::StackingStage;
use crate::progress::stage_counter::StageCounter;
use crate::registration::resample::source_image::SourceImage;
use crate::registration::resample::warp_config::WarpConfig;
use crate::registration::resample::{Warp, WarpResult, WarpScratch};
use crate::stack_product::StackProduct;
use crate::stack_product::quality_planes::QualityPlanes;

/// One drizzle under way: what it was asked to do, and the memory reading, decode policy, cancel
/// token and progress it took at its entry.
#[derive(Debug)]
pub(super) struct DrizzleRun<'a> {
    pub(super) config: &'a DrizzleConfig,
    /// What the frames are held to their stack by.
    pub(super) rejection: Option<BlotRejection>,
    /// The combine of the registered stack, which makes its image and what `rejection` reads.
    pub(super) combiner: Combiner,
    pub(super) warp: WarpConfig,
    /// The planes asked for, which the drizzle makes.
    pub(super) planes: QualityPlanes,
    pub(super) ingest: IngestRun<'a>,
}

/// A frame as the registered stack takes it: linear, and admitted.
#[derive(Debug)]
pub(super) struct LinearFrame<'f> {
    image: Cow<'f, LinearImage>,
    admitted: Admitted,
}

/// What a drizzle takes frames of: planes, or a mosaic.
pub(super) trait DrizzleSamples: Samples {
    /// `frame`, frame `idx` of the set of `intake`, checked and in its linear form; `measured` is
    /// what a decode cache measured of it.
    fn linear<'f>(
        idx: usize,
        frame: &'f Frame<Self>,
        measured: Option<&Admitted>,
        intake: &FrameIntake<'_>,
    ) -> Result<LinearFrame<'f>, DrizzleError>;
}

impl DrizzleSamples for PlanarImage {
    fn linear<'f>(
        idx: usize,
        frame: &'f LinearImage,
        measured: Option<&Admitted>,
        intake: &FrameIntake<'_>,
    ) -> Result<LinearFrame<'f>, DrizzleError> {
        Ok(LinearFrame {
            admitted: intake.admit_measured(idx, frame, measured)?,
            image: Cow::Borrowed(frame),
        })
    }
}

impl DrizzleSamples for MosaicPlane {
    fn linear<'f>(
        idx: usize,
        frame: &'f CfaImage,
        _measured: Option<&Admitted>,
        intake: &FrameIntake<'_>,
    ) -> Result<LinearFrame<'f>, DrizzleError> {
        intake.check(idx, frame)?;
        let ctx = intake.ctx();
        let noise = MosaicNoiseMeasure::of(frame).map(MosaicNoiseMeasure::measure);
        let image = frame
            .clone()
            .demosaic(ctx.decode.xtrans_passes, noise, &ctx.cancel)
            .map_err(StackError::from)?;
        Ok(LinearFrame {
            admitted: Admitted::measure(&image),
            image: Cow::Owned(image),
        })
    }
}

impl DrizzleRun<'_> {
    /// The body of the path entries of [`DrizzleConfig`]: each frame decoded by `D` when its turn
    /// comes.
    pub(super) fn drizzle_files<D: Decoder<Samples: DrizzleSamples>, P: AsRef<Path>>(
        &self,
        frames: Vec<DrizzleFrame<P>>,
    ) -> Result<StackProduct, DrizzleError> {
        let run = &self.ingest;
        let ctx = run.ctx.clone();
        let sources: Vec<PathBuf> = frames
            .iter()
            .map(|frame| frame.source.as_ref().to_path_buf())
            .collect();
        let files = FileSet::<_, D>::new(&sources, run)?;
        let peek = files.peek(&ctx)?;
        // Lazy, so only the frame in work is resident.
        let loaded = frames.into_iter().enumerate().map(|(idx, frame)| {
            let DrizzleFrame {
                warp,
                pixel_weight_map,
                ..
            } = frame;
            Ok(DrizzleFrame {
                source: files.decode(idx, &ctx)?,
                warp,
                pixel_weight_map,
            })
        });
        self.drizzle(loaded, Some(peek), files.storage())
    }

    /// The body of the in-memory entries of [`DrizzleConfig`].
    pub(super) fn drizzle_held<S: DrizzleSamples>(
        &self,
        frames: Vec<DrizzleFrame<Frame<S>>>,
    ) -> Result<StackProduct, DrizzleError> {
        let held = frames.into_iter().map(|frame| {
            let DrizzleFrame {
                source,
                warp,
                pixel_weight_map,
            } = frame;
            Ok(DrizzleFrame {
                source: Loaded {
                    image: source,
                    kept: None,
                },
                warp,
                pixel_weight_map,
            })
        });
        let storage = RunStorage::new(&self.ingest.config.cache_dir, None);
        self.drizzle(held, None, storage)
    }

    /// Stack the frames registered, then drizzle each: the body every entry point shares.
    ///
    /// Frames arrive as a lazy fallible iterator so the path entries keep one input image
    /// in work. `files` is what the plan read off the files they are decoded from, `None` for
    /// frames handed over.
    fn drizzle<S: DrizzleSamples>(
        &self,
        mut frames: impl ExactSizeIterator<Item = Result<DrizzleFrame<Loaded<Frame<S>>>, DrizzleError>>,
        files: Option<FilesPeek>,
        storage: RunStorage<'_>,
    ) -> Result<StackProduct, DrizzleError> {
        let frame_count = frames.len();
        debug_assert!(
            frame_count > 0,
            "`DrizzleConfig::begin` refuses an empty set"
        );
        let Self {
            config,
            rejection,
            combiner,
            warp,
            planes,
            ingest: run,
        } = self;
        let cancel = &run.ctx.cancel;

        let first = frames.next().expect("frame_count is non-zero")?;
        let input = first.source.image.desc();
        let deposit = Deposit::of(&first.source.image);
        tracing::info!(
            from_files = files.is_some(),
            frame_count,
            input_width = input.width(),
            input_height = input.height(),
            channels = input.channel_count(),
            mosaic = ?deposit.mosaic(),
            sampling = ?config.sampling,
            "Starting drizzle stacking"
        );
        let geometry = DrizzleGeometry::checked(input, deposit, config.sampling)?;
        let PlannedTier { tier, .. } = DrizzleShape {
            geometry,
            planes: *planes,
            frame_count,
            files,
            keeps_sources: storage.kept().is_some(),
            passes: run.ctx.decode.xtrans_passes,
        }
        .run_shape(combiner.planned(), run.budget.workers())
        .tier(run.budget, storage)?;
        let intake = FrameIntake::new(
            IntakePlan {
                desc: input,
                frame_count,
                decode_slots: 1,
                stage: StackingStage::Registering,
            },
            run,
        );

        let mut registered = Vec::with_capacity(frame_count);
        let mut parked = Vec::with_capacity(frame_count);
        let mut warped = None;
        let scratch = WarpScratch::default();
        for (idx, frame) in iter::once(Ok(first)).chain(frames).enumerate() {
            // Between frames, so a cancelled run stops before loading the next one.
            Cancelled::check(cancel).map_err(StackError::from)?;
            let mut frame = frame?;
            let weightless = if let Some(weights) = &frame.pixel_weight_map {
                check_weights(idx, weights, input.size())?;
                flag_weightless(&mut frame.source.image, weights)
            } else {
                false
            };
            let LinearFrame { image, admitted } = S::linear(
                idx,
                &frame.source.image,
                // The cache measured the pixels of no weight too.
                frame.source.measured().filter(|_| !weightless),
                &intake,
            )?;
            let mut result: WarpResult = warped
                .take()
                .unwrap_or_else(|| WarpResult::new(image.desc()));
            let job = Warp {
                transform: &frame.warp,
                params: *warp,
            };
            result.warp_into(&SourceImage::of(&image), job, &scratch);
            drop(image);
            let stored = tier.store(result, admitted, SetKind::Registered)?;
            registered.push(stored.frame);
            warped = stored.returned;
            let DrizzleFrame {
                source,
                warp,
                pixel_weight_map,
            } = frame;
            parked.push(DrizzleFrame {
                // A frame the caller handed over stays where it put it, whatever the tier.
                source: match files {
                    Some(_) => ParkedImage::parked(&tier, source)?,
                    None => ParkedImage::Resident(source.image),
                },
                warp,
                pixel_weight_map,
            });
            intake.complete_one();
        }
        drop((warped, scratch));

        let mut stacked =
            combiner.combine(StoredSet::of_stage(registered, 0, tier, run.monitor())?)?;
        let rejection = rejection.map(|bands| StackRejection::against(bands, &mut stacked.product));
        let mut stage = DrizzleStage::new(StageSpec {
            config,
            geometry,
            stack: &stacked.product,
            rejection,
            planes: *planes,
            weight_kind: stacked.weight_kind,
        });
        let drizzled = StageCounter::new(&run.progress, StackingStage::Drizzling, frame_count);
        for (frame, terms) in parked.into_iter().zip(&stacked.terms) {
            Cancelled::check(cancel).map_err(StackError::from)?;
            let DrizzleFrame {
                source,
                warp,
                pixel_weight_map,
            } = frame;
            let frame = DrizzleFrame {
                source: source.into_resident(),
                warp,
                pixel_weight_map,
            };
            stage.add(&frame, terms);
            drizzled.complete_one();
        }
        Ok(stage.finish())
    }
}

/// Refuse the pixel weights of frame `idx`, of `size`, unless there is one a pixel, finite and at
/// least 0.
fn check_weights(idx: usize, weights: &Buffer2<f32>, size: USize2) -> Result<(), DrizzleError> {
    let plane = FramePlane::PixelWeight;
    if weights.size() != size {
        return Err(StackError::PlaneDimensionMismatch {
            idx,
            plane,
            expected: size,
            actual: weights.size(),
        }
        .into());
    }
    let refused = par::iter(weights.pixels())
        .enumerate()
        .find_first(|(_, value)| !plane.accepts(**value));
    match refused {
        Some((pixel, &value)) => Err(AdmissionError::InvalidQualityPlaneValue {
            idx,
            plane,
            pixel,
            value,
        }
        .into()),
        None => Ok(()),
    }
}

/// Flag the pixels of no weight as measuring nothing, so the registered stack leaves them out as
/// the drizzle does; whether there are any.
fn flag_weightless(image: &mut Frame<impl Samples>, weights: &Buffer2<f32>) -> bool {
    let any = par::iter(weights.pixels()).any(|&weight| weight == 0.0);
    if any {
        image.add_flags_where(QualityFlags::NO_DATA, |idx| weights[idx] == 0.0);
    }
    any
}
