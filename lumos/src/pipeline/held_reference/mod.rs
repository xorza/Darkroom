//! [`HeldReference`]: the reference light in memory, which every other light is fitted to as it
//! parks.

use imaginarium::PlanarDesc;

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::combine::normalization::fit_side::FitSide;
use crate::drizzle::drop_source::DropSource;
use crate::frame::admitted::Admitted;
use crate::frame::frame_norm::FrameNorm;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::frame_buffers::NewFrame;
use crate::frame_store::storage_tier::StorageTier;
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::frame_store::stored_image::StoredImage;
use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::parked_image::ParkedImage;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::frame_registrar::{Parked, ParkedLight};
use crate::star_detection::centroid::star_photometry::StarPhotometry;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// A light in memory for its warp, or as the reference, and its planes on the disk where a run
/// that spills has them.
#[derive(Debug)]
pub(super) struct HeldImage {
    pub(super) image: LinearImage,
    parked: Option<StoredImage>,
}

impl HeldImage {
    /// `light` as its preparation left it, with the planes the decode cache keeps of it where
    /// `tier` spills.
    pub(super) fn of_loaded(tier: &StorageTier, light: Loaded<LinearImage>) -> Self {
        let Loaded { image, kept } = light;
        Self {
            image,
            parked: kept.filter(|_| tier.spills()).map(|kept| kept.image),
        }
    }

    /// [`Self::of_loaded`], its planes written where `tier` spills and nothing keeps them, for a
    /// stage after the light's own.
    pub(super) fn parked(
        tier: &StorageTier,
        light: Loaded<LinearImage>,
    ) -> Result<Self, FrameStoreError> {
        let mut held = Self::of_loaded(tier, light);
        if let (Some(scratch), None) = (tier.scratch(), &held.parked) {
            let image = &held.image;
            held.parked = Some(StoredImage::write(image, image.flags(), scratch)?);
        }
        Ok(held)
    }

    /// The light until a later stage reads it, out of memory where its planes are on the disk.
    pub(super) fn into_parked(self) -> ParkedImage {
        match self.parked {
            Some(stored) => ParkedImage::Spilled {
                stored,
                pattern: (),
            },
            None => ParkedImage::Resident(self.image),
        }
    }
}

impl From<ParkedImage> for HeldImage {
    fn from(frame: ParkedImage) -> Self {
        match frame {
            ParkedImage::Resident(image) => Self {
                image,
                parked: None,
            },
            ParkedImage::Spilled { stored: planes, .. } => Self {
                image: planes.to_image(()),
                parked: Some(planes),
            },
        }
    }
}

/// The reference, unwarped, its planes in memory until the last light is fitted to it. It carries
/// a mask of its flags only if its source flagged pixels the warp leaves out of every other frame,
/// and its flags only for that mask or a flag the warp carries ([`FrameQuality::for_reference`]).
#[derive(Debug)]
pub(super) struct HeldReference {
    /// The light's place among the run's.
    idx: usize,
    frame: NewFrame<LinearImage>,
    /// Its planes on the disk, which its stored frame then takes.
    parked: Option<StoredImage>,
    admitted: Admitted,
    /// `None` where its stars are narrower than a pixel too.
    median_fwhm: Option<f32>,
    detection: DetectionDiagnostics,
    calibration: Option<CalibrationOutcome>,
    /// Its stars' light, in the order registration matched them, where the lights' gains are asked
    /// for and it has stars of a measured width.
    photometry: Option<StarPhotometry>,
    mosaic: Option<ParkedImage<MosaicPlane>>,
}

impl HeldReference {
    /// The light at `idx`, its stars measured when `photometry` asks.
    pub(super) fn new(idx: usize, light: DetectedLight<HeldImage>, photometry: bool) -> Self {
        let DetectedLight {
            image: HeldImage { image, parked },
            stars,
            admitted,
            detection,
            calibration,
            mosaic,
        } = light;
        let median_fwhm = detection.median_fwhm.filter(|&fwhm| fwhm > 0.0);
        let photometry = median_fwhm
            .filter(|_| photometry)
            .map(|fwhm| StarPhotometry::measure(&image, &admitted.stats, &stars, fwhm));
        Self {
            idx,
            frame: NewFrame {
                quality: FrameQuality::for_reference(image.flag_counts()),
                image,
            },
            parked,
            admitted,
            median_fwhm,
            detection,
            calibration,
            photometry,
            mosaic,
        }
    }

    pub(super) fn desc(&self) -> PlanarDesc {
        self.frame.image.desc()
    }

    pub(super) const fn photometry(&self) -> Option<&StarPhotometry> {
        self.photometry.as_ref()
    }

    pub(super) fn side(&self) -> FitSide<'_> {
        FitSide::of_buffers(self.idx, &self.frame, &self.admitted)
    }

    /// The reference stored in `tier`, combined through `norm`, and for a run that `drizzles` what
    /// it is drizzled from: its mosaic, else a copy of its image, which the stored frame takes.
    pub(super) fn park(
        self,
        tier: &StorageTier,
        norm: Option<FrameNorm>,
        drizzles: bool,
    ) -> Result<ParkedLight, FrameStoreError> {
        let Self {
            frame,
            parked,
            admitted,
            median_fwhm,
            detection,
            calibration,
            mosaic,
            ..
        } = self;
        let source = match mosaic {
            _ if !drizzles => None,
            Some(mosaic) => Some(DropSource::Mosaic(mosaic)),
            None => Some(DropSource::Linear(ParkedImage::copied(tier, &frame.image)?)),
        };
        let stored = match parked {
            Some(planes) => planes.into_reference_frame(admitted),
            None => tier.store(frame, admitted, SetKind::Registered)?.frame,
        };
        Ok(ParkedLight {
            parked: Parked::Reference {
                frame: StoredFrame {
                    norm,
                    median_fwhm,
                    ..stored
                },
                source,
            },
            detection,
            calibration,
        })
    }
}

#[cfg(test)]
mod tests;
