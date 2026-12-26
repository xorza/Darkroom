//! [`FitsFullScale`]: what a person says the samples of floating-point files reach.

use lumos::FloatScale;
use scenarium::{DataType, DynamicValue, FloatSpan, InputDecl, InvokeError, InvokeResult};

/// The full scale of floating-point files: past [`FloatScale::NORMALIZED_MAX`], or 1 for samples a
/// program normalized. `None` when unset: such a file is read by its own `DATAMAX`, or as
/// normalized where it states none, and refused when its samples show otherwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FitsFullScale(Option<f64>);

impl FitsFullScale {
    pub(crate) const UNSET: Self = Self(None);

    pub(crate) fn input() -> InputDecl {
        InputDecl::optional("Full Scale", DataType::Float)
            .description(
                "What the samples of floating-point files reach: 65535 for 16-bit data, 1 for \
                 samples of 0 to 1. It is taken over the file's own DATAMAX. Unset takes them as \
                 normalized unless DATAMAX says otherwise, and refuses those that are not.",
            )
            .float_span(FloatSpan::at_least(1.0))
    }

    /// The scale in `value`, a node's input `idx`.
    pub(crate) fn of(idx: usize, value: &DynamicValue) -> InvokeResult<Self> {
        if matches!(value, DynamicValue::Unbound) {
            return Ok(Self::UNSET);
        }
        let scale = value.required_f64();
        if scale != 1.0 && !(scale.is_finite() && scale > FloatScale::NORMALIZED_MAX) {
            return Err(InvokeError::invalid_input(
                idx,
                "1, or a finite full scale above 10",
                scale,
            ));
        }
        Ok(Self(Some(scale)))
    }
}

impl From<FitsFullScale> for FloatScale {
    fn from(FitsFullScale(scale): FitsFullScale) -> Self {
        match scale {
            None => Self::Auto,
            Some(1.0) => Self::Normalized { unit: None },
            Some(scale) => Self::FullScale(scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use lumos::FloatScale;
    use scenarium::{ConstValue, DynamicValue};

    use crate::astro::config::fits_full_scale::FitsFullScale;

    #[test]
    fn a_scale_is_the_readers_unless_it_is_no_scale() {
        let read = |value: DynamicValue| FitsFullScale::of(3, &value).map(FloatScale::from);
        assert_eq!(read(DynamicValue::Unbound).unwrap(), FloatScale::Auto);
        for (scale, expected) in [
            (1.0, FloatScale::Normalized { unit: None }),
            (10.5, FloatScale::FullScale(10.5)),
            (65_535.0, FloatScale::FullScale(65_535.0)),
        ] {
            assert_eq!(read(ConstValue::Float(scale).into()).unwrap(), expected);
        }
        for scale in [0.5, 4.0, 10.0, 0.0, -65_535.0, f64::INFINITY, f64::NAN] {
            read(ConstValue::Float(scale).into()).unwrap_err();
        }
    }
}
