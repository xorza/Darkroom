//! [`FullScale`]: what a person says the samples of floating-point files reach.

use lumos::FitsFloatScale;
use scenarium::{DataType, DynamicValue, FloatSpan, InputDecl, InvokeError, InvokeResult};

/// The full scale of floating-point FITS files whose headers state none, `None` when unset: such a
/// file is read as normalized, and refused when its samples show that it is not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FullScale(Option<f64>);

impl FullScale {
    pub(crate) const UNSET: Self = Self(None);

    pub(crate) fn input() -> InputDecl {
        InputDecl::optional("Full Scale", DataType::Float)
            .description(
                "What the samples of floating-point FITS files reach where the files do not state \
                 it: 65535 for 16-bit data. Unset takes them as normalized, 0 to 1, and refuses \
                 those that are not.",
            )
            .float_span(FloatSpan::at_least(1.0))
    }

    /// The scale in `value`, a node's input `idx`.
    pub(crate) fn of(idx: usize, value: &DynamicValue) -> InvokeResult<Self> {
        if matches!(value, DynamicValue::Unbound) {
            return Ok(Self::UNSET);
        }
        let scale = value.required_f64();
        if !(scale.is_finite() && scale >= 1.0) {
            return Err(InvokeError::invalid_input(
                idx,
                "a finite full scale of at least 1",
                scale,
            ));
        }
        Ok(Self(Some(scale)))
    }
}

impl From<FullScale> for FitsFloatScale {
    fn from(FullScale(scale): FullScale) -> Self {
        scale.map_or(Self::Auto, Self::FullScale)
    }
}

#[cfg(test)]
mod tests {
    use lumos::FitsFloatScale;
    use scenarium::{ConstValue, DynamicValue};

    use crate::astro::config::full_scale::FullScale;

    #[test]
    fn a_scale_is_the_readers_unless_it_is_no_scale() {
        let read = |value: DynamicValue| FullScale::of(3, &value).map(FitsFloatScale::from);
        assert_eq!(read(DynamicValue::Unbound).unwrap(), FitsFloatScale::Auto);
        for scale in [1.0, 65_535.0] {
            assert_eq!(
                read(ConstValue::Float(scale).into()).unwrap(),
                FitsFloatScale::FullScale(scale)
            );
        }
        for scale in [0.5, 0.0, -65_535.0, f64::INFINITY, f64::NAN] {
            read(ConstValue::Float(scale).into()).unwrap_err();
        }
    }
}
