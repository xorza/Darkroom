//! Pipeline stages of star detection, in run order: the prepared frame (FWHM estimate, detection
//! planes, measurement), detection of candidates, and filtering.

pub(crate) mod detect;
pub(crate) mod filter;
pub(crate) mod fwhm;
pub(crate) mod prepared_frame;
