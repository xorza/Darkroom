//! The sequential sum: the path below the vector gate, and the reference the vector kernel is
//! tested against.

/// Sum f32 values into an f64 accumulator, unrounded.
///
/// Naive f64 accumulation beats f32 compensated summation by orders of magnitude at any length
/// this crate sums (error `n·2⁻⁵³` against `2·2⁻²⁴`), so the wider accumulator is the accurate
/// choice, not a fallback.
#[inline]
pub(super) fn sum_f32(values: &[f32]) -> f64 {
    values.iter().map(|&value| f64::from(value)).sum::<f64>()
}
