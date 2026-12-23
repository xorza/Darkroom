//! Star detection and centroid computation for image registration.
//!
//! # Example
//!
//! ```no_run
//! use lumos::{InvalidConfigField, LinearImage, StarDetectionConfig, StarDetector};
//!
//! # fn example(image: &LinearImage) -> Result<(), InvalidConfigField> {
//! let config = StarDetectionConfig::wide_field();
//!
//! let mut config = StarDetectionConfig::default();
//! config.filter.min_snr = 15.0;
//! config.extraction.sigma_threshold = 3.0;
//!
//! let mut detector = StarDetector::checked(config)?;
//! let result = detector.detect(image);
//!
//! println!("Found {} stars", result.stars.len());
//! # Ok(())
//! # }
//! ```

pub(crate) mod bg;
pub(crate) mod centroid;
mod convolution;
mod deblend;
pub(crate) mod detection_filter;
pub(crate) mod detection_plane;
mod duplicates;
pub(crate) mod labeling;
mod median_filter;
pub(crate) mod refined_bg;
pub(crate) mod resources;
pub(crate) mod roundness;
pub(crate) mod star;
pub(crate) mod star_detection_config;
pub(crate) mod star_detector;
mod threshold_mask;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
