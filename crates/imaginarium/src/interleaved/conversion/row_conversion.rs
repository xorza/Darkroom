//! [`RowConversion`]: how a row of one format becomes a row of another.

use simd::IsaTier;

use crate::color::color_format::ColorFormat;
use crate::interleaved::conversion::scalar;
use crate::interleaved::conversion::scalar::ScalarRowFn;
use crate::interleaved::conversion::vector_conversion::VectorConversion;

/// The vector kernel of a pair of formats, on this CPU's widest tier, or the scalar reference of a
/// pair that has none.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RowConversion {
    Vector {
        kernel: VectorConversion,
        tier: IsaTier,
    },
    Scalar(ScalarRowFn),
}

impl RowConversion {
    /// # Panics
    /// When the formats are one: a conversion to the same format is a copy the caller makes.
    pub(crate) fn of(from: ColorFormat, to: ColorFormat) -> Self {
        assert_ne!(from, to, "a conversion to the same format is a copy");
        VectorConversion::of(from, to).map_or_else(
            || Self::Scalar(scalar::row_converter(from, to)),
            |kernel| Self::Vector {
                kernel,
                tier: IsaTier::widest(),
            },
        )
    }

    /// One packed row of `width` pixels, `src` into `dst`; `src` may run on past the row.
    #[inline]
    pub(crate) fn run(self, src: &[u8], dst: &mut [u8], width: usize) {
        match self {
            Self::Vector { kernel, tier } => kernel.convert_row(tier, src, dst, width),
            Self::Scalar(convert_row) => convert_row(src, dst, width),
        }
    }
}
