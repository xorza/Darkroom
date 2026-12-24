//! Single-frame cosmic-ray rejection via Laplacian edge detection (L.A.Cosmic, van Dokkum 2001).
//!
//! Cosmic rays and streaks are sharp single-frame events that stack-time sigma/winsor rejection
//! can't out-vote on short sequences. A CR has sharper edges than a (PSF-broadened) star, so a
//! Laplacian highlights it and a fine-structure test separates it from real point sources.
//! Flagged pixels are in-painted with the median of their unflagged neighbors, and the
//! detect→replace loop repeats so multi-pixel hits are fully removed. Runs on the calibrated,
//! linear `CfaImage` before demosaic/registration, which would smear a hit across pixels.
//!
//! A Bayer mosaic is four dense grids of one color, two pixels apart, and each pixel is compared
//! with its own grid ([`Lattice`]); all are judged on the frame as it stands before any is
//! repaired. There a star of FWHM 3 px or less is as sharp as a hit, which the Laplacian cannot
//! tell, so a pixel that has light on every side of it in the whole mosaic is a star
//! ([`MosaicView::is_star`](mosaic_view::MosaicView::is_star)). Every color of a hit but one must be
//! repaired before its middle shows as one, which the passes do.
//!
//! **X-Trans** is refused ([`CosmicRayError::XTransUnsupported`]): it has no dense same-color
//! sub-lattice, and its red and blue photosites have no point-symmetric same-color pair nearer than
//! √18 px, so no second difference separates a hit from a star's convex wing. No reference tool runs
//! L.A.Cosmic on an X-Trans mosaic, and Siril refuses its CFA cosmetic correction there.

pub(crate) mod cosmic_ray_config;
pub(crate) mod cosmic_ray_detector;
pub(crate) mod error;
mod hit_growth;
pub(crate) mod kept_out;
mod lattice;
mod mosaic_view;
pub(crate) mod noise_model;
mod pixel_repair;
mod significance;
mod window_median;

use common::USize2;

use crate::bit_buffer2::BitBuffer2;
use crate::calibration::cosmic_ray::cosmic_ray_detector::CosmicRayDetector;
use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::calibration::cosmic_ray::lattice::Lattice;
use crate::image::cfa::cfa_type::CfaType;

/// The tile side of the mesh the local background comes from: as the dark-current model's.
const BG_TILE_SIZE: usize = 64;

/// Floor for the noise-normalized fine structure `F/N` in the contrast test (in σ units), as
/// astroscrappy's `f.clip(min=0.01)`: it bounds `S'/(F/N)` where a CR has F→0.
const FINE_STRUCTURE_SIGMA_FLOOR: f32 = 0.01;

/// Frame-sized masks building [`KeptOut`](kept_out::KeptOut) holds at once, before the detector
/// allocates anything, and those of them that stay.
const KEPT_OUT_BUILD_MASKS: usize = 3;
const KEPT_OUT_MASKS: usize = 2;

/// The bytes a cosmic-ray pass over a `size` mosaic of `cfa_type` allocates beside the mosaic, at
/// its peak, with `workers` at work on it: the detector's masks and scratch and the pass's own
/// [`KEPT_OUT_MASKS`], or the [`KEPT_OUT_BUILD_MASKS`] before them where those are more. Left out
/// are the lists of hits and the fixed sizes: the background mesh (about 20 KiB a tile) and the
/// 256 KiB histogram the saturation level is ranked in.
///
/// # Errors
///
/// [`CosmicRayError::XTransUnsupported`] for an X-Trans mosaic, which the pass refuses.
pub(crate) fn heap_bytes(
    cfa_type: &CfaType,
    size: USize2,
    workers: usize,
) -> Result<usize, CosmicRayError> {
    let detector = CosmicRayDetector::heap_bytes(Lattice::of(cfa_type, size)?, workers);
    let mask = BitBuffer2::heap_bytes(size);
    Ok((detector + KEPT_OUT_MASKS * mask).max(KEPT_OUT_BUILD_MASKS * mask))
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
