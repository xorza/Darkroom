//! [`RegisteredSet`]: every light's registration outcome, and the combine of the survivors.

use crate::combine::stored_set::StoredSet;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drop_source::DropSource;
use crate::drizzle::planned_drizzle::PlannedDrizzle;
use crate::error::Cancelled;
use crate::frame_store::storage_tier::StorageTier;
use crate::pipeline::align_stack_result::{AlignStackResult, LightOutcome};
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::drop_reason::DropReason;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::frame_registrar::{Parked, ParkedLight};
use crate::pipeline::frame_registration::FrameRegistration;
use crate::pipeline::group_masters::GroupMasters;

/// Every light parked, with the tier the frames are parked in and what the run's
/// report states of them.
#[derive(Debug)]
pub(super) struct RegisteredSet<'a> {
    pub(super) lights: Vec<ParkedLight>,
    /// The place of the reference among the run's lights.
    pub(super) reference: usize,
    pub(super) tier: StorageTier,
    /// The drizzle after the lights' combine, for a run asked for one.
    pub(super) planned: Option<PlannedDrizzle>,
    /// How many calibrated lights were written to disk before their registration.
    pub(super) parked_count: u64,
    /// The masters the lights were calibrated by, when the run calibrated them.
    pub(super) masters: Option<&'a GroupMasters<'a>>,
}

impl RegisteredSet<'_> {
    /// Combine the lights that registered, under `run`, then drizzle them where it asks.
    pub(super) fn combine(
        self,
        run: &AlignStackRun<'_>,
    ) -> Result<AlignStackResult, AlignStackError> {
        let cancel = run.cancel();
        Cancelled::check(cancel)?;
        let mut parked = self.lights;
        parked.sort_unstable_by_key(|light| light.idx);
        let calibration = self
            .masters
            .map(|masters| masters.report(parked.iter().filter_map(|light| light.calibration)));
        let total = parked.len();
        let mut frames = Vec::with_capacity(total);
        let mut sources: Vec<DrizzleFrame<DropSource>> = Vec::with_capacity(total);
        let mut survivors = Vec::with_capacity(total);
        let mut lights = Vec::with_capacity(total);
        // The master follows the reference, not whichever frame reaches the combine first.
        let mut reference = None;
        for (idx, light) in parked.into_iter().enumerate() {
            debug_assert_eq!(light.idx, idx, "a run parks each of its lights once");
            let registration = match light.parked {
                Parked::Stacked {
                    frame,
                    source,
                    registration,
                } => {
                    if idx == self.reference {
                        reference = Some(frames.len());
                    }
                    frames.push(frame);
                    survivors.push(idx);
                    sources.extend(
                        source
                            .zip(registration.warp())
                            .map(|(source, warp)| DrizzleFrame::new(source, warp)),
                    );
                    registration
                }
                Parked::Dropped(reason) => FrameRegistration::Dropped(reason),
            };
            lights.push(LightOutcome {
                detection: light.detection,
                registration,
            });
        }
        tracing::info!(
            aligned = frames.len(),
            dropped = total - frames.len(),
            "Registration complete"
        );

        // Only the reference survived: every other light dropped. A lone reference input is fine;
        // nothing aligned out of more than one input is an error.
        if frames.len() <= 1 && total > 1 {
            // A filter leaves out a share of the lights alone, so the ones that did not register
            // are the reason.
            let first = lights
                .into_iter()
                .filter_map(|light| match light.registration {
                    FrameRegistration::Dropped(reason) => Some(reason),
                    _ => None,
                })
                .min_by_key(|reason| !matches!(reason, DropReason::Unregistered(_)))
                .expect("every light but the reference was dropped");
            return Err(AlignStackError::AllFramesDropped {
                count: total - 1,
                first: Box::new(first),
            });
        }

        tracing::info!(frames = frames.len(), "Stacking aligned frames");
        let mut stacked = StoredSet::of_stage(
            frames,
            reference.expect("the reference is parked, never dropped"),
            self.tier,
            run.ingest.monitor(),
        )
        .and_then(|set| run.combiner.combine(set))
        // The combine numbers the survivors by position; the caller numbers its lights.
        .map_err(|error| error.renumbered(&survivors))?;
        tracing::info!("Stack complete");
        stacked.product.report.memory.parked_lights = self.parked_count;
        stacked.product.report.calibration = calibration;
        let drizzled = run
            .drizzle
            .zip(self.planned)
            .map(|(drizzle, planned)| drizzle.after(&mut stacked, planned, sources, &run.ingest))
            .transpose()?;

        Ok(AlignStackResult::new(
            stacked.product,
            drizzled,
            lights,
            self.reference,
        ))
    }
}
