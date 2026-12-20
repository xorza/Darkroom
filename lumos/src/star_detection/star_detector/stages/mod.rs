//! Pipeline stages of star detection, in run order: the prepared frame (FWHM estimate, detection
//! planes, measurement), detection of candidates, and filtering.

pub(crate) mod detect;
pub(crate) mod filter;
pub(crate) mod fwhm;
pub(crate) mod prepared_frame;

use crate::math::statistics;

/// Floor for a MAD-scaled FWHM rejection threshold, as a fraction of the median, so a near-uniform
/// distribution (MAD ≈ 0) keeps a nonzero threshold.
const FWHM_MAD_FLOOR_FRACTION: f32 = 0.1;

/// The median and σ (from the MAD) of a set of FWHMs, which both FWHM clips are stated in.
#[derive(Debug, Clone, Copy)]
struct FwhmSpread {
    median: f32,
    sigma: f32,
}

impl FwhmSpread {
    /// The spread of `values` (reordered), with `deviations` as scratch: the MAD floored at
    /// [`FWHM_MAD_FLOOR_FRACTION`] of the median, carried to σ for the count.
    fn of(values: &mut [f32], deviations: &mut Vec<f32>) -> Self {
        let median = statistics::median_mut(values);
        let mad = statistics::mad_with_scratch(values, median, deviations);
        Self {
            median,
            sigma: statistics::sigma_of_mad(
                statistics::mad_floored(mad, median, FWHM_MAD_FLOOR_FRACTION),
                values.len(),
            ),
        }
    }
}
