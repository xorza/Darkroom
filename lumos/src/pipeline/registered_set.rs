//! [`RegisteredSet`]: every light's registration outcome, and the combine of the survivors.

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::combine::stored_set::StoredSet;
use crate::frame_store::storage_tier::StorageTier;
use crate::pipeline::align_stack_result::{AlignStackResult, LightOutcome};
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::frame_registrar::{Parked, ParkedLight};
use crate::pipeline::frame_registration::FrameRegistration;

/// Every light parked, in input order, with the tier the frames are parked in and what the run's
/// report states of them.
#[derive(Debug)]
pub(super) struct RegisteredSet<'a> {
    pub(super) lights: Vec<ParkedLight>,
    pub(super) tier: StorageTier,
    /// How many calibrated lights were written to disk before their registration.
    pub(super) parked_count: u64,
    /// The masters the lights were calibrated by, when the run calibrated them.
    pub(super) masters: Option<&'a CalibrationMasters>,
}

impl RegisteredSet<'_> {
    /// Combine the lights that registered, under `run`.
    pub(super) fn combine(
        self,
        run: &AlignStackRun<'_>,
    ) -> Result<AlignStackResult, AlignStackError> {
        let cancel = run.cancel();
        if cancel.is_cancelled() {
            return Err(AlignStackError::Cancelled);
        }
        let calibration = self.masters.map(|masters| {
            masters.report(self.lights.iter().filter_map(|light| light.calibration))
        });
        let total = self.lights.len();
        let mut frames = Vec::with_capacity(total);
        let mut survivors = Vec::with_capacity(total);
        let mut lights = Vec::with_capacity(total);
        let mut dropped = Vec::new();
        // The master follows the alignment anchor, not whichever frame reaches the combine first.
        let mut reference = None;
        // Ascending without a sort: the lights are in input order.
        for (idx, light) in self.lights.into_iter().enumerate() {
            let ParkedLight {
                parked, detection, ..
            } = light;
            let (frame, registration) = match parked {
                Parked::Reference(frame) => {
                    reference = Some(frames.len());
                    (Some(frame), FrameRegistration::Reference)
                }
                Parked::Registered {
                    frame,
                    warp,
                    inliers,
                    rms_error,
                } => (
                    Some(frame),
                    FrameRegistration::Registered {
                        warp,
                        inliers,
                        rms_error,
                    },
                ),
                Parked::Dropped(error) => (None, FrameRegistration::Dropped(error)),
            };
            match frame {
                Some(frame) => {
                    frames.push(frame);
                    survivors.push(idx);
                }
                None => dropped.push(idx),
            }
            lights.push(LightOutcome {
                detection,
                registration,
            });
        }
        tracing::info!(
            aligned = frames.len(),
            dropped = dropped.len(),
            "Registration complete"
        );

        // Only the reference survived: every other light dropped. A lone reference input is fine;
        // nothing aligned out of more than one input is an error.
        if frames.len() <= 1 && total > 1 {
            let first = lights
                .into_iter()
                .find_map(|light| match light.registration {
                    FrameRegistration::Dropped(error) => Some(Box::new(error)),
                    _ => None,
                })
                .expect("every light but the reference was dropped");
            return Err(AlignStackError::AllFramesDropped {
                count: total - 1,
                first,
            });
        }

        tracing::info!(frames = frames.len(), "Stacking aligned frames");
        let mut product = StoredSet::of_stage(
            frames,
            reference.expect("the reference is parked, never dropped"),
            self.tier,
            run.ingest.monitor(),
        )
        .and_then(|set| run.combiner.combine(set))
        .map(|combined| combined.product)
        // The combine numbers the survivors by position; the caller numbers its lights.
        .map_err(|error| error.renumbered(&survivors))?;
        tracing::info!("Stack complete");
        product.report.memory.parked_lights = self.parked_count;
        product.report.calibration = calibration;

        Ok(AlignStackResult::new(product, lights))
    }
}
