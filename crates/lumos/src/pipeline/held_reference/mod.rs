//! [`HeldReference`]: the reference light in memory, which every other light is fitted to as it
//! parks, and [`HeldImage`], a light's pixels on the way there.

use glam::IVec2;

use crate::calibration::calibration_outcome::CalibrationOutcome;
use crate::combine::normalization::fit_side::FitSide;
use crate::drizzle::drop_source::DropSource;
use crate::frame::admitted::Admitted;
use crate::frame::frame_facts::FrameFacts;
use crate::frame::frame_norm::FrameNorm;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::frame_buffers::{FrameBuffers, NewFrame};
use crate::frame_store::set_tier::FrameHome;
use crate::frame_store::stored_frame::{SetKind, StoredFrame};
use crate::frame_store::stored_image::StoredImage;
use crate::image::cfa::mosaic_plane::MosaicPlane;
use crate::image::linear_image::LinearImage;
use crate::ingest::file_set::Loaded;
use crate::ingest::parked_image::ParkedImage;
use crate::pipeline::detected_light::DetectedLight;
use crate::pipeline::frame_registrar::{Parked, ParkedLight};
use crate::pipeline::frame_registration::FrameRegistration;
use crate::pipeline::master_grid::MasterGrid;
use crate::registration::registration_result::{RegistrationResult, StarMatch};
use crate::registration::resample::WarpResult;
use crate::star_detection::centroid::star_photometry::{MeasuredStar, StarFlux, StarPhotometry};
use crate::star_detection::star::Star;
use crate::star_detection::star_detector::detection_result::DetectionDiagnostics;

/// A light in memory for its warp, or as the reference, and its planes on the disk where it has
/// them there.
#[derive(Debug)]
pub(super) struct HeldImage {
    pub(super) image: LinearImage,
    parked: Option<StoredImage>,
}

impl HeldImage {
    /// `light` as its preparation left it, with the planes the decode cache keeps of it where
    /// `home` is on the disk.
    pub(super) fn of_loaded(home: FrameHome<'_>, light: Loaded<LinearImage>) -> Self {
        let Loaded { image, kept } = light;
        Self {
            image,
            parked: kept
                .filter(|_| matches!(home, FrameHome::Disk(_)))
                .map(|kept| kept.image),
        }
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

/// What becomes of a light's own pixels once it is warped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OwnPixels {
    /// Nothing reads them again.
    Dropped,
    /// They wait for the drizzle where they lie, in memory with the caller or on the disk.
    Held,
    /// They wait for the drizzle where the warped light lies.
    Kept,
}

impl OwnPixels {
    /// What a light whose warped form lies at `home` is drizzled from, where it is: its mosaic,
    /// else `held` itself.
    pub(super) fn source(
        self,
        held: HeldImage,
        mosaic: Option<ParkedImage<MosaicPlane>>,
        home: FrameHome<'_>,
    ) -> Result<Option<DropSource>, FrameStoreError> {
        let home = match self {
            Self::Dropped => return Ok(None),
            // Memory takes a light as it lies.
            Self::Held => FrameHome::Memory,
            Self::Kept => home,
        };
        Ok(Some(match mosaic {
            Some(mosaic) => DropSource::Mosaic(mosaic.moved_to(home)?),
            None => DropSource::Linear(held.into_parked().moved_to(home)?),
        }))
    }
}

/// The light the others are fitted to, as a run found it.
#[derive(Debug)]
pub(super) struct ReferenceLight<'a> {
    /// The light's place among the run's.
    pub(super) idx: usize,
    pub(super) light: DetectedLight<HeldImage>,
    pub(super) on_anchor: Option<OnAnchor<'a>>,
}

/// How a light lies on the grid of an anchor of `stars`.
#[derive(Debug)]
pub(super) struct OnAnchor<'a> {
    pub(super) registration: Box<RegistrationResult>,
    pub(super) stars: &'a [Star],
}

impl OnAnchor<'_> {
    /// `light`, the photometry of the light registered, as the anchor's stars would hold it: an
    /// entry an anchor's star, its flux on the anchor's pixels, `|J|` of the light's each, where
    /// the light matched it.
    fn photometry(&self, light: &StarPhotometry) -> StarPhotometry {
        let mut stars: Vec<MeasuredStar> = self
            .stars
            .iter()
            .map(|star| MeasuredStar {
                pos: star.pos,
                fluxes: None,
            })
            .collect();
        for StarMatch { idxs, .. } in self.registration.matches() {
            let star = &mut stars[idxs.reference];
            let area = self.registration.warp().jacobian(star.pos).determinant();
            star.fluxes = light.stars[idxs.target].fluxes.as_ref().map(|fluxes| {
                fluxes
                    .iter()
                    .map(|flux| StarFlux {
                        flux: flux.flux / area.abs(),
                        sigma: flux.sigma / area.abs(),
                    })
                    .collect()
            });
        }
        StarPhotometry { stars }
    }
}

/// The reference as the master takes it, its planes in memory until the last light is fitted to
/// it.
#[derive(Debug)]
pub(super) struct HeldReference {
    /// The light's place among the run's.
    idx: usize,
    frame: NewFrame<LinearImage>,
    place: Place,
    admitted: Admitted,
    median_fwhm: Option<f32>,
    detection: DetectionDiagnostics,
    calibration: Option<CalibrationOutcome>,
    /// Its stars' light, in the order registration matched the lights to them, where the lights'
    /// gains are asked for and it has stars of a measured width.
    photometry: Option<StarPhotometry>,
}

/// How the reference came to the master's pixels, and what is left of it for its parking.
#[derive(Debug)]
#[expect(clippy::large_enum_variant, reason = "a run holds one, moved once")]
enum Place {
    /// They are its own. It carries a mask of its flags only if its source flagged pixels the warp
    /// leaves out of every other frame, and its flags only for that mask or a flag the warp
    /// carries ([`FrameQuality::for_reference`]).
    Own {
        /// Its planes on the disk, which its stored frame then takes.
        parked: Option<StoredImage>,
        mosaic: Option<ParkedImage<MosaicPlane>>,
    },
    /// It was warped onto them, as every other light is.
    Warped {
        source: Option<DropSource>,
        registration: FrameRegistration,
    },
}

impl HeldReference {
    /// Its place among the run's lights, and what it states.
    pub(super) const fn facts(&self) -> (usize, &FrameFacts) {
        (self.idx, &self.admitted.facts)
    }

    /// `reference` on `grid`, to be stored at `home`, its own pixels kept as `own` says, and its
    /// stars measured when `photometry` asks.
    ///
    /// # Errors
    ///
    /// The frame store's.
    pub(super) fn new(
        reference: ReferenceLight<'_>,
        grid: &MasterGrid,
        home: FrameHome<'_>,
        own: OwnPixels,
        photometry: bool,
    ) -> Result<Self, FrameStoreError> {
        let ReferenceLight {
            idx,
            light:
                DetectedLight {
                    image: held,
                    stars,
                    admitted,
                    detection,
                    calibration,
                    mosaic,
                },
            on_anchor,
        } = reference;
        let image = &held.image;
        let mut median_fwhm = detection.median_fwhm;
        let mut photometry = median_fwhm
            .filter(|_| photometry)
            .map(|fwhm| StarPhotometry::measure(image, &admitted.stats, &stars, fwhm));
        let (frame, place) = if on_anchor.is_none() && grid.is_frame_of(image.desc()) {
            let HeldImage { image, parked } = held;
            let quality = FrameQuality::for_reference(image.flag_counts());
            let frame = NewFrame {
                image,
                quality,
                pixel_area: 1.0,
            };
            (frame, Place::Own { parked, mosaic })
        } else {
            let registration = if let Some(on_anchor) = on_anchor {
                photometry = photometry.map(|light| on_anchor.photometry(&light));
                let warp = on_anchor.registration.warp();
                median_fwhm = median_fwhm.map(|fwhm| grid.fwhm(warp, fwhm));
                FrameRegistration::registered(*on_anchor.registration, grid.origin())
            } else {
                FrameRegistration::Reference {
                    origin: grid.origin(),
                }
            };
            let warp = registration.warp().expect("the reference is stacked");
            let mut warped = WarpResult::new(grid.desc());
            grid.warp_into(&mut warped, image, &warp);
            let source = own.source(held, mosaic, home)?;
            (
                warped.into_new(),
                Place::Warped {
                    source,
                    registration,
                },
            )
        };
        Ok(Self {
            idx,
            frame,
            place,
            admitted,
            median_fwhm,
            detection,
            calibration,
            photometry,
        })
    }

    pub(super) const fn photometry(&self) -> Option<&StarPhotometry> {
        self.photometry.as_ref()
    }

    pub(super) fn side(&self) -> FitSide<'_> {
        FitSide::of_buffers(self.idx, &self.frame, &self.admitted)
    }

    /// The reference stored at `home`, combined through `norm`. What it is drizzled from, where it
    /// is, is kept as `own` says: of one stacked as it is, its mosaic, else a copy of its image,
    /// which the stored frame takes.
    pub(super) fn park(
        self,
        home: FrameHome<'_>,
        norm: Option<FrameNorm>,
        own: OwnPixels,
    ) -> Result<ParkedLight, FrameStoreError> {
        let Self {
            idx,
            frame,
            place,
            admitted,
            median_fwhm,
            detection,
            calibration,
            ..
        } = self;
        let (stored, source, registration) = match place {
            Place::Own { parked, mosaic } => {
                let source = match (own, mosaic) {
                    (OwnPixels::Dropped, _) => None,
                    (_, Some(mosaic)) => Some(DropSource::Mosaic(mosaic)),
                    (_, None) => Some(DropSource::Linear(ParkedImage::copied(home, &frame.image)?)),
                };
                let stored = match (parked, home) {
                    (Some(planes), FrameHome::Disk(_)) => planes.into_reference_frame(admitted),
                    _ => home.store(frame, admitted, SetKind::Registered)?.frame,
                };
                let origin = IVec2::ZERO;
                (stored, source, FrameRegistration::Reference { origin })
            }
            Place::Warped {
                source,
                registration,
            } => {
                let stored = home.store(frame, admitted, SetKind::Registered)?.frame;
                (stored, source, registration)
            }
        };
        Ok(ParkedLight {
            idx,
            parked: Parked::Stacked {
                frame: StoredFrame {
                    norm,
                    median_fwhm,
                    ..stored
                },
                source,
                registration,
            },
            detection,
            calibration,
        })
    }
}

#[cfg(test)]
mod tests;
