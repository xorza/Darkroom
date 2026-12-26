//! [`PreparedFrame`]: a frame reduced to the planes detection and measurement read.

use std::array;

use arrayvec::ArrayVec;
use common::Libm;
use common::{Buffer2, PerWorker, par};
use rayon::prelude::*;

use crate::bit_buffer2::BitBuffer2;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::noise::mrs_noise::NoisePlane;
use crate::scratch_pool::Pooled;
use crate::star_detection::bg::sky_noise::SkyNoise;
use crate::star_detection::centroid::measure_grid::MeasureGrid;
use crate::star_detection::centroid::star_noise::NoiseScale;
use crate::star_detection::centroid::{MeasureParams, MeasurePlanes, MeasureScratch};
use crate::star_detection::deblend::region::Region;
use crate::star_detection::detection_filter::FilterSource;
use crate::star_detection::detection_filter::Prefilter;
use crate::star_detection::detection_plane::{DetectionPlane, PlaneSpec};
use crate::star_detection::refined_bg::RefinedBg;
use crate::star_detection::resources::DetectionResources;
use crate::star_detection::star::Star;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detection_config::fwhm_config::FwhmMode;
use crate::star_detection::star_detection_config::measurement_config::MeasurementConfig;
use crate::star_detection::star_detector::detection_result::FwhmSource;
use crate::star_detection::star_detector::stages::fwhm::BrightStars;

/// The width a measurement assumes when no FWHM is known: zero, which `measure_grid::stamp_radius`
/// and the moments window clamp to their smallest stamp and narrowest window.
const UNKNOWN_FWHM: f32 = 0.0;

/// A frame reduced to one plane and its sky, as detection and measurement read it.
///
/// Measurement reads `measure`, which no filter touched: a 3×3 median keeps 56% of the flux and 42%
/// of the peak of a Gaussian star of FWHM 2.
#[derive(Debug)]
pub(crate) struct PreparedFrame {
    pub(crate) measure: Pooled<Buffer2<f32>>,
    /// The sky's σ on `measure`.
    pub(crate) sky: SkyNoise,
    /// What turns it into the noise of a star's pixels.
    noise_scale: NoiseScale,
    pub(crate) saturation: Pooled<BitBuffer2>,
    /// The pixels with no measurement, left out of the sky, every noise and every threshold.
    pub(crate) no_data: Option<Pooled<BitBuffer2>>,
    /// The sources the refined sky was measured around; `None` without a refinement.
    sources: Option<Pooled<BitBuffer2>>,
    /// The 3×3 median for a demosaiced frame, applied first to its detection plane.
    prefilter: Prefilter,
    /// The σ of `measure`'s quantization, 0 where the frame states none.
    quantization_sigma: f32,
}

impl PreparedFrame {
    /// Combine the channels and measure the sky, refined around the configured sources.
    pub(crate) fn new(
        image: &LinearImage,
        config: &StarDetectionConfig,
        resources: &mut DetectionResources,
    ) -> Self {
        let mut plane = resources.acquire_f32();
        let mix = combine_channels(image, &mut plane);
        let prefilter = if image.metadata.derived.is_demosaiced() {
            Prefilter::Median3x3
        } else {
            Prefilter::None
        };
        let no_data = image
            .flags()
            .filter(|flags| flags.contains(QualityFlags::NO_DATA))
            .map(|flags| {
                let mut mask = resources.acquire_bit();
                mask.fill_from_predicate(|idx| flags.at(idx).intersects(QualityFlags::NO_DATA));
                mask
            });

        // A mix of channels averages their steps, which leaves a finer one that nothing states.
        let quantization_sigma = match mix {
            None => image.metadata.derived.quantization_sigma().unwrap_or(0.0),
            Some(_) => 0.0,
        };
        let refined = RefinedBg::measure(
            &plane,
            PlaneSpec {
                prefilter,
                matched: config
                    .fwhm
                    .mode
                    .map(|mode| config.fwhm.filter_at(mode.seed())),
                mask: no_data.as_deref(),
                bg: &config.bg,
                quantization_sigma,
            },
            resources,
        );

        // Saturation is read before anything combines the recorded values.
        let mut saturation = resources.acquire_bit();
        mark_saturated(image, &mut saturation, resources);
        let sky = refined.estimate.subtract_from(&mut plane);
        let electrons_per_unit = config
            .measurement
            .electrons_per_unit
            .or_else(|| image.metadata.electrons_per_unit())
            .map(f64::from);
        let noise_scale = mix.map_or(
            NoiseScale {
                electrons_per_unit,
                correlation: 1.0,
            },
            |mix| mix.noise_scale(electrons_per_unit, sky.median),
        );
        Self {
            measure: plane,
            sky,
            noise_scale,
            saturation,
            no_data,
            sources: refined.sources,
            prefilter,
            quantization_sigma,
        }
    }

    /// The FWHM the frame's matched filter runs at, and where it came from. A
    /// [`FwhmSource::Configured`] answer was not measured on this frame: a fixed FWHM, or an
    /// estimate's fallback when too few stars passed ([`BrightStars`]).
    pub(crate) fn estimate_fwhm(
        &self,
        config: &StarDetectionConfig,
        resources: &mut DetectionResources,
    ) -> FwhmSource {
        match config.fwhm.mode {
            None => FwhmSource::Disabled,
            Some(FwhmMode::Fixed(fwhm)) => FwhmSource::Configured(fwhm),
            Some(FwhmMode::Auto { fallback }) => BrightStars {
                frame: self,
                config,
                fallback,
            }
            .fwhm(resources),
        }
    }

    /// A detection plane of this frame, matched-filtered at `fwhm` when given, its noise measured
    /// around the sources the refined sky found.
    pub(crate) fn detection_plane(
        &self,
        fwhm: Option<f32>,
        config: &StarDetectionConfig,
        resources: &mut DetectionResources,
    ) -> DetectionPlane {
        self.plane(fwhm, self.sources.as_deref(), config, resources)
    }

    /// The last detection plane of this frame. It takes the source mask, which no later plane
    /// reads, back to the pool once its noise is measured.
    pub(crate) fn final_plane(
        &mut self,
        fwhm: Option<f32>,
        config: &StarDetectionConfig,
        resources: &mut DetectionResources,
    ) -> DetectionPlane {
        let sources = self.sources.take();
        self.plane(fwhm, sources.as_deref(), config, resources)
    }

    /// The plane filtered at `fwhm`, its noise measured around `sources`.
    fn plane(
        &self,
        fwhm: Option<f32>,
        sources: Option<&BitBuffer2>,
        config: &StarDetectionConfig,
        resources: &mut DetectionResources,
    ) -> DetectionPlane {
        DetectionPlane::filtered(
            FilterSource::Plane(&self.measure),
            PlaneSpec {
                prefilter: self.prefilter,
                matched: fwhm.map(|fwhm| config.fwhm.filter_at(fwhm)),
                mask: sources.or(self.no_data.as_deref()),
                bg: &config.bg,
                quantization_sigma: self.quantization_sigma,
            },
            resources,
        )
    }

    /// Measure the stars of `request.regions` on the measurement plane, in parallel, into `out`,
    /// flagging those whose peak pixel is saturated. Each region's star, or none, goes to
    /// `measured` first, in the regions' order.
    pub(crate) fn measure_stars(
        &self,
        request: MeasureRequest<'_>,
        measured: &mut Vec<Option<Star>>,
        out: &mut Vec<Star>,
    ) {
        let MeasureRequest {
            regions,
            config,
            min_snr,
            expected_fwhm,
        } = request;
        // One grid for the whole detection, so every candidate is measured over the same stamp,
        // window and annulus.
        let grid = MeasureGrid::new(expected_fwhm.unwrap_or(UNKNOWN_FWHM));
        let planes = MeasurePlanes {
            residual: &self.measure,
            sky: &self.sky,
            scale: self.noise_scale,
            saturation: &self.saturation,
            no_data: self.no_data.as_deref(),
        };
        let params = MeasureParams {
            config,
            grid: &grid,
            min_snr,
        };
        // A scratch is made on first use, so only workers that measure take one.
        let scratches = PerWorker::new(|| None);
        par::iter(regions)
            .map(|region| {
                let mut slot = scratches.get();
                let scratch = slot.get_or_insert_with(|| MeasureScratch::new(&self.sky));
                planes.measure_star(region, params, scratch)
            })
            .collect_into_vec(measured);
        out.clear();
        out.extend(measured.drain(..).flatten());
    }
}

/// What a measurement reads: the regions, the measurement settings, the SNR under which the filter
/// drops a star, and the FWHM every stamp is sized at ([`UNKNOWN_FWHM`] for `None`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct MeasureRequest<'a> {
    pub(crate) regions: &'a [Region],
    pub(crate) config: &'a MeasurementConfig,
    pub(crate) min_snr: f32,
    pub(crate) expected_fwhm: Option<f32>,
}

/// How three channels were combined into the measured plane.
#[derive(Debug, Clone, Copy)]
struct ChannelMix {
    weights: [f32; 3],
    /// Each channel's white noise, `None` for one of a single value ([`channel_noise`]).
    sigmas: [Option<f32>; 3],
    /// The share of the photosites each channel was interpolated from, 1 for a channel measured at
    /// every pixel.
    shares: [f32; 3],
}

impl ChannelMix {
    fn of(image: &LinearImage) -> Self {
        let sigmas = channel_noise(image);
        let shares = image
            .metadata
            .derived
            .mosaic_noise()
            .map_or([1.0; 3], |noise| noise.photosite_shares);
        Self {
            weights: inverse_variance_weights(sigmas, shares),
            sigmas,
            shares,
        }
    }

    /// The noise scale of the mixed plane, whose sky reads a median σ of `plane_sigma`, from
    /// samples of `electrons_per_unit`.
    ///
    /// A linear demosaic keeps each color's own noise below its pattern's frequency, so over a star
    /// the plane's σ is `√(Σ w²σ²/f)`, `f` the color's share of the photosites, where its pixels
    /// read less. A star of signal `S` in each channel has the variance `Σ w²·S/(f·G)` in the same
    /// way. A channel measured at every pixel has `f` = 1 and no correlation. Where a flat amplified
    /// the frame its median σ holds that too, which the mosaic's leaves out, so the correlation errs
    /// low by as much.
    fn noise_scale(self, electrons_per_unit: Option<f64>, plane_sigma: f32) -> NoiseScale {
        let summed = |of: &dyn Fn(usize) -> f64| -> f64 {
            (0..3)
                .map(|channel| {
                    let weight = f64::from(self.weights[channel]);
                    weight * weight * of(channel) / f64::from(self.shares[channel])
                })
                .sum()
        };
        let sky = summed(&|channel| f64::from(self.sigmas[channel].unwrap_or(0.0)).libm_powi(2));
        let demosaiced = self.shares != [1.0; 3];
        NoiseScale {
            electrons_per_unit: electrons_per_unit.map(|electrons| electrons / summed(&|_| 1.0)),
            correlation: if demosaiced && plane_sigma > 0.0 {
                (sky.sqrt() / f64::from(plane_sigma)).max(1.0)
            } else {
                1.0
            },
        }
    }
}

/// Reduce `image` to one plane in `output`: its only channel, or the inverse-variance
/// combination of its three ([`inverse_variance_weights`]), whose mix it returns.
fn combine_channels(image: &LinearImage, output: &mut Buffer2<f32>) -> Option<ChannelMix> {
    if image.is_mono() {
        output
            .pixels_mut()
            .copy_from_slice(image.channel(0).pixels());
        return None;
    }
    let mix = ChannelMix::of(image);
    let weights = mix.weights;
    let r = image.channel(0).pixels();
    let g = image.channel(1).pixels();
    let b = image.channel(2).pixels();
    par::iter_mut(output.pixels_mut())
        .enumerate()
        .for_each(|(i, o)| {
            *o = weights[0] * r[i] + weights[1] * g[i] + weights[2] * b[i];
        });
    Some(mix)
}

/// Each channel's white noise, as stacking weighs by it (not the MAD, which a red nebula inflates
/// in red). A demosaiced frame's is its mosaic's per color, raised to its quantization σ, measured
/// on the photosites rather than the interpolated pixels, as
/// [`FrameStats`](crate::frame::frame_stats::FrameStats) reads it. Any other frame's is measured by
/// the multiresolution estimator over the pixels no flag names. `None` where no noise measures: a
/// channel of one value (dead, or left empty by a narrowband mapping), or of one value but for a
/// few pixels, whose 0 would weigh it above every channel that holds a sky.
fn channel_noise(image: &LinearImage) -> [Option<f32>; 3] {
    if let Some(mosaic) = image.metadata.derived.mosaic_noise() {
        let floor = mosaic.quantization_sigma.unwrap_or(0.0);
        // A color whose photosites hold one value measured no noise.
        return mosaic
            .bg
            .map(|bg| (bg.sigma() > 0.0).then(|| bg.sigma().max(floor)));
    }
    let flags = image.flags();
    let excluded = |idx: usize| flags.is_some_and(|flags| flags.is_flagged(idx));
    [0, 1, 2].map(|channel| {
        let samples = image.channel(channel);
        let (least, most) = par::iter(samples.pixels())
            .enumerate()
            .filter(|&(idx, _)| !excluded(idx))
            .map(|(_, &value)| (value, value))
            .reduce(
                || (f32::INFINITY, f32::NEG_INFINITY),
                |(a, b), (c, d)| (a.min(c), b.max(d)),
            );
        (least < most)
            .then(|| NoisePlane { samples, excluded }.sigma())
            .filter(|&sigma| sigma > 0.0)
    })
}

/// Inverse-variance weights for collapsing RGB into the detection plane, summing to 1.
///
/// The optimal *linear* combiner for an unknown (flat) source SED, the linear analogue of the
/// SExtractor χ² detection image. Linear rather than a χ² sum of squares because flux, centroid,
/// FWHM and SNR are measured on this plane downstream, and squaring would distort the PSF and
/// break flux linearity. Unlike Rec.709 luminance it never zeroes a band, so red- and blue-dominant
/// stars stay detectable.
///
/// The variance is a star's, `σ²/f` where a color was interpolated from a share `f` of the
/// photosites: the pixels between them repeat their noise.
///
/// Each weight is `f·(σ_min/σ)²` before the sum, which avoids a `1/σ²` a tiny σ could overflow.
/// A channel of no noise (`None`) weighs nothing; with no other, all three do by their shares.
fn inverse_variance_weights(sigmas: [Option<f32>; 3], shares: [f32; 3]) -> [f32; 3] {
    let least = sigmas
        .iter()
        .flatten()
        .copied()
        .reduce(f32::min)
        .unwrap_or(0.0);
    let relative: [f32; 3] = array::from_fn(|channel| {
        let precision = match sigmas[channel] {
            // Only with no other channel to weigh does one of no noise count.
            None => f32::from(sigmas == [None; 3]),
            Some(sigma) => {
                debug_assert!(sigma > 0.0, "a measured noise is above 0");
                (least / sigma).libm_powi(2)
            }
        };
        shares[channel] * precision
    });
    let sum: f32 = relative.iter().sum();
    relative.map(|weight| weight / sum)
}

/// Mark the saturated pixels of `image`: the decoder's [`QualityFlags::SATURATED`] when it flagged
/// saturation (recorded before calibration moves the samples), otherwise every pixel where any
/// input channel reaches its metadata's saturation level. Per channel, before combining: a star
/// clipped in green alone, (0.6, 1.0, 0.6), combines to 0.8.
///
/// The demosaic spread the flags by [`DemosaicProvenance::bound_reach`], over the wings of a clipped
/// star, which the light still shapes: the mask takes that much back, so a plateau is the photosites
/// that clipped. A stack's flags are spread at least as far, each warp adding its own. Where three
/// or more of those lie within twice the reach, what is between them stays marked.
///
/// [`DemosaicProvenance::bound_reach`]: crate::image::metadata::image_provenance::DemosaicProvenance::bound_reach
fn mark_saturated(image: &LinearImage, mask: &mut BitBuffer2, resources: &DetectionResources) {
    let Some(level) = image.metadata.derived.unflagged_saturation() else {
        match image.flags() {
            Some(flags) => {
                mask.fill_from_predicate(|idx| flags.at(idx).intersects(QualityFlags::SATURATED));
                let reach = image
                    .metadata
                    .derived
                    .provenance()
                    .map_or(0, |provenance| provenance.demosaic.bound_reach());
                if reach > 0 {
                    mask.erode_square(reach, &mut resources.acquire_bit());
                }
            }
            None => mask.fill(false),
        }
        return;
    };
    let channels: ArrayVec<&[f32], 3> = (0..image.channel_count())
        .map(|channel| image.channel(channel).pixels())
        .collect();
    mask.fill_from_predicate(|idx| channels.iter().any(|channel| channel[idx] >= level));
}

#[cfg(test)]
mod tests;
