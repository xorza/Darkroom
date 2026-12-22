//! [`FrameIntake`]: how every entry point takes its frames in, checked and measured, a bounded
//! number at a time.

use std::ops::Range;
use std::sync::OnceLock;

use common::par;
use imaginarium::PlanarDesc;

use crate::error::Cancelled;
use crate::frame::admitted::Admitted;
use crate::frame::frame_facts::FrameFacts;
use crate::frame::frame_stats::{FrameStats, Spreads};
use crate::image::error::FrameDimensionMismatch;
use crate::image::frame::{Frame, Samples};
use crate::ingest::error::AdmissionError;
use crate::ingest::frame_check::FrameCheck;
use crate::ingest::ingest_run::IngestRun;
use crate::ingest::set_facts::SetFacts;
use crate::io::load_ctx::LoadCtx;
use crate::progress::stacking_progress::StackingStage;
use crate::progress::stage_counter::StageCounter;

/// One run's frame intake: it checks and measures each frame, divides threads among concurrent
/// decodes, and takes a bounded number at a time until cancelled, reporting progress.
///
/// Every decoded frame passes the checks before it is parked, in one order (geometry against the
/// run's, facts against frame 0's once known, then samples), and is measured before the warp, a
/// demosaiced frame's noise taken from its mosaic.
///
/// Frames decode beside each other, so frame 0 publishes its facts when checked, and a later frame
/// is compared with them only when already known, so a mismatched set stops before the rest of it
/// decodes. A frame admitted earlier passes unchecked, so when a parallel run fails at a frame,
/// [`Self::settle`] names the failure a sequential admission names. The full comparison, in index
/// order, runs once every frame is in (`SetFacts::check_set`). Refused: admitting frame 0 alone
/// first, about 20% more wall time per run; no check before the set is in, which decodes a whole
/// mismatched set before it fails.
#[derive(Debug)]
pub(crate) struct FrameIntake<'a> {
    desc: PlanarDesc,
    /// Each frame's facts once they passed, by frame index, one writer each. Frame 0's are the
    /// set's.
    facts: Box<[OnceLock<FrameFacts>]>,
    spreads: Spreads,
    ctx: LoadCtx,
    done: StageCounter<'a>,
}

/// What an intake needs besides the run: the frames' shape, count, decode concurrency, the
/// progress stage, and whether each frame's spread is measured, for a normalization that scales
/// frames one by one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IntakePlan {
    pub(crate) desc: PlanarDesc,
    pub(crate) frame_count: usize,
    pub(crate) decode_slots: usize,
    pub(crate) stage: StackingStage,
    pub(crate) spreads: Spreads,
}

impl<'a> FrameIntake<'a> {
    pub(crate) fn new(plan: IntakePlan, run: &'a IngestRun<'_>) -> Self {
        Self {
            desc: plan.desc,
            facts: (0..plan.frame_count).map(|_| OnceLock::new()).collect(),
            spreads: plan.spreads,
            ctx: run.ctx.for_decode_slots(plan.decode_slots.max(1)),
            done: StageCounter::new(&run.progress, plan.stage, plan.frame_count),
        }
    }

    pub(crate) const fn ctx(&self) -> &LoadCtx {
        &self.ctx
    }

    pub(crate) const fn desc(&self) -> PlanarDesc {
        self.desc
    }

    pub(crate) const fn frame_count(&self) -> usize {
        self.facts.len()
    }

    pub(crate) fn admit(
        &self,
        idx: usize,
        image: &Frame<impl Samples>,
    ) -> Result<Admitted, AdmissionError> {
        self.admit_measured(idx, image, None)
    }

    /// Check frame `idx` and take `measured`, what a decode cache measured of this image; only a
    /// spread `measured` lacks is measured again.
    pub(crate) fn admit_measured(
        &self,
        idx: usize,
        image: &Frame<impl Samples>,
        measured: Option<&Admitted>,
    ) -> Result<Admitted, AdmissionError> {
        FrameDimensionMismatch::check(idx, self.desc, image.desc())?;
        let facts = FrameFacts::of(image);
        self.check_facts(idx, &facts)?;
        FrameCheck {
            idx,
            cancel: &self.ctx.cancel,
        }
        .samples(image)?;
        let stats = match measured {
            Some(measured)
                if self.spreads == Spreads::Skipped || measured.stats.spread.is_some() =>
            {
                debug_assert_eq!(measured.facts, facts, "measured of another image");
                measured.stats.clone()
            }
            _ => FrameStats::measure_as(image, self.spreads),
        };
        Ok(Admitted { stats, facts })
    }

    /// Check the facts of frame `idx` against frame 0's, once known, and publish them. Used for a
    /// decoded frame before its samples are checked, and for a frame read back from a kept cache.
    pub(crate) fn check_facts(&self, idx: usize, facts: &FrameFacts) -> Result<(), AdmissionError> {
        if idx != 0
            && let Some(first) = self.facts[0].get()
        {
            SetFacts::of_first(first).check(idx, facts)?;
        }
        self.facts[idx]
            .set(facts.clone())
            .expect("each frame's facts are checked once");
        Ok(())
    }

    /// Count one more frame done and report it; returns the count.
    pub(crate) fn complete_one(&self) -> usize {
        self.done.complete_one()
    }

    /// Run `job` over `frames`, each a frame's index in ascending order, one slot to each frame
    /// in flight and at most `slots.len()` at once, the results in that order. A cancel stops the
    /// frames not yet started.
    pub(crate) fn map<S, R, E>(
        &self,
        frames: impl IntoIterator<Item = usize>,
        slots: &mut [S],
        job: impl Fn(&mut S, usize) -> Result<R, E> + Sync,
    ) -> Result<Vec<R>, E>
    where
        S: Send,
        R: Send,
        E: Send + From<Cancelled> + From<AdmissionError>,
    {
        let frames: Vec<usize> = frames.into_iter().collect();
        debug_assert!(
            frames.is_sorted_by(|a, b| a < b),
            "frames in ascending order"
        );
        par::slots(frames.len(), slots, |slot, at| {
            let idx = frames[at];
            Failed::at(idx, Cancelled::check(&self.ctx.cancel).map_err(E::from))?;
            Failed::at(idx, job(slot, idx))
        })
        .map_err(|failed| self.settle(failed))
    }

    /// [`Self::map`] for jobs whose workers carry nothing from one frame to the next: at most
    /// `width` frames in flight.
    pub(crate) fn map_at_most<R, E>(
        &self,
        idxs: Range<usize>,
        width: usize,
        job: impl Fn(usize) -> Result<R, E> + Sync,
    ) -> Result<Vec<R>, E>
    where
        R: Send,
        E: Send + From<Cancelled> + From<AdmissionError>,
    {
        let start = idxs.start;
        par::slots(idxs.len(), &mut vec![(); width], |(), offset| {
            let idx = start + offset;
            Failed::at(idx, Cancelled::check(&self.ctx.cancel).map_err(E::from))?;
            Failed::at(idx, job(idx))
        })
        .map_err(|failed| self.settle(failed))
    }

    /// [`Self::map`] over `items` the caller hands over, each moved into its job, so a frame's
    /// input is freed as soon as its job is done with it.
    pub(crate) fn map_owned<T, S, R, E>(
        &self,
        items: Vec<T>,
        slots: &mut [S],
        job: impl Fn(&mut S, usize, T) -> Result<R, E> + Sync,
    ) -> Result<Vec<R>, E>
    where
        T: Send,
        S: Send,
        R: Send,
        E: Send + From<Cancelled> + From<AdmissionError>,
    {
        par::slots_owned(items, slots, |slot, idx, item| {
            Failed::at(idx, Cancelled::check(&self.ctx.cancel).map_err(E::from))?;
            Failed::at(idx, job(slot, idx, item))
        })
        .map_err(|failed| self.settle(failed))
    }

    /// The failure a sequential run names for `failed`: a frame below it whose facts differ from
    /// frame 0's comes first ([`Self::first_mismatch`]), as `par::slots` returns the
    /// lowest failure.
    fn settle<E: From<AdmissionError>>(&self, failed: Failed<E>) -> E {
        self.first_mismatch(failed.idx)
            .map_or(failed.error, E::from)
    }

    /// The first frame below `below` whose facts differ from frame 0's, as a sequential admission
    /// names it. `None` when every frame below agrees, or frame 0 has not passed.
    fn first_mismatch(&self, below: usize) -> Option<AdmissionError> {
        let first = SetFacts::of_first(self.facts.first()?.get()?);
        (1..below).find_map(|idx| first.check(idx, self.facts[idx].get()?).err())
    }
}

/// A frame's failure in a parallel run, with the index [`FrameIntake::settle`] checks below.
#[derive(Debug)]
struct Failed<E> {
    idx: usize,
    error: E,
}

impl<E> Failed<E> {
    fn at<T>(idx: usize, result: Result<T, E>) -> Result<T, Self> {
        result.map_err(|error| Self { idx, error })
    }
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use imaginarium::{ChannelLayout, PlanarDesc, RasterFormat};

    use crate::frame::admitted::Admitted;
    use crate::frame::frame_facts::FrameFacts;
    use crate::frame::frame_stats::Spreads;
    use crate::image::linear_image::LinearImage;
    use crate::image::metadata::image_provenance::{
        ColorProvenance, DemosaicProvenance, ImageProvenance, RasterTransfer, RowOrder,
        SourceProvenance,
    };
    use crate::ingest::error::AdmissionError;
    use crate::ingest::frame_intake::{FrameIntake, IntakePlan};
    use crate::ingest::ingest_config::IngestConfig;
    use crate::ingest::ingest_run::IngestRun;
    use crate::internals::images::mono_image;
    use crate::progress::stacking_progress::StackingStage;

    /// The plan of an intake of `frame_count` frames of `desc`, one decode at a time.
    fn plan(desc: PlanarDesc, frame_count: usize, spreads: Spreads) -> IntakePlan {
        IntakePlan {
            desc,
            frame_count,
            decode_slots: 1,
            stage: StackingStage::Loading,
            spreads,
        }
    }

    fn frame(row_order: RowOrder) -> LinearImage {
        let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
        let mut image = LinearImage::from_interleaved(desc, vec![1.0; 4]);
        image.metadata.derived.set_provenance(Some(ImageProvenance {
            source: SourceProvenance::Raster {
                format: RasterFormat::Tiff,
                transfer: RasterTransfer::Float,
            },
            color: ColorProvenance::Monochrome,
            clipped: false,
            demosaic: DemosaicProvenance::None,
            row_order,
        }));
        image
    }

    fn mismatched(error: &AdmissionError) -> usize {
        match error {
            AdmissionError::RowOrderMismatch {
                idx,
                reference_idx: 0,
                ..
            } => *idx,
            error => panic!("a row-order mismatch with frame 0: {error:?}"),
        }
    }

    /// Frames 1 and 3 store their rows bottom-up against frame 0's top-down, and frame 1 is
    /// admitted before frame 0, as a parallel run can: it passes unchecked, and frame 3 fails.
    /// Below frame 3, the first mismatch is frame 1; below frame 1 there is none.
    #[test]
    fn a_frame_admitted_before_frame_0_is_checked_below_a_failure() {
        let config = IngestConfig::default();
        let run = IngestRun::planned(1 << 30, &config);
        let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
        let intake = FrameIntake::new(plan(desc, 4, Spreads::Skipped), &run);
        intake.admit(1, &frame(RowOrder::BottomUp)).unwrap();
        assert!(intake.first_mismatch(4).is_none(), "frame 0 has not passed");
        intake.admit(0, &frame(RowOrder::TopDown)).unwrap();
        intake.admit(2, &frame(RowOrder::TopDown)).unwrap();
        let failed = intake.admit(3, &frame(RowOrder::BottomUp)).unwrap_err();
        assert_eq!(mismatched(&failed), 3);
        assert_eq!(mismatched(&intake.first_mismatch(3).unwrap()), 1);
        assert!(intake.first_mismatch(1).is_none());
    }

    /// A frame 0 read back from a kept cache publishes its facts as a decoded one does: frame 2,
    /// decoded bottom-up, fails at once against its top-down order.
    #[test]
    fn a_reused_frame_0_states_the_sets_facts() {
        let config = IngestConfig::default();
        let run = IngestRun::planned(1 << 30, &config);
        let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
        let intake = FrameIntake::new(plan(desc, 3, Spreads::Skipped), &run);
        intake
            .check_facts(0, &FrameFacts::of(&frame(RowOrder::TopDown)))
            .unwrap();
        let failed = intake.admit(2, &frame(RowOrder::BottomUp)).unwrap_err();
        assert_eq!(mismatched(&failed), 2);
    }

    /// An admission takes what a decode cache measured: a median recorded as 7 stays 7 on a frame
    /// of 0.5. One that measures spreads, which the record lacks, measures again and reads 0.5.
    #[test]
    fn a_measured_frame_is_taken_unless_it_lacks_a_spread() {
        let image = mono_image(USize2::new(8, 8), vec![0.5; 64]);
        let config = IngestConfig::default();
        let run = IngestRun::planned(1 << 30, &config);
        let mut measured = Admitted::measure(&image);
        measured.stats.medians[0] = 7.0;
        let median = |spreads| {
            FrameIntake::new(plan(image.desc(), 1, spreads), &run)
                .admit_measured(0, &image, Some(&measured))
                .unwrap()
                .stats
                .medians[0]
        };
        assert_eq!(median(Spreads::Skipped), 7.0);
        assert_eq!(median(Spreads::Measured), 0.5);
    }
}
