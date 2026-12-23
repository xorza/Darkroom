//! Sums and means of f32 samples.
//!
//! Every path accumulates in f64 and nothing rounds until a caller asks for an f32, so rounding
//! happens once, at the edge. The vector kernel runs from one vector up and the sequential scalar
//! loop below it.

mod scalar;
mod simd;

use crate::math::sum::simd::SumF32;
use ::simd::{F32_LANES, Kernel};

/// Sum f32 values, returning the unrounded f64 total.
///
/// The suffix names the element type, not the return type: the total stays f64 so a caller that
/// splits its input combines partial sums without an f32 rounding between them.
fn sum_f32(values: &[f32]) -> f64 {
    if values.len() >= F32_LANES {
        SumF32(values).dispatch()
    } else {
        scalar::sum_f32(values)
    }
}

/// Mean of f32 values, rounded to f32 exactly once.
///
/// An empty slice is a logic error: a mean of nothing has no value to return.
pub(crate) fn mean_f32(values: &[f32]) -> f32 {
    debug_assert!(!values.is_empty(), "mean of an empty slice");
    (sum_f32(values) / values.len() as f64) as f32
}

#[cfg(feature = "internals")]
pub(crate) mod bench;

#[cfg(test)]
mod tests;
