//! [`AlignStackRun`]: one registered stack under way, and its two schedules — every light detected
//! before any registers, or each light through all of it in one pass.

use common::{CancelToken, USize2, par};
use glam::DVec2;
use imaginarium::PlanarDesc;

use crate::combine::combiner::Combiner;
use crate::drizzle::checked_drizzle::CheckedDrizzle;
use crate::error::Cancelled;
use crate::frame_store::run_shape::PlannedTier;
use crate::frame_store::run_storage::RunStorage;
use crate::frame_store::set_tier::{End, FrameHome};
use crate::frame_store::storage_tier::StorageTier;
use crate::image::frame_desc;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::frame_intake::{FrameIntake, IntakePlan};
use crate::ingest::ingest_run::IngestRun;
use crate::ingest::parked_image::ParkedImage;
use crate::ingest::set_facts::SetFacts;
use crate::memory::run_plan::{RunPlan, StagePlan};
use crate::pipeline::align_stack_config::AlignStackConfig;
use crate::pipeline::align_stack_result::AlignStackResult;
use crate::pipeline::alignment::{Aligned, Alignment, LightStars};
use crate::pipeline::anchor::Anchor;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::frame_registrar::{FrameRegistrar, LightPlace, ParkedLight};
use crate::pipeline::framing::{Framing, OutputFrame};
use crate::pipeline::group_masters::GroupMasters;
use crate::pipeline::held_reference::{HeldImage, OnAnchor, OwnPixels, ReferenceLight};
use crate::pipeline::light_files::LightFiles;
use crate::pipeline::light_shape::LightShape;
use crate::pipeline::light_source::LightSource;
use crate::pipeline::light_worker::LightWorker;
use crate::pipeline::master_grid::MasterGrid;
use crate::pipeline::prepared_light::PreparedLight;
use crate::pipeline::reference::{Reference, ReferenceCandidate};
use crate::pipeline::registered_set::RegisteredSet;
use crate::progress::stacking_progress::StackingStage;
use crate::progress::stage_counter::StageCounter;
use crate::registration::registrar::Registrar;
use crate::registration::resample::WarpResult;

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
    shape: LightShape,
    tier: StorageTier,
    plan: RunPlan,
    /// How many of the lights were written to `tier`'s scratch to wait for their registration.
    parked_count: u64,
    masters: Option<GroupMasters<'a>>,
}

/// The detected lights a run registers, and those its filter left out.
#[derive(Debug)]
struct Judged {
    kept: Vec<DetectedLight>,
    /// One a light of `kept`.
    candidates: Vec<ReferenceCandidate>,
    left_out: Vec<ParkedLight>,
}

/// The master's frame, and the rest of the run as it is planned on it.
#[derive(Debug)]
struct Framed {
    output: OutputFrame,
    shape: LightShape,
    /// The warp of the lights as it runs.
    warp: StagePlan,
    /// The warped lights' own tier, where they are larger than the first plan took them for.
    larger_tier: Option<StorageTier>,
}

impl AlignStackRun<'_> {
    pub(super) const fn cancel(&self) -> &CancelToken {
        &self.ingest.ctx.cancel
    }

    /// Stack `lights`. Two lights or more from files with [`Reference::Idx`], its own framing and
    /// no filter go in one pass, each prepared, detected, registered, warped and stored by one
    /// worker; otherwise every light is prepared and detected first — the reference, the frame or
    /// the lights to leave out are found among them, or the lights are already in memory — and
    /// parked until it registers.
    pub(super) fn stack(
        &self,
        lights: LightSource<'_>,
    ) -> Result<AlignStackResult, AlignStackError> {
        let own_frame = self.config.framing == Framing::Reference && self.config.filter.is_none();
        match (self.config.reference.named(), lights) {
            (Some(reference), LightSource::Files(files)) if own_frame && files.len() > 1 => {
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
        let shape = lights.shape(ingest)?;
        let shape = match &self.config.reference {
            Reference::Anchor(anchor) => shape.on_master(anchor.size(), true),
            Reference::Auto | Reference::Idx(_) => {
                let own = shape.desc.size();
                shape.on_master(own, self.config.framing != Framing::Reference)
            }
        };
        let shape = shape.drizzled(self.drizzle.as_ref())?;
        let storage = match &lights {
            LightSource::Held(_) => RunStorage::new(&ingest.config.cache_dir, None),
            LightSource::Files(files) => files.storage(),
        };
        let PlannedTier { tier, plan } = shape
            .run_shape(shape.found_reference(combiner.planned(), budget.workers()))
            .tier(budget, storage)?;
        let prepare = plan.stage(LightShape::PREPARE);
        let slots = prepare.width.units;
        let set = tier.set(count, prepare.resident_frames, End::First);
        tracing::info!(
            lights = count,
            budget_mib = budget.usable() / (1024 * 1024),
            concurrency = slots,
            resident = prepare.resident_frames,
            "Preparing lights and detecting stars"
        );

        // Bounded by the plan, which charges each in-flight light its decode and the detector's
        // whole working set. The RAW decode cannot stop midway, so the bound is also what a cancel
        // drains.
        let intake = self.intake(shape.desc, count, slots);
        let mut workers = LightWorker::slots(&self.config.detection, slots);
        let (parked_count, masters) = match &lights {
            LightSource::Files(files) => (
                if files.keeps_planes() {
                    0
                } else {
                    (count - prepare.resident_frames) as u64
                },
                files.masters().cloned(),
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
                let home = set.home(idx);
                let light = files.prepare(
                    idx,
                    intake.ctx(),
                    &mut worker.cosmic_ray,
                    self.drizzled_at(home),
                )?;
                let light = worker
                    .detect(&intake, idx, light)?
                    .try_map(|light| ParkedImage::parked(home, light))?;
                intake.complete_one();
                Ok::<_, AlignStackError>(light)
            })?,
        };
        // Before any light is warped: the intake holds each to the first alone.
        SetFacts::check_set(lights.iter().map(|light| &light.admitted.facts))?;
        Ok(DetectedLights {
            lights,
            shape,
            tier,
            plan,
            parked_count,
            masters,
        })
    }

    /// Leave out the lights the filter judges worse, register the others to the reference or the
    /// anchor, warp each onto the frame the framing gives them, and combine the survivors.
    ///
    /// Every route checked each light's size against the first before detection, so one warp
    /// geometry holds for all.
    fn register_warp_and_stack(
        &self,
        detected: DetectedLights<'_>,
    ) -> Result<AlignStackResult, AlignStackError> {
        let DetectedLights {
            lights,
            shape,
            tier,
            plan,
            parked_count,
            masters,
        } = detected;
        Cancelled::check(self.cancel())?;
        debug_assert!(
            lights
                .iter()
                .all(|light| light.image.desc() == lights[0].image.desc()),
            "every entry checks the size before detection"
        );
        let Judged {
            kept: mut lights,
            candidates,
            mut left_out,
        } = self.judge(lights);
        let ranked = self.config.reference.ranked(&candidates);
        let stars: Vec<LightStars<'_>> = lights
            .iter()
            .zip(&candidates)
            .map(|(light, candidate)| LightStars {
                idx: candidate.idx,
                stars: &light.stars,
            })
            .collect();
        let anchor = self.config.reference.anchor();
        let alignment = match anchor {
            Some(anchor) => Alignment::to_anchor(&stars, &ranked, anchor, &self.registrar)?,
            None => Alignment::found(&stars, &ranked, &self.registrar, self.cancel())?,
        };
        let Framed {
            output,
            shape,
            warp,
            larger_tier,
        } = self.framed(&alignment, shape, &plan)?;
        // A light parked in the first tier is read from there until its drizzle.
        let (tier, _first_tier) = match larger_tier {
            Some(larger) => (larger, Some(tier)),
            None => (tier, None),
        };

        let Alignment {
            reference,
            others,
            on_anchor,
        } = alignment;
        let idxs: Vec<usize> = candidates.iter().map(|candidate| candidate.idx).collect();
        let reference_idx = idxs[reference];
        let held = ReferenceLight {
            idx: reference_idx,
            light: lights
                .remove(reference)
                .try_map(|image| Ok::<_, AlignStackError>(HeldImage::from(image)))?,
            on_anchor: anchor
                .zip(on_anchor)
                .map(|(anchor, registration)| OnAnchor {
                    registration,
                    stars: anchor.stars(),
                }),
        };
        let grid = MasterGrid::new(
            output,
            middle(anchor.map_or_else(|| shape.desc.size(), Anchor::size)),
            shape.desc,
            self.config.warp,
        );
        let own = match self.drizzle {
            None => OwnPixels::Dropped,
            Some(_) if shape.caller_holds() => OwnPixels::Held,
            Some(_) => OwnPixels::Kept,
        };
        let set = tier.set(idxs.len(), warp.resident_frames, End::Last);
        let registrar = FrameRegistrar::new(self, set, grid, own, held)?;
        // Counted once a light is parked; the reference is not registered, so not among them.
        let registering = StageCounter::new(
            &self.ingest.progress,
            StackingStage::Registering,
            others.len(),
        );
        // Taking each detected light by value frees its input as soon as the warped output exists,
        // so this stage never holds the complete input and warped sets at once.
        let mut warped: Vec<Option<WarpResult>> = (0..warp.width.units).map(|_| None).collect();
        let others: Vec<(usize, DetectedLight, Aligned)> = idxs
            .into_iter()
            .filter(|&idx| idx != reference_idx)
            .zip(lights)
            .zip(others)
            .map(|((idx, light), aligned)| (idx, light, aligned))
            .collect();
        left_out.extend(par::slots_owned(
            others,
            &mut warped,
            |warped, place, (idx, light, aligned)| {
                let parked = registrar.park(warped, LightPlace { idx, place }, light, aligned)?;
                registering.complete_one();
                Ok::<_, AlignStackError>(parked)
            },
        )?);
        let mut lights = left_out;
        // The workers' warp sets are a warped frame's worth each, and the registrar holds the
        // reference and a warp's flag planes: the combine sizes its chunks against the memory
        // without them.
        drop(warped);
        lights.push(registrar.into_reference()?);

        RegisteredSet {
            lights,
            reference: reference_idx,
            tier,
            planned: shape.drizzle,
            parked_count,
            masters: masters.as_ref(),
        }
        .combine(self)
    }

    /// `lights` in their order, those the run's filter leaves out apart.
    fn judge(&self, lights: Vec<DetectedLight>) -> Judged {
        let candidates: Vec<ReferenceCandidate> = lights
            .iter()
            .enumerate()
            .map(|(idx, light)| self.candidate(idx, light))
            .collect();
        let Some(filter) = &self.config.filter else {
            return Judged {
                kept: lights,
                candidates,
                left_out: Vec::new(),
            };
        };
        let reasons = filter.dropped(&candidates, self.config.reference.named());
        let mut judged = Judged {
            kept: Vec::with_capacity(lights.len()),
            candidates: Vec::with_capacity(lights.len()),
            left_out: Vec::new(),
        };
        for ((light, candidate), reason) in lights.into_iter().zip(candidates).zip(reasons) {
            if let Some(reason) = reason {
                let light = ParkedLight::dropped(candidate.idx, light, reason);
                judged.left_out.push(light);
            } else {
                judged.kept.push(light);
                judged.candidates.push(candidate);
            }
        }
        judged
    }

    /// The master's frame for the lights of `alignment`, detected as `plan` of `shape` ran, on the
    /// frame of the reference or the anchor. A larger master is planned again from its size, before
    /// any light is warped, and takes a tier of its own.
    fn framed(
        &self,
        alignment: &Alignment,
        shape: LightShape,
        plan: &RunPlan,
    ) -> Result<Framed, AlignStackError> {
        let output = alignment
            .output(self.config.framing, shape.master, shape.desc.size())
            .ok_or(AlignStackError::NoCommonArea)?;
        let warp = plan.stage(LightShape::WARP);
        if output.size == shape.master {
            return Ok(Framed {
                output,
                shape,
                warp,
                larger_tier: None,
            });
        }
        frame_desc::checked(output.size, shape.desc.layout())
            .map_err(AlignStackError::FramedSize)?;
        let larger = output.size.pixel_count() > shape.master.pixel_count();
        let waiting = plan.stage(LightShape::PREPARE).resident_frames;
        let shape = shape
            .detected(output.size, waiting == 0)
            .drizzled(self.drizzle.as_ref())?;
        tracing::info!(
            width = output.size.width,
            height = output.size.height,
            origin = %output.origin,
            "Framed the lights"
        );
        if !larger {
            return Ok(Framed {
                output,
                shape,
                warp,
                larger_tier: None,
            });
        }
        let budget = self.ingest.budget;
        let PlannedTier { tier, plan } = shape
            .warped_run_shape(waiting, self.combiner.planned(), budget.workers())
            .tier(budget, RunStorage::new(&self.ingest.config.cache_dir, None))?;
        Ok(Framed {
            output,
            shape,
            warp: plan.stage(0),
            larger_tier: Some(tier),
        })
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
        let pass = plan.stage(LightShape::PASS);
        let slots = pass.width.units;
        let set = tier.set(count, pass.resident_frames, End::Last);
        tracing::info!(
            lights = count,
            reference,
            budget_mib = budget.usable() / (1024 * 1024),
            concurrency = slots,
            resident = pass.resident_frames,
            "Preparing, detecting and registering lights in one pass"
        );
        let intake = self.intake(shape.desc, count, slots);
        let mut workers = LightWorker::slots(&self.config.detection, slots);

        Cancelled::check(self.cancel())?;
        // The reference decodes alone, on every thread a decode may use.
        let light = files.prepare(
            reference,
            &ingest.ctx,
            &mut workers[0].cosmic_ray,
            self.drizzled_at(set.last()),
        )?;
        let first = workers[0].detect(&intake, reference, light)?;
        let catalog = self
            .registrar
            .reference(first.stars.clone())
            .map_err(|source| AlignStackError::Reference {
                idx: reference,
                source,
            })?;
        let held = |home: FrameHome<'_>, light: DetectedLight<Loaded<LinearImage>>| {
            light.try_map(|light| Ok::<_, AlignStackError>(HeldImage::of_loaded(home, light)))
        };
        let size = shape.desc.size();
        let grid = MasterGrid::new(
            OutputFrame::reference(size),
            middle(size),
            shape.desc,
            self.config.warp,
        );
        let own = if self.drizzle.is_some() {
            OwnPixels::Kept
        } else {
            OwnPixels::Dropped
        };
        let first = ReferenceLight {
            idx: reference,
            light: held(set.last(), first)?,
            on_anchor: None,
        };
        let registrar = FrameRegistrar::new(self, set.clone(), grid, own, first)?;
        intake.complete_one();

        let others = (0..count).filter(|&idx| idx != reference);
        let mut lights = intake.map(others, &mut workers, |worker, idx| {
            // The reference is stored after every other, so those past it move up by one.
            let place = idx - usize::from(idx > reference);
            let home = set.home(place);
            let light = files.prepare(
                idx,
                intake.ctx(),
                &mut worker.cosmic_ray,
                self.drizzled_at(home),
            )?;
            let light = worker.detect(&intake, idx, light)?;
            let aligned = Aligned::of(&catalog, &light.stars);
            let parked = registrar.park(
                &mut worker.warped,
                LightPlace { idx, place },
                held(home, light)?,
                aligned,
            )?;
            intake.complete_one();
            Ok::<_, AlignStackError>(parked)
        })?;
        // A worker's warp set is a warped frame's worth, its detector's pool the planes detection
        // holds, and the registrar's scratch a warp's flag planes: the combine sizes its chunks
        // against the memory without them.
        drop(workers);
        lights.push(registrar.into_reference()?);

        RegisteredSet {
            lights,
            reference,
            tier,
            planned: shape.drizzle,
            // No light waits for its registration, so none is written before it.
            parked_count: 0,
            masters: files.masters(),
        }
        .combine(self)
    }

    /// `home`, where a mosaic waits for its drizzle, in a run that makes one.
    fn drizzled_at<'t>(&self, home: FrameHome<'t>) -> Option<FrameHome<'t>> {
        self.drizzle.map(|_| home)
    }

    /// What `light`, the one at `idx`, offers as the reference: a FWHM only when registration
    /// accepts its stars.
    fn candidate(&self, idx: usize, light: &DetectedLight) -> ReferenceCandidate {
        ReferenceCandidate {
            idx,
            usable: light.stars.iter().filter(|star| !star.saturated).count(),
            median_fwhm: self
                .registrar
                .accepts(&light.stars)
                .then_some(light.detection.median_fwhm)
                .flatten(),
            median_eccentricity: light.detection.median_eccentricity,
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

/// The middle of a frame of `size`, between its outer edges' pixels.
fn middle(size: USize2) -> DVec2 {
    DVec2::new(size.width as f64, size.height as f64) / 2.0
}
