//! [`AlignStackRun`]: one registered stack under way, and its two schedules — every light detected
//! before any registers, or each light through all of it in one pass.

use common::{CancelToken, par};
use imaginarium::PlanarDesc;

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::combine::combiner::Combiner;
use crate::drizzle::checked_drizzle::CheckedDrizzle;
use crate::drizzle::planned_drizzle::PlannedDrizzle;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::run_shape::PlannedTier;
use crate::frame_store::run_storage::RunStorage;
use crate::frame_store::storage_tier::StorageTier;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::frame_intake::{FrameIntake, IntakePlan};
use crate::ingest::ingest_run::IngestRun;
use crate::ingest::parked_image::ParkedImage;
use crate::pipeline::align_stack_config::AlignStackConfig;
use crate::pipeline::align_stack_result::AlignStackResult;
use crate::pipeline::alignment::{Aligned, Alignment};
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::frame_registrar::FrameRegistrar;
use crate::pipeline::held_reference::HeldImage;
use crate::pipeline::light_files::LightFiles;
use crate::pipeline::light_shape::LightShape;
use crate::pipeline::light_source::LightSource;
use crate::pipeline::light_worker::LightWorker;
use crate::pipeline::prepared_light::PreparedLight;
use crate::pipeline::reference::{Reference, ReferenceCandidate};
use crate::pipeline::registered_set::RegisteredSet;
use crate::progress::stacking_progress::StackingStage;
use crate::progress::stage_counter::StageCounter;
use crate::registration::registrar::Registrar;
use crate::registration::resample::WarpResult;
use crate::star_detection::star::Star;

/// One registered stack under way: what it was asked to do, and the memory reading, decode policy,
/// cancel token and progress it took at its entry.
#[derive(Debug)]
pub(super) struct AlignStackRun<'a> {
    pub(super) config: &'a AlignStackConfig,
    pub(super) registrar: Registrar,
    pub(super) combiner: Combiner,
    pub(super) drizzle: Option<CheckedDrizzle<'a>>,
    pub(super) ingest: IngestRun<'a>,
}

/// Every light detected, and what the plan and the source say of the rest of the run.
#[derive(Debug)]
struct DetectedLights<'a> {
    lights: Vec<DetectedLight>,
    tier: StorageTier,
    /// How many lights are warped at once.
    warp_width: usize,
    /// How many of the lights were written to `tier`'s scratch to wait for their registration.
    parked_count: u64,
    masters: Option<&'a CalibrationMasters>,
    /// The drizzle after the lights' combine, for a run asked for one.
    planned: Option<PlannedDrizzle>,
}

impl AlignStackRun<'_> {
    pub(super) const fn cancel(&self) -> &CancelToken {
        &self.ingest.ctx.cancel
    }

    /// Stack `lights`. Lights from files with [`Reference::Idx`] go in one pass, each prepared,
    /// detected, registered, warped and stored by one worker; otherwise every light is prepared
    /// and detected first — the reference is found among them, or the lights are already in memory —
    /// and parked until it registers.
    pub(super) fn stack(
        &self,
        lights: LightSource<'_>,
    ) -> Result<AlignStackResult, AlignStackError> {
        match (self.config.reference, lights) {
            (Reference::Idx(reference), LightSource::Files(files)) => {
                self.stack_in_one_pass(&files, reference)
            }
            (_, lights) => {
                let detected = self.detect(lights)?;
                self.register_warp_and_stack(detected)
            }
        }
    }

    /// Plan the run, then decode or take each light, check and measure it, detect its stars and
    /// park it where the tier says, as many at once as the plan allows.
    ///
    /// The statistics are measured before the warp correlates neighbouring pixels, while the frame
    /// is in hand: a spilled frame would otherwise be read back for them. A demosaiced light's
    /// noise is the one its demosaic measured on the mosaic.
    fn detect<'l>(&self, lights: LightSource<'l>) -> Result<DetectedLights<'l>, AlignStackError> {
        let Self {
            combiner, ingest, ..
        } = self;
        let count = lights.len();
        debug_assert!(count > 0, "each entry refuses an empty set");
        let budget = ingest.budget;
        let shape = lights.shape(ingest)?.drizzled(self.drizzle.as_ref())?;
        let storage = match &lights {
            LightSource::Held(_) => RunStorage::new(&ingest.config.cache_dir, None),
            LightSource::Files(files) => files.storage(),
        };
        let PlannedTier { tier, plan } = shape
            .run_shape(shape.found_reference(combiner.planned(), budget.workers()))
            .tier(budget, storage)?;
        let slots = plan.width(LightShape::PREPARE);
        tracing::info!(
            lights = count,
            budget_mb = budget.usable() / (1024 * 1024),
            concurrency = slots,
            spilling = tier.spills(),
            "Preparing lights and detecting stars"
        );

        // Bounded by the plan, which charges each in-flight light its decode and the detector's
        // whole working set. The RAW decode cannot stop midway, so the bound is also what a cancel
        // drains.
        let intake = self.intake(shape.desc, count, slots);
        let mut workers = LightWorker::slots(&self.config.detection, slots);
        // The lights of a run share a source, so parking wrote all of them or none.
        let (parked_count, masters) = match &lights {
            LightSource::Files(files) => (
                if tier.spills() && !files.keeps_planes() {
                    count as u64
                } else {
                    0
                },
                files.masters(),
            ),
            LightSource::Held(_) => (0, None),
        };
        let lights = match lights {
            // A held light stays where the caller put it, whatever the tier.
            LightSource::Held(frames) => {
                intake.map_owned(frames, &mut workers, |worker, idx, image| {
                    let light = PreparedLight::read(Loaded { image, kept: None });
                    let light = worker.detect(&intake, idx, light)?.try_map(|light| {
                        Ok::<_, AlignStackError>(ParkedImage::Resident(light.image))
                    })?;
                    intake.complete_one();
                    Ok::<_, AlignStackError>(light)
                })?
            }
            LightSource::Files(files) => intake.map(0..count, &mut workers, |worker, idx| {
                let light = files.prepare(
                    idx,
                    intake.ctx(),
                    &mut worker.cosmic_ray,
                    self.drizzled_in(&tier),
                )?;
                let light = worker
                    .detect(&intake, idx, light)?
                    .try_map(|light| ParkedImage::parked(&tier, light))?;
                intake.complete_one();
                Ok::<_, AlignStackError>(light)
            })?,
        };
        Ok(DetectedLights {
            lights,
            tier,
            warp_width: plan.width(LightShape::WARP),
            parked_count,
            masters,
            planned: shape.drizzle,
        })
    }

    /// Register every light to the chosen reference, warp it, and combine the survivors.
    ///
    /// Every route checked each light's dimensions against the first before detection: `warp`
    /// reprojects into the *source* frame's grid, so a mismatch would reach the combine as
    /// differently-sized planes.
    fn register_warp_and_stack(
        &self,
        detected: DetectedLights<'_>,
    ) -> Result<AlignStackResult, AlignStackError> {
        let DetectedLights {
            mut lights,
            tier,
            warp_width,
            parked_count,
            masters,
            planned,
        } = detected;
        let count = lights.len();
        if self.cancel().is_cancelled() {
            return Err(AlignStackError::Cancelled);
        }
        debug_assert!(
            lights
                .iter()
                .all(|light| light.image.desc() == lights[0].image.desc()),
            "every entry checks the dimensions before detection"
        );
        let candidates: Vec<ReferenceCandidate> =
            lights.iter().map(|light| self.candidate(light)).collect();
        let ranked = self.config.reference.ranked(&candidates);
        let stars: Vec<&[Star]> = lights.iter().map(|light| light.stars.as_slice()).collect();
        let Alignment { reference, others } =
            Alignment::found(&stars, &ranked, &self.registrar, self.cancel())?;
        let first = lights
            .remove(reference)
            .try_map(|image| Ok::<_, AlignStackError>(HeldImage::from(image)))?;
        let registrar = FrameRegistrar::new(self, &tier, count, reference, first);
        // Counted once a light is parked; the reference is not registered, so not among them.
        let registering =
            StageCounter::new(&self.ingest.progress, StackingStage::Registering, count - 1);
        // Taking each detected light by value frees its input as soon as the warped output exists,
        // so this stage never holds the complete input and warped sets at once.
        let mut warped: Vec<Option<WarpResult>> = (0..warp_width).map(|_| None).collect();
        let others: Vec<(DetectedLight, Aligned)> = lights.into_iter().zip(others).collect();
        let mut lights = par::slots_owned(others, &mut warped, |warped, pos, (light, aligned)| {
            let idx = Alignment::light_idx(reference, pos);
            let parked = registrar.park(warped, idx, light, aligned)?;
            registering.complete_one();
            Ok::<_, AlignStackError>(parked)
        })?;
        // The workers' warp sets are a warped frame's worth each, and the registrar holds the
        // reference and a warp's flag planes: the combine sizes its chunks against the memory
        // without them.
        drop(warped);
        lights.insert(reference, registrar.into_reference()?);

        RegisteredSet {
            lights,
            tier,
            planned,
            parked_count,
            masters,
        }
        .combine(self)
    }

    /// Stack `files` against the light at index `reference` in one pass: the reference is prepared
    /// and detected first and alone, then each worker takes a light through its preparation,
    /// detection, registration, warp and store, so a light is written once and no prepared set is
    /// parked. The pass reports as one stage, a light counted once it is parked.
    fn stack_in_one_pass(
        &self,
        files: &LightFiles<'_>,
        reference: usize,
    ) -> Result<AlignStackResult, AlignStackError> {
        let Self {
            combiner, ingest, ..
        } = self;
        let count = files.len();
        let budget = ingest.budget;
        let shape = files.shape(ingest)?.drizzled(self.drizzle.as_ref())?;
        let PlannedTier { tier, plan } = shape
            .run_shape(shape.named_reference(combiner.planned(), budget.workers()))
            .tier(budget, files.storage())?;
        let workers = plan.width(LightShape::PASS);
        tracing::info!(
            lights = count,
            reference,
            budget_mb = budget.usable() / (1024 * 1024),
            concurrency = workers,
            spilling = tier.spills(),
            "Preparing, detecting and registering lights in one pass"
        );
        let slots = workers.min(count);
        let intake = self.intake(shape.desc, count, slots);
        let mut workers = LightWorker::slots(&self.config.detection, slots);

        if self.cancel().is_cancelled() {
            return Err(AlignStackError::Cancelled);
        }
        // The reference decodes alone, on every thread a decode may use.
        let light = files.prepare(
            reference,
            &ingest.ctx,
            &mut workers[0].cosmic_ray,
            self.drizzled_in(&tier),
        )?;
        let first = workers[0].detect(&intake, reference, light)?;
        let catalog = self
            .registrar
            .reference(first.stars.clone())
            .map_err(|source| AlignStackError::Reference {
                idx: reference,
                source,
            })?;
        let first =
            first.try_map(|light| Ok::<_, AlignStackError>(HeldImage::of_loaded(&tier, light)))?;
        let registrar = FrameRegistrar::new(self, &tier, count, reference, first);
        intake.complete_one();

        let others = (0..count).filter(|&idx| idx != reference);
        let mut lights = intake.map(others, &mut workers, |worker, idx| {
            let light = files.prepare(
                idx,
                intake.ctx(),
                &mut worker.cosmic_ray,
                self.drizzled_in(&tier),
            )?;
            let light = worker.detect(&intake, idx, light)?;
            let aligned = Aligned::of(&catalog, &light.stars);
            let light = self.held(&tier, light)?;
            let parked = registrar.park(&mut worker.warped, idx, light, aligned)?;
            intake.complete_one();
            Ok::<_, AlignStackError>(parked)
        })?;
        // A worker's warp set is a warped frame's worth, its detector's pool the planes detection
        // holds, and the registrar's scratch a warp's flag planes: the combine sizes its chunks
        // against the memory without them.
        drop(workers);
        lights.insert(reference, registrar.into_reference()?);

        RegisteredSet {
            lights,
            tier,
            planned: shape.drizzle,
            // No light waits for its registration, so none is written before it.
            parked_count: 0,
            masters: files.masters(),
        }
        .combine(self)
    }

    /// `tier`, where a mosaic waits for its drizzle, in a run that makes one.
    fn drizzled_in<'t>(&self, tier: &'t StorageTier) -> Option<&'t StorageTier> {
        self.drizzle.map(|_| tier)
    }

    /// `light` in memory for its warp, and in `tier` too where it is drizzled as it is.
    fn held(
        &self,
        tier: &StorageTier,
        light: DetectedLight<Loaded<LinearImage>>,
    ) -> Result<DetectedLight<HeldImage>, FrameStoreError> {
        let drizzled = self.drizzle.is_some() && light.mosaic.is_none();
        light.try_map(|light| {
            if drizzled {
                HeldImage::parked(tier, light)
            } else {
                Ok(HeldImage::of_loaded(tier, light))
            }
        })
    }

    /// What `light` offers as the reference: a FWHM only when registration accepts its stars.
    fn candidate(&self, light: &DetectedLight) -> ReferenceCandidate {
        ReferenceCandidate {
            usable: light.stars.iter().filter(|star| !star.saturated).count(),
            median_fwhm: self
                .registrar
                .accepts(&light.stars)
                .then_some(light.detection.median_fwhm)
                .flatten(),
        }
    }

    fn intake(&self, desc: PlanarDesc, count: usize, slots: usize) -> FrameIntake<'_> {
        FrameIntake::new(
            IntakePlan {
                desc,
                frame_count: count,
                decode_slots: slots,
                stage: StackingStage::Preparing,
            },
            &self.ingest,
        )
    }
}
