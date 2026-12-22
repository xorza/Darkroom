//! [`FrameRegistrar`]: each light's registration to the reference, its warp, and where it parks.

use common::ErrorChain;
use imaginarium::PlanarDesc;

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::frame_store::storage_tier::{StorageTier, Stored};
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::error::AlignStackError;
use crate::registration::error::RegistrationError;
use crate::registration::reference_catalog::ReferenceCatalog;
use crate::registration::resample::source_image::SourceImage;
use crate::registration::resample::{Warp, WarpResult, WarpScratch};
use crate::registration::warp_transform::WarpTransform;
use crate::star_detection::star::Star;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// Registers each light to the reference's stars, warps it, and parks the warped frame in the
/// tier. The reference parks unwarped.
#[derive(Debug)]
pub(super) struct FrameRegistrar<'a> {
    reference: usize,
    catalog: ReferenceCatalog<'a>,
    run: &'a AlignStackRun<'a>,
    tier: &'a StorageTier,
    count: usize,
    desc: PlanarDesc,
    scratch: WarpScratch,
}

/// The lights a registrar parks: how many, the dimensions every one of them has, and the reference
/// among them with the stars the others register to.
#[derive(Debug)]
pub(super) struct LightSet {
    pub(super) count: usize,
    pub(super) desc: PlanarDesc,
    pub(super) reference: usize,
    pub(super) reference_stars: Vec<Star>,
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
    /// Park `lights` in `tier`, registered and warped as `run` asks.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Reference`] when no light could register to the reference's stars.
    pub(super) fn new(
        run: &'a AlignStackRun<'a>,
        tier: &'a StorageTier,
        lights: LightSet,
    ) -> Result<Self, AlignStackError> {
        let LightSet {
            count,
            desc,
            reference,
            reference_stars,
        } = lights;
        tracing::info!(
            reference,
            ref_stars = reference_stars.len(),
            lights = count,
            "Registering lights to the reference"
        );
        let catalog = run.registrar.reference(reference_stars).map_err(|source| {
            AlignStackError::Reference {
                idx: reference,
                source,
            }
        })?;
        Ok(Self {
            reference,
            catalog,
            run,
            tier,
            count,
            desc,
            scratch: WarpScratch::default(),
        })
    }

    /// Register `light`, the one at `idx`, warp it into the set its worker carries in `warped`, or
    /// a new one, and park it. The resident tier keeps the set as the stored frame; the spilled
    /// tier writes it and hands it back to `warped`, so the next light warps into pages already
    /// faulted in.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Cancelled`] when the run was cancelled, or the frame store.
    pub(super) fn park(
        &self,
        warped: &mut Option<WarpResult>,
        idx: usize,
        light: DetectedLight,
    ) -> Result<ParkedLight, AlignStackError> {
        if self.run.cancel().is_cancelled() {
            return Err(AlignStackError::Cancelled);
        }
        let DetectedLight {
            image,
            stars,
            admitted,
            detection,
            calibration,
        } = light;
        let done = |parked: Parked| ParkedLight {
            parked,
            detection,
            calibration,
        };
        if idx == self.reference {
            // The unwarped reference has full support and unit interpolation confidence.
            return Ok(done(Parked::Reference(
                image.store_reference(self.tier, admitted)?,
            )));
        }

        let registration = match self.catalog.register(&stars) {
            Ok(registration) => registration,
            Err(error) => {
                tracing::info!(
                    light = idx,
                    total = self.count,
                    error = %ErrorChain::new(&error),
                    "registration failed"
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
