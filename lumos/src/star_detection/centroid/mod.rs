//! Sub-pixel centroid computation and star quality metrics.
//!
//! A star's centre is its converged windowed centroid, which a Gaussian or Moffat profile fit may
//! then refine, or for a clipped core the centre of its plateau; each reports the position's
//! standard error.
//!
//! Positions are f64 end to end: every accumulator is f64, [`Star::pos`] is a [`DVec2`], and
//! registration solves in f64. An f32 carrier would add a narrowing in the middle and quantize
//! coarser than the centroid's tolerance beyond x ≈ 1024.

mod circular_aperture;
mod clipped_centre;
mod covariance;
mod gaussian_fit;
pub(super) mod measure_grid;
mod moffat_fit;
mod profile_bounds;
mod profile_fit;
mod profile_problem;
mod simd;
mod stamp;
mod stamp_bg;
mod stamp_metrics;
pub(super) mod star_noise;
pub(crate) mod star_photometry;
mod windowed_centroid;
mod windowed_stamp;

use common::Buffer2;
use glam::DVec2;

use crate::bg_mesh::mesh_surface::SurfaceReader;
use crate::bit_buffer2::BitBuffer2;
use crate::image::masked_plane::MaskedPlane;
use crate::star_detection::bg::sky_noise::SkyNoise;
use crate::star_detection::centroid::clipped_centre::{ClippedCentre, PlateauWalk};
use crate::star_detection::centroid::gaussian_fit::GaussianFit;
use crate::star_detection::centroid::measure_grid::MeasureGrid;
use crate::star_detection::centroid::moffat_fit::MoffatFit;
use crate::star_detection::centroid::profile_fit::{FitShape, ProfileFit};
use crate::star_detection::centroid::stamp::{FitInputs, StampAt};
use crate::star_detection::centroid::stamp_bg::StampBg;
use crate::star_detection::centroid::stamp_metrics::{StampMetrics, StarBg};
use crate::star_detection::centroid::star_noise::NoiseScale;
use crate::star_detection::centroid::windowed_centroid::{WindowedCentroid, WindowedInputs};
use crate::star_detection::deblend::region::Region;
use crate::star_detection::roundness::Roundness;
use crate::star_detection::star::Star;
use crate::star_detection::star_detection_config::measurement_config::{
    CentroidMethod, LocalBgMethod, MeasurementConfig,
};

/// The frame planes a star is measured on: the residual, its sky noise and what turns it into a
/// star's, and which pixels are saturated and which hold no measurement.
#[derive(Debug, Clone, Copy)]
pub(super) struct MeasurePlanes<'a> {
    pub(super) residual: &'a Buffer2<f32>,
    pub(super) sky: &'a SkyNoise,
    pub(super) scale: NoiseScale,
    pub(super) saturation: &'a BitBuffer2,
    pub(super) no_data: Option<&'a BitBuffer2>,
}

/// What every star of a detection is measured by: the settings, the stamp they share, and the SNR
/// under which the filter drops a star.
#[derive(Debug, Clone, Copy)]
pub(super) struct MeasureParams<'a> {
    pub(super) config: &'a MeasurementConfig,
    pub(super) grid: &'a MeasureGrid,
    pub(super) min_snr: f32,
}

/// What a worker keeps from star to star: one reader of the sky's noise, so the stars of a row
/// share the row's solve, and the buffers of a clipped star's walk.
#[derive(Debug)]
pub(super) struct MeasureScratch<'a> {
    noise: SurfaceReader<'a>,
    walk: PlateauWalk,
}

impl<'a> MeasureScratch<'a> {
    pub(super) fn new(sky: &'a SkyNoise) -> Self {
        Self {
            noise: sky.noise.reader(),
            walk: PlateauWalk::new(),
        }
    }
}

/// The share of the filter's least SNR a star needs at its first centre to be fitted. The fit moves
/// the centre by a small part of a pixel, and the SNR over a circle of 1.75 FWHM by far less than a
/// tenth, so the fit drops no star the filter would have kept.
const FITTED_SNR_SHARE: f32 = 0.9;

impl MeasurePlanes<'_> {
    /// Measure a star candidate: sub-pixel position and quality metrics.
    ///
    /// 1. Measures the local sky the residual still carries, from the annulus in `LocalAnnulus`
    ///    mode.
    /// 2. Finds the converged windowed centroid above it ([`WindowedCentroid`]), or for a clipped
    ///    core the centre of its plateau ([`ClippedCentre`]).
    /// 3. Computes flux, SNR, sharpness and roundness there ([`StampMetrics`]), and the FWHM and
    ///    eccentricity from the windowed moments.
    /// 4. With a profile fit configured, and an SNR the filter may keep, fits from there, stamped
    ///    again once at the fit's centre when it moved more than half the stamp radius, and
    ///    computes the metrics at the fit's centre. A failed fit leaves the windowed centroid, and
    ///    a clipped core, which no profile models, is not fitted.
    ///
    /// Every star leaves with a position σ, from the noise of its pixels.
    ///
    /// Returns `None` if the candidate fails quality checks during measurement.
    pub(super) fn measure_star(
        self,
        region: &Region,
        params: MeasureParams<'_>,
        scratch: &mut MeasureScratch<'_>,
    ) -> Option<Star> {
        let MeasurePlanes {
            residual,
            sky,
            scale,
            saturation,
            no_data,
        } = self;
        let MeasureParams {
            config,
            grid,
            min_snr,
        } = params;
        let MeasureScratch {
            noise: sky_sigma,
            walk,
        } = scratch;
        let stamp_radius = grid.stamp.radius;
        let stamp_at = |pos: DVec2| StampAt {
            residual,
            pos,
            radius: stamp_radius,
        };
        let start = DVec2::new(region.peak.x as f64, region.peak.y as f64);
        // A stamp over a pixel with no measurement reads its fill as one, so such a star is not
        // measured: at its peak, and again at the centre it moves to.
        let holds_no_data = |at: DVec2| {
            no_data.is_some_and(|no_data| {
                stamp_at(at)
                    .centre()
                    .is_some_and(|centre| no_data.any_in_square(centre, stamp_radius))
            })
        };
        if holds_no_data(start) {
            return None;
        }

        // None in GlobalMap mode, or with fewer than 10 annulus pixels in the frame. A missing
        // annulus leaves the map's noise at the star for the centroid and the fit, but must NOT
        // become a metrics override: the map's noise at one pixel stands in for the stamp only
        // where nothing better was measured.
        let annulus_at = |at: DVec2| match config.local_bg {
            LocalBgMethod::GlobalMap => None,
            LocalBgMethod::LocalAnnulus => StampBg::measure(
                MaskedPlane {
                    pixels: residual,
                    mask: no_data,
                },
                at,
                grid.annulus,
            ),
        };
        let start_annulus = annulus_at(start);
        let (local_offset, local_noise) = start_annulus.map_or_else(
            || (0.0, sky_sigma.at(region.peak)),
            |local| (local.offset, local.noise),
        );
        let noise = scale.at(local_noise.max(sky.floor));

        let metrics_at = |pos: DVec2| {
            if holds_no_data(pos) {
                return None;
            }
            // `StampBg::measure` samples by rounded centre, so the starting annulus stands unless
            // the centre moved to another pixel.
            let annulus = if pos.round() == start.round() {
                start_annulus
            } else {
                annulus_at(pos)
            };
            // Against the annulus's offset, noise and sample count where it measured the sky.
            StampMetrics::measure(
                stamp_at(pos),
                grid.window_sigma,
                grid.aperture,
                StarBg {
                    offset: annulus.map_or(0.0, |local| local.offset),
                    noise: annulus.map_or(noise, |local| scale.at(local.noise.max(sky.floor))),
                    sky_samples: annulus.map(|local| local.samples),
                },
            )
        };

        if let Some(seed) = ClippedCentre::seed(saturation, region.peak) {
            let ClippedCentre { pos } =
                ClippedCentre::measure(residual, saturation, seed, local_offset, walk)?;
            let metrics = metrics_at(pos)?;
            let shape = metrics.moment_shape();
            return Some(Star {
                pos,
                pos_sigma: ClippedCentre::SIGMA,
                flux: metrics.flux,
                fwhm: shape.fwhm(),
                eccentricity: shape.eccentricity(),
                snr: metrics.snr,
                peak: metrics.peak,
                saturated: true,
                sharpness: metrics.sharpness,
                roundness: metrics.roundness.unwrap_or(Roundness::ROUND),
            });
        }

        let windowed = WindowedCentroid::measure(
            residual,
            grid,
            WindowedInputs {
                start,
                offset: local_offset,
                noise,
            },
        )?;
        let windowed_metrics = metrics_at(windowed.pos)?;

        let fit_inputs = |at: DVec2| FitInputs {
            pixels: residual,
            pos: at,
            grid: &grid.stamp,
            bg: local_offset,
            noise,
        };
        let fit = match config.centroid_method {
            _ if windowed_metrics.snr < FITTED_SNR_SHARE * min_snr => None,
            CentroidMethod::WeightedMoments => None,
            CentroidMethod::GaussianFit => ProfileFit::restamped(
                |at| GaussianFit::new(fit_inputs(at)).map(ProfileFit::from),
                windowed.pos,
                stamp_radius,
            ),
            CentroidMethod::MoffatFit { beta } => ProfileFit::restamped(
                |at| MoffatFit::new(fit_inputs(at), beta).map(ProfileFit::from),
                windowed.pos,
                stamp_radius,
            ),
        };
        let (pos, pos_sigma, metrics) = match &fit {
            None => (windowed.pos, windowed.sigma, windowed_metrics),
            Some(fit) => (fit.pos, fit.pos_sigma, metrics_at(fit.pos)?),
        };
        // A fit's widths replace the moments'.
        let (fwhm, eccentricity) = match fit.map(|fit| fit.shape) {
            Some(FitShape::Elliptical(covariance)) => {
                (covariance.fwhm(), covariance.eccentricity())
            }
            Some(FitShape::Round { fwhm }) => (fwhm, metrics.moment_shape().eccentricity()),
            None => {
                let shape = metrics.moment_shape();
                (shape.fwhm(), shape.eccentricity())
            }
        };

        Some(Star {
            pos,
            pos_sigma,
            flux: metrics.flux,
            fwhm,
            eccentricity,
            snr: metrics.snr,
            peak: metrics.peak,
            // A clipped pixel of the core beside its peak.
            saturated: saturation.any_in_square(region.peak, core_radius(fwhm)),
            sharpness: metrics.sharpness,
            roundness: metrics.roundness?,
        })
    }
}

/// The half-width, in whole pixels and at least one, around a star's peak its core spans.
#[expect(
    clippy::cast_sign_loss,
    reason = "the half-width is finite and past 1 where it is cast"
)]
fn core_radius(fwhm: f32) -> usize {
    let half = (0.5 * fwhm).ceil();
    if half.is_finite() && half > 1.0 {
        half as usize
    } else {
        1
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
