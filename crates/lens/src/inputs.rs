//! The one place a wired scalar is held finite.

use scenarium::{DynamicValue, InvokeError, InvokeResult};

/// What an input read as an `f32` takes.
pub(crate) const FINITE_F32: &str = "a finite number a 32-bit float holds";

/// The number in input `idx`, which a wire can fill with any float, as an `f32`: checked after the
/// cast, so one past the range of an `f32` is refused.
pub(crate) fn finite_f32(inputs: &[DynamicValue], idx: usize) -> InvokeResult<f32> {
    let value = inputs[idx].required_f64();
    let narrowed = value as f32;
    if narrowed.is_finite() {
        Ok(narrowed)
    } else {
        Err(InvokeError::invalid_input(idx, FINITE_F32, value))
    }
}

/// [`finite_f32`] as an `f64`.
pub(crate) fn finite_f64(inputs: &[DynamicValue], idx: usize) -> InvokeResult<f64> {
    let value = inputs[idx].required_f64();
    if value.is_finite() {
        Ok(value)
    } else {
        Err(InvokeError::invalid_input(idx, "a finite number", value))
    }
}
