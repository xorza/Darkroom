//! [`FrameRegistrar`]: each registered light's warp, and where it parks.

use common::ErrorChain;
use imaginarium::PlanarDesc;

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::frame_store::storage_tier::{StorageTier, Stored};
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::alignment::Aligned;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::error::AlignStackError;
use crate::registration::error::RegistrationError;
use crate::registration::resample::source_image::SourceImage;
use crate::registration::resample::{Warp, WarpResult, WarpScratch};
use crate::registration::warp_transform::WarpTransform;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// Warps each registered light and parks the warped frame in the tier. The reference parks
/// unwarped.
#[derive(Debug)]
pub(super) struct FrameRegistrar<'a> {
    run: &'a AlignStackRun<'a>,
    tier: &'a StorageTier,
    /// How many lights the run has, and the dimensions every one of them has.
    count: usize,
    desc: PlanarDesc,
    scratch: WarpScratch,
}

#[derive(Debug)]
pub(super) enum Parked {
    Reference(StoredFrame),
    /// Registered and warped: its warped frame, and the fit it was warped by.
    Registered {
        frame: StoredFrame,
        warp: Box<WarpTransform>,
        inliers: usize,
        rms_error: f64,
    },
    /// Left out of the stack: why registration refused it.
    Dropped(RegistrationError),
}

/// A light the registrar is done with, and what was learned of it on the way.
#[derive(Debug)]
pub(super) struct ParkedLight {
    pub(super) parked: Parked,
    pub(super) detection: DetectionDiagnostics,
    pub(super) calibration: Option<CalibrationOutcome>,
}

impl<'a> FrameRegistrar<'a> {
    /// Park `count` lights of `desc` in `tier`, warped as `run` asks.
    pub(super) fn new(
        run: &'a AlignStackRun<'a>,
        tier: &'a StorageTier,
        count: usize,
        desc: PlanarDesc,
    ) -> Self {
        Self {
            run,
            tier,
            count,
            desc,
            scratch: WarpScratch::default(),
        }
    }

    /// Park the reference, which full support and unit interpolation confidence describe unwarped.
    ///
    /// # Errors
    ///
    /// The frame store's.
    pub(super) fn park_reference(
        &self,
        light: DetectedLight,
    ) -> Result<ParkedLight, AlignStackError> {
        let DetectedLight {
            image,
            stars: _,
            admitted,
            detection,
            calibration,
        } = light;
        Ok(ParkedLight {
            parked: Parked::Reference(image.store_reference(self.tier, admitted)?),
            detection,
            calibration,
        })
    }

    /// Warp `light`, the one at `idx`, as it `aligned`, into the set its worker carries in
    /// `warped`, or a new one, and park it. The resident tier keeps the set as the stored frame;
    /// the spilled tier writes it and hands it back to `warped`, so the next light warps into
    /// pages already faulted in.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Cancelled`] when the run was cancelled, or the frame store.
    pub(super) fn park(
        &self,
        warped: &mut Option<WarpResult>,
        idx: usize,
        light: DetectedLight,
        aligned: Aligned,
    ) -> Result<ParkedLight, AlignStackError> {
        if self.run.cancel().is_cancelled() {
            return Err(AlignStackError::Cancelled);
        }
        let DetectedLight {
            image,
            stars: _,
            admitted,
            detection,
            calibration,
        } = light;
        let done = |parked: Parked| ParkedLight {
            parked,
            detection,
            calibration,
        };
        let registration = match aligned {
            Aligned::Registered(registration) => registration,
            Aligned::Dropped(error) => {
                tracing::warn!(
                    light = idx,
                    total = self.count,
                    error = %ErrorChain::new(&error),
                    "registration failed: the light is left out"
                );
                return Ok(done(Parked::Dropped(error)));
            }
        };
        tracing::info!(
            light = idx,
            total = self.count,
            inliers = registration.matches().len(),
            rms = format!("{:.3}", registration.rms_error_px()),
            transform = %registration.warp().linear(),
            "registered"
        );
        let inliers = registration.matches().len();
        let rms_error = registration.rms_error_px();
        let warp = registration.into_warp();
        let mut result = warped.take().unwrap_or_else(|| WarpResult::new(self.desc));
        let image = image.into_resident();
        let job = Warp {
            transform: &warp,
            params: self.run.config.warp,
        };
        result.warp_into(&SourceImage::of(&image), job, &self.scratch);
        drop(image);
        let Stored { frame, returned } = self.tier.store(result, admitted, SetKind::Registered)?;
        *warped = returned;
        Ok(done(Parked::Registered {
            frame,
            warp: Box::new(warp),
            inliers,
            rms_error,
        }))
    }
}
