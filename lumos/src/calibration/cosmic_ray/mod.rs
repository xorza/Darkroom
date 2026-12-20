//! Single-frame cosmic-ray rejection via Laplacian edge detection (L.A.Cosmic, van Dokkum 2001).
//!
//! Cosmic rays and streaks are sharp single-frame events that stack-time sigma/winsor rejection
//! can't out-vote on short sequences. A CR has sharper edges than a (PSF-broadened) star, so a
//! Laplacian highlights it and a fine-structure test separates it from real point sources.
//! Flagged pixels are in-painted with the median of their unflagged neighbors, and the
//! detect→replace loop repeats so multi-pixel hits are fully removed. Runs on the calibrated,
//! linear `CfaImage` before demosaic/registration, which would smear a hit across pixels.
//!
//! **Mono** is textbook subsampled L.A.Cosmic; **Bayer** deinterleaves the four 2×2 phases and
//! reuses the mono detector per dense same-color plane. **X-Trans** is refused
//! ([`CosmicRayError::XTransUnsupported`]): it has no dense same-color sub-lattice, and its red
//! and blue photosites have no point-symmetric same-color pair nearer than √18 px, so no second
//! difference separates a hit from a star's convex wing. No reference tool runs L.A.Cosmic on an
//! X-Trans mosaic, and Siril refuses its CFA cosmetic correction there.
//!
//! **CFA caveat:** a Bayer phase plane is half-resolution, so a tight star (FWHM ≲ 2–3 px in the
//! mosaic) becomes ~1 px there, where the CR-vs-star fine-structure test weakens. This is
//! therefore best for **short, un-dithered** sequences; dithered sets should prefer stack-time
//! σ/winsor rejection. (The `bayer_tight_star...` test pins the tight-star behavior.)

mod bayer;
pub(crate) mod cosmic_ray_config;
pub(crate) mod cosmic_ray_detector;
pub(crate) mod error;
pub(crate) mod kept_out;
pub(crate) mod masks;
pub(crate) mod mono;
pub(crate) mod noise_model;

use crate::bit_buffer2::BitBuffer2;
use crate::calibration::cosmic_ray::bayer::BayerDetector;
use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::calibration::cosmic_ray::mono::MonoDetector;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use common::USize2;

/// The tile side of the mesh the local background comes from: as the dark-current model's.
const BG_TILE_SIZE: usize = 64;

/// Floor for the noise-normalized fine structure `F/noise` in the contrast test (in σ units), as
/// astroscrappy's `f.clip(min=0.01)`: it bounds `S'/(F/noise)` where a CR has F→0.
const FINE_STRUCTURE_SIGMA_FLOOR: f32 = 0.01;

const PASS_MASKS: usize = 2;

/// Frame-sized masks building [`KeptOut`](kept_out::KeptOut) holds at once, before the detector
/// allocates anything.
const KEPT_OUT_BUILD_MASKS: usize = 3;

/// The detector a CFA type gets: one dense plane, or four Bayer phases. X-Trans gets none.
#[derive(Debug, Clone, Copy)]
enum Layout {
    Mono,
    Bayer(BayerPattern),
}

impl Layout {
    const fn of(cfa_type: &CfaType) -> Result<Self, CosmicRayError> {
        match cfa_type {
            CfaType::Mono => Ok(Self::Mono),
            CfaType::Mosaic(Mosaic::Bayer(pattern)) => Ok(Self::Bayer(*pattern)),
            CfaType::Mosaic(Mosaic::XTrans(_)) => Err(CosmicRayError::XTransUnsupported),
        }
    }
}

/// The bytes a cosmic-ray pass over a `size` mosaic of `cfa_type` allocates beside the mosaic, at
/// its peak: the detector's planes and masks and the pass's own [`PASS_MASKS`], or the
/// [`KEPT_OUT_BUILD_MASKS`] before them where those are more. Left out are the fixed sizes: the
/// background mesh (about 20 KB a tile) and the 256 KiB histogram the saturation level is ranked
/// in.
///
/// # Errors
///
/// [`CosmicRayError::XTransUnsupported`] for an X-Trans mosaic, which the pass refuses.
pub(crate) fn heap_bytes(cfa_type: &CfaType, size: USize2) -> Result<usize, CosmicRayError> {
    let detector = match Layout::of(cfa_type)? {
        Layout::Bayer(_) => BayerDetector::heap_bytes(size),
        Layout::Mono => MonoDetector::heap_bytes(size),
    };
    let mask = BitBuffer2::heap_bytes(size);
    Ok((detector + PASS_MASKS * mask).max(KEPT_OUT_BUILD_MASKS * mask))
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
