//! [`Clamp`]: which ends of the nominal range an op holds an `f32` result to.

use common::IntrospectEnum;

/// Clamp to selected ends of `[0, max]`. Integer stores always saturate. Float stores preserve the
/// result.
///
/// Like Nuke's Grade, [`Self::DEFAULT`] uses [`Self::Black`] so negative backgrounds cannot darken
/// a later Add and linear highlights survive above white.
///
/// `type_id` is this enum's identity to an introspecting consumer, which stores it, so it is
/// fixed for the life of the type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "3360655d-16af-47d8-a1bb-7ef0b3f0ddf9")]
#[repr(u8)]
pub enum Clamp {
    None,
    Black,
    #[config(label = "Black and White")]
    BlackAndWhite,
}

impl Clamp {
    pub const DEFAULT: Self = Self::Black;

    /// The least result kept: black, or `−∞` where the clamp holds no black.
    pub(crate) const fn low(self) -> f32 {
        match self {
            Self::None => f32::NEG_INFINITY,
            Self::Black | Self::BlackAndWhite => 0.0,
        }
    }

    /// The greatest result kept over a range whose white is `max`, or `+∞` where the clamp holds
    /// no white.
    pub(crate) const fn high(self, max: f32) -> f32 {
        match self {
            Self::None | Self::Black => f32::INFINITY,
            Self::BlackAndWhite => max,
        }
    }

    /// The number `packed.wgsl`'s `hold` takes: how many ends the clamp holds.
    #[cfg(feature = "wgpu")]
    pub(crate) const fn shader_code(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Black => 1,
            Self::BlackAndWhite => 2,
        }
    }
}

impl Default for Clamp {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    /// `value` held to `[low, high]` by compare-selects, `low > v ? low : v` then
    /// `v > high ? high : v`, which keep a NaN and a signed zero as `simd`'s `max` and `min` do.
    #[inline]
    pub(crate) fn hold(value: f32, low: f32, high: f32) -> f32 {
        let value = if low > value { low } else { value };
        if value > high { high } else { value }
    }
}

#[cfg(test)]
mod tests {
    use common::IntrospectEnum;

    use crate::ops::clamp::Clamp;

    /// The names are what a saved graph holds, so a renamed variant is a format change.
    #[test]
    fn each_clamp_keeps_its_stored_name_and_label() {
        assert_eq!(Clamp::VARIANTS, ["none", "black", "black_and_white"]);
        assert_eq!(Clamp::LABELS, ["None", "Black", "Black and White"]);
        assert_eq!(Clamp::DISPLAY_NAME, "Clamp");
        assert_eq!(Clamp::default(), Clamp::Black);
    }
}
