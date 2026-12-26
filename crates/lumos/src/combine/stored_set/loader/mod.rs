//! [`StoredSet::load`]: where the frames of a set of files fit, and each decoded to its place.

use std::path::Path;

use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::planned_combine::{PlannedCombine, PlannedFrames};
use crate::combine::stored_set::frame_step::FrameStep;
use crate::combine::stored_set::{FrameOrigin, StoredSet};
use crate::error::Cancelled;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::decode_cache::DecodeCache;
use crate::frame_store::frame_buffers::NewFrame;
use crate::frame_store::run_shape::{PlannedTier, RunShape};
use crate::frame_store::run_storage::RunWrites;
use crate::frame_store::set_tier::{End, SetTier};
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::frame_store::stored_layout;
use crate::frame_store::stored_layout::StoredLayout;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::error::FrameDescMismatch;
use crate::image::frame::Frame;
use crate::ingest::error::AdmissionError;
use crate::ingest::file_set::{FileSet, FilesPeek, TakenFrame};
use crate::ingest::frame_check::FrameCheck;
use crate::ingest::frame_intake::{FrameIntake, IntakePlan};
use crate::ingest::ingest_run::IngestRun;
use crate::io::decoder::Decoder;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
use crate::progress::stacking_progress::StackingStage;

impl StoredSet {
    /// The frames of `paths`, decoded by `D` into the tier the set fits, the first the reference,
    /// each through `step` when the run has one. Nothing here was warped, so a frame has full
    /// support and unit confidence everywhere unless its source declared pixels with no
    /// measurement.
    ///
    /// A frame through a step is not what its source decodes to, so its decode is read through the
    /// decode cache and the stepped frame goes to the tier, spilled for this run alone when the
    /// tier spills: a later run with another step, or none, would otherwise reuse it.
    pub(crate) fn load<D, S, E>(
        paths: &[&Path],
        step: Option<&S>,
        combine: PlannedCombine,
        run: IngestRun<'_>,
    ) -> Result<Self, E>
    where
        D: Decoder,
        S: FrameStep<Frame<D::Samples>>,
        E: From<StackError> + From<AdmissionError> + From<S::Error> + From<Cancelled> + Send,
    {
        debug_assert!(
            !paths.is_empty(),
            "`StackConfig::begin` refuses an empty set"
        );

        // A decode-level memo: looked up before any decode on every tier. An unstepped frame is its
        // kept planes, mapped from the files whatever the tier, since a mapped plane reads as a
        // resident one does.
        let files = FileSet::<_, D>::new(paths, &run).map_err(StackError::from)?;
        let kept = files.storage().kept().filter(|_| step.is_none());

        // The size drives the in-memory-vs-disk tier decision. A header answers without a decode
        // where the format allows it, so the in-memory path decodes every frame in parallel;
        // otherwise one frame is decoded first, and its decode is the one its turn takes.
        let peek = stack(files.peek(&run.ctx))?;
        let desc = peek.info.desc;
        // Frames of a set share a source, so one frame stands for all, including whether they carry
        // the two quality planes a masked frame does (`FrameInfo::decoded` charges for them).
        let budget = run.budget;
        // A spilled frame writes its planes and samples: its gain is the run's. A frame the decode
        // cache maps is spilled already.
        let spilled = if kept.is_some() {
            0
        } else {
            stored_layout::unwarped_write_bytes(&peek.info) as u64
        };
        let PlannedTier { tier, plan } = stack(
            RunShape {
                frame_count: paths.len(),
                before_bytes: 0,
                stages: stages(combine, peek, paths.len(), budget.workers())
                    .into_iter()
                    .collect(),
                writes: RunWrites {
                    kept_bytes: peek.kept_write_bytes(),
                    spilled_frame_bytes: spilled,
                    spilled_beside_bytes: 0,
                },
                beside_bytes: peek.gains_bytes,
            }
            .tier(budget, files.storage()),
        )?;
        let decode = plan.stage(DECODE);
        tracing::info!(
            frame_count = paths.len(),
            sample_count = desc.sample_count(),
            budget_mib = budget.usable() / (1024 * 1024),
            resident = decode.resident_frames,
            "Image cache storage decision"
        );
        let intake = FrameIntake::new(
            IntakePlan {
                desc,
                frame_count: paths.len(),
                decode_slots: decode.width.units,
                stage: StackingStage::Loading,
            },
            &run,
        );
        let loader = FrameLoader {
            files: &files,
            kept,
            step,
            set: tier.set(paths.len(), decode.resident_frames, End::First),
            intake: &intake,
        };

        let mut slots = vec![(); decode.width.units];
        let frames = intake.map(0..paths.len(), &mut slots, |(), idx| loader.frame::<E>(idx))?;
        tracing::info!(
            frames = frames.len(),
            spilled = tier.spills(),
            "Loaded the frames into their tier"
        );

        // The loader ran each frame's own checks as it decoded, and its facts against frame 0's;
        // the facts a later frame states first are compared here, in order.
        Ok(Self::checked(
            FrameOrigin::Files,
            frames,
            0,
            tier,
            run.into_monitor(),
        )?)
    }
}

/// The stage of [`stages`] that decodes the frames.
const DECODE: usize = 0;

/// The stages of a run that decodes `frame_count` frames such as `peek` reads straight into
/// `combine`, on `workers`: each frame decoded and measured, beside what the peek holds for its
/// frame's decode; the normalization; the combine, whose rows read every frame as it decoded; each
/// beside the source gains the frames share. A frame may carry a mask its decode alone reveals, so
/// the normalization is charged as over a set that shares only some pixels, which holds more than
/// one every frame covers.
fn stages(
    combine: PlannedCombine,
    peek: FilesPeek,
    frame_count: usize,
    workers: usize,
) -> [MemoryStage; 3] {
    let frame = peek.info;
    let desc = frame.desc;
    let decoded = frame.footprint(workers);
    let [normalize, combine] = combine.stages(
        PlannedFrames {
            count: frame_count,
            desc,
            layout: StoredLayout::decoded(desc),
            slots: Slots::new(
                frame.cfa_type.and_then(CfaType::mosaic),
                desc.channel_count(),
            ),
            workers,
        },
        decoded.kept,
    );
    [
        MemoryStage {
            kept_bytes: decoded.kept,
            held_bytes: peek.held_bytes,
            in_flight_bytes: decoded.transient(),
            units: Units::Frames,
            set: FrameSet::Stored,
        },
        normalize,
        combine,
    ]
    .map(|stage| MemoryStage {
        held_bytes: stage.held_bytes + peek.gains_bytes,
        ..stage
    })
}

/// One frame set's load into its tier: where each frame is taken from, decoded through its step or
/// from the decode cache, where it goes, and how it is taken in.
#[derive(Debug)]
struct FrameLoader<'a, D: Decoder, S> {
    files: &'a FileSet<'a, &'a Path, D>,
    /// The decode cache whose planes are the frames: when `keep_cache` asked for one and the run
    /// has no step.
    kept: Option<&'a DecodeCache>,
    step: Option<&'a S>,
    set: SetTier<'a>,
    /// The intake, whose decode context gives each concurrent decode its share of the workers.
    intake: &'a FrameIntake<'a>,
}

impl<D: Decoder, S: FrameStep<Frame<D::Samples>>> FrameLoader<'_, D, S> {
    /// Frame `idx` in its tier: with a decode cache, the planes committed for this source and
    /// decoder, or a decode written there and committed; without one, a decode through the step. A
    /// frame through the step is not what its source decodes to, so it goes to the tier whatever
    /// the cache.
    fn frame<E: From<StackError> + From<S::Error>>(&self, idx: usize) -> Result<StoredFrame, E> {
        if let Some(kept) = self.kept {
            return Ok(self.kept_frame(kept, idx)?);
        }
        let mut image = stack(self.files.decode(idx, self.intake.ctx()))?.image;
        if let Some(step) = self.step {
            step.apply(idx, &mut image)?;
        }
        let admitted = stack(self.intake.admit(idx, &image))?;
        let quality = FrameQuality::for_unwarped(image.flag_counts());
        let frame = stack(self.set.home(idx).store(
            NewFrame {
                image,
                quality,
                pixel_area: 1.0,
            },
            admitted,
            SetKind::Unwarped,
        ))?
        .frame;
        self.intake.complete_one();
        Ok(frame)
    }

    /// Frame `idx` through the decode cache: the planes committed there for its source as it is
    /// now, or a decode written there and committed. The source's identity is read before the
    /// decode and again after it, and a frame whose source changed in between is refused rather
    /// than cached under the identity it had before.
    fn kept_frame(&self, kept: &DecodeCache, idx: usize) -> Result<StoredFrame, StackError> {
        debug_assert!(
            self.step.is_none(),
            "a stepped run stores its frames itself, not as the cache keeps them"
        );
        let (image, source) = match self.files.take(idx, self.intake.ctx())? {
            TakenFrame::Kept(reused) => {
                tracing::debug!(source = %self.files.path(idx).display(), "Reusing existing cache files");
                return self.reused(idx, *reused);
            }
            TakenFrame::Decoded { image, source } => (image, source),
        };
        let admitted = self.intake.admit(idx, &image)?;
        let frame = kept.keep(&source, &image, admitted)?;
        self.intake.complete_one();
        Ok(frame)
    }

    /// Frame `idx` as a run before kept it, held to the set's shape and facts and to the planes'
    /// checks, as a decode is on admission.
    fn reused(&self, idx: usize, frame: StoredFrame) -> Result<StoredFrame, StackError> {
        let desc = self.intake.desc();
        FrameDescMismatch::check(idx, desc, frame.image.desc)?;
        self.intake.check_facts(idx, &frame.admitted.facts)?;
        let check = FrameCheck {
            idx,
            cancel: &self.intake.ctx().cancel,
        };
        check.stored_samples(&frame.image.channels, desc.pixel_count())?;
        // Mapped from disk, so held to the pairing the combine divides by like any other planes.
        check.stored_quality(&frame, desc)?;
        self.intake.complete_one();
        Ok(frame)
    }
}

/// `result` with its error as the stack's: what a load fails with, but for its step.
fn stack<T>(result: Result<T, impl Into<StackError>>) -> Result<T, StackError> {
    result.map_err(Into::into)
}

#[cfg(test)]
mod tests;
