//! [`PixelSample`]: one pixel's channels, in the type its image stores them in.

/// One pixel's channels in its image's own sample type: [`ColorFormat`]'s nine products as
/// values, so none is invalid.
///
/// [`ColorFormat`]: crate::ColorFormat
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PixelSample {
    U8(Channels<u8>),
    U16(Channels<u16>),
    F32(Channels<f32>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels<T> {
    Mono(T),
    Rgb([T; 3]),
    Rgba([T; 4]),
}

impl<T: Copy> Channels<T> {
    pub(crate) fn of(values: &[T]) -> Self {
        match *values {
            [mono] => Self::Mono(mono),
            [r, g, b] => Self::Rgb([r, g, b]),
            [r, g, b, a] => Self::Rgba([r, g, b, a]),
            _ => panic!("a pixel holds 1, 3 or 4 channels, not {}", values.len()),
        }
    }

    pub const fn as_slice(&self) -> &[T] {
        match self {
            Self::Mono(mono) => std::slice::from_ref(mono),
            Self::Rgb(rgb) => rgb,
            Self::Rgba(rgba) => rgba,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::color::pixel_sample::Channels;

    #[test]
    fn channels_come_from_one_three_or_four_values() {
        assert_eq!(Channels::of(&[7_u8]), Channels::Mono(7));
        assert_eq!(Channels::of(&[1_u8, 2, 3]), Channels::Rgb([1, 2, 3]));
        assert_eq!(Channels::of(&[1_u8, 2, 3, 4]).as_slice(), [1, 2, 3, 4]);
    }
}
