//! A simple RGB color as three `f32` channel values.

use imaginarium::LUMA_WEIGHTS;

/// An RGB color: three `f32` channel values. A small value type for per-pixel color work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rgb {
    pub(crate) r: f32,
    pub(crate) g: f32,
    pub(crate) b: f32,
}

impl Rgb {
    pub(crate) const ZERO: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
    };

    /// The unweighted channel mean `(r + g + b) / 3`.
    #[inline]
    pub(crate) const fn intensity(self) -> f32 {
        (self.r + self.g + self.b) * (1.0 / 3.0)
    }

    /// The Rec. 709 luma of a display-domain value.
    #[inline]
    pub(crate) const fn luma(self) -> f32 {
        let [r, g, b] = LUMA_WEIGHTS;
        r * self.r + g * self.g + b * self.b
    }

    #[inline]
    pub(crate) const fn scale(self, f: f32) -> Self {
        Self {
            r: self.r * f,
            g: self.g * f,
            b: self.b * f,
        }
    }

    /// This pixel moved to the intensity `target` with its hue kept, as
    /// [`Self::scale_in_display`] does. A pixel with no positive intensity, or a NaN one, has no hue
    /// to keep and goes black.
    #[inline]
    pub(crate) fn with_intensity(self, target: f32) -> Self {
        let intensity = self.intensity();
        if intensity.is_nan() || intensity <= 0.0 {
            return Self::ZERO;
        }
        self.scale_in_display(target / intensity)
    }

    /// Every channel times `f`, in display range: if one would pass white, all three are divided by
    /// the largest, as clipping it would shift the hue, and a channel below black is clamped to 0.
    #[inline]
    pub(crate) fn scale_in_display(self, f: f32) -> Self {
        let scaled = self.scale(f);
        let max = scaled.r.max(scaled.g).max(scaled.b);
        let capped = if max > 1.0 {
            scaled.scale(1.0 / max)
        } else {
            scaled
        };
        Self {
            r: capped.r.max(0.0),
            g: capped.g.max(0.0),
            b: capped.b.max(0.0),
        }
    }
}

#[cfg(test)]
mod tests;
