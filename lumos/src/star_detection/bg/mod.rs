//! Background estimation for star detection.
//!
//! Sigma-clipped tile statistics, interpolated by the mesh's natural bicubic spline into a
//! C²-continuous background map (matching SExtractor/SEP).

pub(crate) mod bg_estimate;
pub(crate) mod sky_noise;
pub(crate) mod workspace;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
