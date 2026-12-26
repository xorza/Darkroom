//! [`RunReport`]: what a run decided without failing, so that no decision is silent.

use crate::image::cfa::per_color::PerColor;
use crate::image::flags::flag_counts::FlagCounts;
use crate::image::metadata::dark_comparison::DarkComparison;

/// The decisions a run took on its own and did not fail over, a group a stage. A group of a stage
/// the run did not have is `None`, which a zero could not say.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RunReport {
    pub combine: CombineReport,
    pub memory: MemoryReport,
    /// `None` for a run that calibrated nothing.
    pub calibration: Option<CalibrationReport>,
    /// `None` for a run that drizzled nothing.
    pub drizzle: Option<DrizzleReport>,
}

/// What the combine decided at its pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CombineReport {
    /// Channel samples left out because their pixel carried a flag, with enough unflagged samples
    /// left to keep the minimum survivor count. Only saturated, defect, cosmic ray, repaired and
    /// flat floor flags count.
    pub excluded_samples: FlagCounts,
    /// Channel samples kept although their pixel carried a flag: because leaving them out would
    /// have dropped the pixel below the minimum survivor count, or because a saturated sample, a
    /// lower bound, lies above the mean of the unflagged ones. The same flags as
    /// [`Self::excluded_samples`] count.
    pub kept_flagged_samples: FlagCounts,
    /// Channel samples the rejection took from below its centre.
    pub rejected_low: u64,
    /// Channel samples the rejection took from above its centre.
    pub rejected_high: u64,
    /// Channel samples left out for a trail the rejection cut from their frame, those it cut and
    /// those around them.
    pub trail_samples: u64,
    /// Channel pixels combined by the small-sample fallback: too few frames reached them for the
    /// rejection asked for.
    pub small_n_fallback_pixels: u64,
    /// Frames a global normalization scaled by their bright pixels, as they had too few matched
    /// stars or were not registered: a gain the seeing moves, where the stars' is their own.
    pub pixel_gain_frames: u64,
    /// Frames a global normalization took at the gain their sample domains state, 1 where one
    /// states none, as neither stars nor bright pixels measured one.
    pub assumed_gain_frames: u64,
    /// The inverse variance plane holds the background noise only: some frame did not state its
    /// gain, so the photon noise above the sky is missing.
    pub variance_bg_only: bool,
    /// How many times the variance of a sum over many pixels of each channel is that of as many
    /// independent samples of the photosites' noise, which is the noise the inverse variance plane
    /// is made of: 4, 2 and 4 for a Bayer mosaic. A demosaic makes a channel's every pixel from the
    /// photosites of its color, and a sum averages those alone, so it is one over their share.
    /// `None` for frames not demosaiced, whose pixels are each a sample.
    pub aperture_variance_ratio: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryReport {
    /// Frames the combine read from disk because the set did not fit in memory.
    pub spilled_frames: u64,
    /// Calibrated lights written to disk between detection and registration, because the
    /// reference was not known until every light was detected. Zero for a resident run, a named
    /// reference, and lights the decode cache keeps.
    pub parked_lights: u64,
    /// Bytes held past the memory budget because not even the smallest step of a stage fit: one
    /// frame in work, the normalization's samples, or the combine's smallest chunk of rows beside
    /// its output planes. Stages run one after another, so this is the largest excess.
    pub overcommit_bytes: u64,
    /// The heap the run's memory plan expected to hold at its peak, the excess of a stage whose
    /// smallest step did not fit included. `None` for frames handed over with no plan.
    pub planned_peak_bytes: Option<u64>,
}

/// What calibrating the lights could not check, or did in a weaker form than asked.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CalibrationReport {
    /// Lights calibrated with a dark whose exposure, or their own, was not declared.
    pub unverified_dark_exposures: u64,
    /// Lights calibrated with a dark with which they shared no temperature reading.
    pub unverified_dark_temperatures: u64,
    /// Lights whose bias or dark was not compared with them on every sensor setting either side
    /// states (gain, ISO, offset, binning), one side not stating it.
    pub unverified_settings: u64,
    /// Lights calibrated with a flat of another filter than theirs, both stating one.
    pub filter_differences: u64,
    /// Lights whose files name no color pattern, taken as mono: their pixels showed no mosaic.
    pub inferred_mono_lights: u64,
    /// Lights of a mosaic calibrated with a bias or a dark whose files name no pattern, taken as of
    /// the same sensor.
    pub patternless_masters: u64,
    /// Lights whose dark was matched on the camera body's temperature, the two not both stating
    /// the sensor's: a weaker check, as a body reads warmer than its sensor and lags it.
    pub camera_temperature_darks: u64,
    /// Lights calibrated with a dark of another temperature, past the tolerance: warned, not
    /// refused. Each outcome holds the two temperatures.
    pub dark_temperature_differences: u64,
    /// Lights whose bias-removed dark was scaled by exposure ratio because the hot-pixel fit had
    /// too few pixels, and the exposures differ.
    pub scaled_darks: u64,
    /// Lights whose bias-removed dark was scaled by a fit on the hot pixels.
    pub fitted_dark_scales: u64,
    /// What the flat-dark was compared to the flat on, or the union over every frame the flat
    /// was stacked from; `None` without a flat-dark.
    pub flat_dark: Option<DarkComparison>,
    /// Photosites the flat's floor raised, corrected by less than their vignetting asks in every
    /// light.
    pub floored_flat_pixels: u64,
    /// The share of a light's background noise variance, of each color, that the masters brought,
    /// the mean over the lights; `None` when they took nothing from any. The lights hold that noise
    /// alike, so a stack of `n` equal lights that were not dithered has `1 + (n − 1)·share` times
    /// the variance its inverse variance states, and one dithered by over a pixel has the one
    /// stated. More master frames lower it.
    pub masters_share: Option<PerColor<f32>>,
}

/// What the drizzle left out, and how its noise is correlated.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DrizzleReport {
    /// Input pixels, over every frame, whose position a warp's SIP correction could not invert
    /// (see [`InverseWarp::pos`](crate::InverseWarp::pos)). Each deposited nothing, so the output
    /// pixels it would have reached record that frame's absence in their coverage. Zero without
    /// SIP.
    pub unconverged_points: u64,
    /// Input pixels, over every frame, left out against the registered stack: outliers
    /// ([`BlotRejection`](crate::BlotRejection)), and bounds at a place other frames measured.
    pub masked_pixels: u64,
    /// How many times the noise of a mean over a wide area is that of as many independent pixels of
    /// the output's own noise, which the inverse variance plane states: a drop spreads one sample
    /// over neighbours, and they hold its noise alike (Casertano et al. 2000, appendix A; Fruchter &
    /// Hook 2002, §7). Over an evenly dithered set of square drops. `None` for the kernels it is
    /// not known in closed form for.
    pub noise_correlation: Option<f32>,
}
