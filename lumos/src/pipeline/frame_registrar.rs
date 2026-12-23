//! [`FrameRegistrar`]: each registered light's warp, and where it parks.

use common::ErrorChain;
use glam::DVec2;
use imaginarium::PlanarDesc;

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::fit_scratch::FitScratch;
use crate::combine::normalization::fit_side::FitSide;
use crate::combine::normalization::pair_fit::{Fitted, PairFit};
use crate::combine::normalization::star_gain::StarGain;
use crate::drizzle::drop_source::DropSource;
use crate::frame::admitted::Admitted;
use crate::frame::frame_norm::FrameNorm;
use crate::frame_store::storage_tier::{StorageTier, Stored};
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::alignment::Aligned;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::held_reference::{HeldImage, HeldReference};
use crate::registration::error::RegistrationError;
use crate::registration::resample::source_image::SourceImage;
use crate::registration::resample::{Warp, WarpResult, WarpScratch};
use crate::registration::warp_transform::WarpTransform;
use crate::scratch_pool::ScratchPool;
use crate::star_detection::centroid::star_photometry::StarPhotometry;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// Warps each registered light, fits it to the reference while both are in memory, and parks the
/// warped frame in the tier. The reference parks unwarped, after the others.
#[derive(Debug)]
pub(super) struct FrameRegistrar<'a> {
    run: &'a AlignStackRun<'a>,
    tier: &'a StorageTier,
    reference: HeldReference,
    /// How the lights are fitted; `None` when the run takes each as it stands.
    kind: Option<Fitted>,
    /// How many lights the run has, and the dimensions every one of them has.
    count: usize,
    desc: PlanarDesc,
    scratch: WarpScratch,
    fits: ScratchPool<FitScratch>,
}

#[derive(Debug)]
pub(super) enum Parked {
    Reference {
        frame: StoredFrame,
        /// What the light is drizzled from, in a run that drizzles.
        source: Option<DropSource>,
    },
    /// Registered and warped: its warped frame, and the fit it was warped by.
    Registered {
        frame: StoredFrame,
        source: Option<DropSource>,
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
    /// Park the `count` lights of `run` in `tier`, fitted to `reference`, the one at `idx`.
    pub(super) fn new(
        run: &'a AlignStackRun<'a>,
        tier: &'a StorageTier,
        count: usize,
        idx: usize,
        reference: DetectedLight<HeldImage>,
    ) -> Self {
        let kind = Fitted::of(run.combiner.planned().normalization);
        let reference = HeldReference::new(idx, reference, kind == Some(Fitted::Global));
        Self {
            run,
            tier,
            kind,
            count,
            desc: reference.desc(),
            reference,
            scratch: WarpScratch::default(),
            fits: ScratchPool::new(()),
        }
    }

    /// Park the reference, once every other light was fitted to it.
    ///
    /// # Errors
    ///
    /// The frame store's.
    pub(super) fn into_reference(self) -> Result<ParkedLight, AlignStackError> {
        let norm = self
            .kind
            .map(|_| FrameNorm::identity(self.desc.channel_count()));
        let drizzles = self.run.drizzle.is_some();
        Ok(self.reference.park(self.tier, norm, drizzles)?)
    }

    /// The norm of `warped`, the light at `idx` admitted as `admitted`, onto the reference, its
    /// gain the one `stars` gave where they did.
    fn norm(
        &self,
        idx: usize,
        warped: &WarpResult,
        admitted: &Admitted,
        stars: Option<&[StarGain]>,
    ) -> Result<Option<FrameNorm>, StackError> {
        let Some(kind) = self.kind else {
            return Ok(None);
        };
        PairFit {
            frame: &FitSide::of_buffers(idx, warped, admitted),
            reference: &self.reference.side(),
            stars,
            desc: self.desc,
            slots: Slots::new(None, self.desc.channel_count()),
            kind,
            cancel: self.run.cancel(),
        }
        .fit(&mut self.fits.acquire())
        .map(Some)
    }

    /// Warp `light`, the one at `idx`, as it `aligned`, into the set its worker carries in
    /// `warped`, or a new one, and park it. The resident tier keeps the set as the stored frame;
    /// the spilled tier writes it and hands it back to `warped`, so the next light warps into
    /// pages already faulted in.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Cancelled`] when the run was cancelled, the frame store's, or the
    /// normalization's.
    pub(super) fn park(
        &self,
        warped: &mut Option<WarpResult>,
        idx: usize,
        light: DetectedLight<impl Into<HeldImage>>,
        aligned: Aligned,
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
            mosaic,
        } = light;
        let median_fwhm = detection.median_fwhm.filter(|&fwhm| fwhm > 0.0);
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
        let held: HeldImage = image.into();
        let image = &held.image;
        let gains = self
            .reference
            .photometry()
            .zip(median_fwhm)
            .and_then(|(reference, fwhm)| {
                let light = StarPhotometry::measure(image, &admitted.stats, &stars, fwhm);
                StarGain::of(reference, &light, &registration)
            });
        let warp = registration.into_warp();
        // A pixel of the reference is `|J|` of the light's.
        let centre = DVec2::new(self.desc.width() as f64, self.desc.height() as f64) / 2.0;
        let area = warp.jacobian(centre).determinant();
        let mut result = warped.take().unwrap_or_else(|| WarpResult::new(self.desc));
        let job = Warp {
            transform: &warp,
            params: self.run.config.warp,
        };
        result.warp_into(&SourceImage::of(image), job, &self.scratch);
        // A light no drizzle reads again leaves the memory, and the disk, before its warp is stored.
        let source = self.run.drizzle.map(|_| {
            mosaic.map_or_else(
                || DropSource::Linear(held.into_parked()),
                DropSource::Mosaic,
            )
        });
        let norm = self.norm(idx, &result, &admitted, gains.as_deref())?;
        let Stored { frame, returned } = self.tier.store(result, admitted, SetKind::Registered)?;
        let frame = StoredFrame {
            norm,
            median_fwhm: median_fwhm.map(|fwhm| fwhm / area.abs().sqrt() as f32),
            ..frame
        };
        *warped = returned;
        Ok(done(Parked::Registered {
            frame,
            source,
            warp: Box::new(warp),
            inliers,
            rms_error,
        }))
    }
}
