//! [`FrameRegistrar`]: each registered light's warp, and where it parks.

use common::ErrorChain;

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::normalization::fit_scratch::FitScratch;
use crate::combine::normalization::fit_side::FitSide;
use crate::combine::normalization::measured_gain::MeasuredGain;
use crate::combine::normalization::pair_fit::{Fitted, PairFit};
use crate::combine::normalization::star_gain;
use crate::drizzle::drop_source::DropSource;
use crate::error::Cancelled;
use crate::frame::admitted::Admitted;
use crate::frame::frame_norm::FrameNorm;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::set_tier::{SetTier, Stored};
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::ingest::set_facts::SetFacts;
use crate::pipeline::align_stack_run::AlignStackRun;
use crate::pipeline::alignment::Aligned;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::drop_reason::DropReason;
use crate::pipeline::error::AlignStackError;
use crate::pipeline::frame_registration::FrameRegistration;
use crate::pipeline::held_reference::{HeldImage, HeldReference, OwnPixels, ReferenceLight};
use crate::pipeline::master_grid::MasterGrid;
use crate::registration::resample::WarpResult;
use crate::scratch_pool::ScratchPool;
use crate::star_detection::centroid::star_photometry::StarPhotometry;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// Warps each registered light, fits it to the reference while both are in memory, and parks the
/// warped frame where its place in the set says. The reference parks after the others, at the last
/// place.
#[derive(Debug)]
pub(super) struct FrameRegistrar<'a> {
    run: &'a AlignStackRun<'a>,
    set: SetTier<'a>,
    grid: MasterGrid,
    own: OwnPixels,
    reference: HeldReference,
    /// How the lights are fitted; `None` when the run takes each as it stands.
    kind: Option<Fitted>,
    fits: ScratchPool<FitScratch>,
}

#[derive(Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "nearly every light of a run is stacked"
)]
pub(super) enum Parked {
    Stacked {
        frame: StoredFrame,
        /// What the light is drizzled from, in a run that drizzles.
        source: Option<DropSource>,
        registration: FrameRegistration,
    },
    /// Left out of the stack.
    Dropped(DropReason),
}

/// A light among the run's, and its place in the set the warped lights are stored in.
#[derive(Debug, Clone, Copy)]
pub(super) struct LightPlace {
    pub(super) idx: usize,
    pub(super) place: usize,
}

/// A light the run is done with, and what was learned of it on the way.
#[derive(Debug)]
pub(super) struct ParkedLight {
    /// The light's place among the run's.
    pub(super) idx: usize,
    pub(super) parked: Parked,
    pub(super) detection: DetectionDiagnostics,
    pub(super) calibration: Option<CalibrationOutcome>,
}

impl ParkedLight {
    /// `light`, the one at `idx`, left out for `reason`, its pixels freed.
    pub(super) fn dropped<I>(idx: usize, light: DetectedLight<I>, reason: DropReason) -> Self {
        tracing::warn!(
            light = idx,
            reason = %ErrorChain::new(&reason),
            "the light is left out"
        );
        Self {
            idx,
            parked: Parked::Dropped(reason),
            detection: light.detection,
            calibration: light.calibration,
        }
    }
}

impl<'a> FrameRegistrar<'a> {
    /// Park the lights of `run` in `set`, warped onto `grid` and fitted to `reference`, their own
    /// pixels kept as `own` says.
    ///
    /// # Errors
    ///
    /// The frame store's.
    pub(super) fn new(
        run: &'a AlignStackRun<'a>,
        set: SetTier<'a>,
        grid: MasterGrid,
        own: OwnPixels,
        reference: ReferenceLight<'_>,
    ) -> Result<Self, FrameStoreError> {
        let kind = Fitted::of(run.combiner.planned().normalization);
        let photometry = kind == Some(Fitted::Global);
        Ok(Self {
            run,
            own,
            kind,
            reference: HeldReference::new(reference, &grid, set.last(), own, photometry)?,
            set,
            grid,
            fits: ScratchPool::new(()),
        })
    }

    /// Park the reference, once every other light was fitted to it.
    ///
    /// # Errors
    ///
    /// The frame store's.
    pub(super) fn into_reference(self) -> Result<ParkedLight, FrameStoreError> {
        let channels = self.grid.desc().channel_count();
        let norm = self.kind.map(|_| FrameNorm::identity(channels));
        self.reference.park(self.set.last(), norm, self.own)
    }

    /// The norm of `warped`, the light at `idx` admitted as `admitted`, onto the reference, its
    /// gain the one `stars` gave where they did.
    fn norm(
        &self,
        idx: usize,
        warped: &WarpResult,
        admitted: &Admitted,
        stars: Option<&[MeasuredGain]>,
    ) -> Result<Option<FrameNorm>, StackError> {
        let Some(kind) = self.kind else {
            return Ok(None);
        };
        PairFit {
            frame: &FitSide::of_buffers(idx, warped, admitted),
            reference: &self.reference.side(),
            stars,
            desc: self.grid.desc(),
            slots: Slots::new(None, self.grid.desc().channel_count()),
            kind,
            cancel: self.run.cancel(),
        }
        .fit(&mut self.fits.acquire())
        .map(Some)
    }

    /// Warp `light`, the one at `idx` and at `place` of the set, as it `aligned`, into the buffers
    /// its worker carries in `warped`, or new ones, and park it. In memory the buffers are the
    /// stored frame; on the disk they are written and handed back to `warped`, so the next light
    /// warps into pages already faulted in.
    ///
    /// # Errors
    ///
    /// [`AlignStackError::Cancelled`] when the run was cancelled, [`AlignStackError::Admission`]
    /// when the light's facts do not match the reference's, the frame store's, or the
    /// normalization's.
    pub(super) fn park(
        &self,
        warped: &mut Option<WarpResult>,
        LightPlace { idx, place }: LightPlace,
        light: DetectedLight<impl Into<HeldImage>>,
        aligned: Aligned,
    ) -> Result<ParkedLight, AlignStackError> {
        Cancelled::check(self.run.cancel())?;
        SetFacts::check_pair(self.reference.facts(), (idx, &light.admitted.facts))?;
        let registration = match aligned {
            Aligned::Registered(registration) => registration,
            Aligned::Dropped(error) => return Ok(ParkedLight::dropped(idx, light, error.into())),
        };
        let DetectedLight {
            image,
            stars,
            admitted,
            detection,
            calibration,
            mosaic,
        } = light;
        tracing::info!(
            light = idx,
            inliers = registration.matches().len(),
            rms = format!("{:.3}", registration.rms_error_px()),
            transform = %registration.warp().linear(),
            "registered"
        );
        let median_fwhm = detection.median_fwhm;
        let held: HeldImage = image.into();
        let image = &held.image;
        let gains = self
            .reference
            .photometry()
            .zip(median_fwhm)
            .and_then(|(reference, fwhm)| {
                let light = StarPhotometry::measure(image, &admitted.stats, &stars, fwhm);
                star_gain::measured(reference, &light, &registration)
            });
        let median_fwhm = median_fwhm.map(|fwhm| self.grid.fwhm(registration.warp(), fwhm));
        let registration = FrameRegistration::registered(*registration, self.grid.origin());
        let warp = registration.warp().expect("the light registered");
        let mut result = warped
            .take()
            .unwrap_or_else(|| WarpResult::new(self.grid.desc()));
        self.grid.warp_into(&mut result, image, &warp);
        let home = self.set.home(place);
        // A light no drizzle reads again leaves the memory, and the disk, before its warp is stored.
        let source = self.own.source(held, mosaic, home)?;
        let norm = self.norm(idx, &result, &admitted, gains.as_deref())?;
        let Stored { frame, returned } = home.store(result, admitted, SetKind::Registered)?;
        *warped = returned;
        Ok(ParkedLight {
            idx,
            parked: Parked::Stacked {
                frame: StoredFrame {
                    norm,
                    median_fwhm,
                    ..frame
                },
                source,
                registration,
            },
            detection,
            calibration,
        })
    }
}
