//! [`TrailGrowth`]: how a rejected trail takes its faint edges with it.

use crate::combine::rejection::Rejection;
use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;

/// Leave a frame out around each trail the rejection cut from it.
///
/// A satellite's or an aircraft's trail fades across its width, and where it falls to a few sigma of
/// one frame no clip of single pixels sees it: two faint ridges stay beside a cut trail, the same all
/// along it. So the samples a frame lost above the band are read as a picture. Those that lie in a
/// line, `min_length_px` long at least and five times as long as wide, grow by `grow_px`, and the
/// pixels they reach are combined again without that frame's samples there. A star's cut core is
/// round and grows nothing, and no pixel is left with fewer samples than the configuration's
/// `min_survivors`.
///
/// It holds a bit a sample and combines the rows with a trail twice. Two trails that cross in one
/// frame read as one wide patch and stay as the rejection left them, unless one is far the longer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrailGrowth {
    /// The shortest line that is a trail, in pixels.
    pub min_length_px: u32,
    /// How far past the samples the rejection cut a trail reaches, in pixels.
    pub grow_px: u32,
}

impl Default for TrailGrowth {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TrailGrowth {
    /// Lines of 40 pixels and more, grown by 3: a trail of 4 pixels FWHM and a peak of 20σ is cut out
    /// to 3 pixels from its axis, and past the 6 it grows to holds under 0.01σ.
    pub const DEFAULT: Self = Self {
        min_length_px: 40,
        grow_px: 3,
    };

    /// The furthest a trail grows, as far as a mask is dilated in one pass.
    pub const MAX_GROW_PX: u32 = 63;

    /// Validate the figures, and that `rejection` cuts what stands out: a trim cuts the highest
    /// samples of every pixel, which draw no trail.
    pub(crate) fn validate(self, rejection: Rejection) -> Result<(), InvalidConfigField> {
        let min_length = ConfigField::new("trails.min_length_px", self.min_length_px);
        min_length.must_be("at least 1", self.min_length_px >= 1)?;
        min_length.must_be(
            "absent beside a trim, whose cuts draw no trail",
            !matches!(rejection, Rejection::Trim(_)),
        )?;
        ConfigField::new("trails.grow_px", self.grow_px).must_be(
            "between 1 and 63",
            (1..=Self::MAX_GROW_PX).contains(&self.grow_px),
        )
    }
}
