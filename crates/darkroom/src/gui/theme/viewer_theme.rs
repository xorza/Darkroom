//! [`ViewerTheme`]: what the image viewer paints past the shared widgets.

use glam::UVec2;
use palantir::widget::{Lerp, ThemeSlots};
use palantir::{Image, RgbaF32, SpaceSteps};

use crate::gui::theme::inks::Inks;
use crate::gui::theme::palette::Palette;

/// The resting swatch ring's alpha: visible on every backdrop, louder on none. A translucent
/// layer, not a wash, as the swatch it rings shows any of four backdrops.
const SWATCH_RING_ALPHA: f32 = 0.4;

/// The image viewer's own inks: the checker behind a transparent image and the ring around a
/// backdrop swatch.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct ViewerTheme {
    /// The checker's light square.
    pub(crate) checker_light: RgbaF32,
    /// The checker's dark square.
    pub(crate) checker_dark: RgbaF32,
    /// The side of one checker square on screen, fixed as the image pans and zooms: it is a
    /// transparency reference, not content.
    pub(crate) checker_square: f32,
    /// The ring around a backdrop swatch that is not picked.
    pub(crate) swatch_ring: RgbaF32,
}

impl ViewerTheme {
    pub(super) const fn new(p: &Palette, space: &SpaceSteps, ink: &Inks) -> Self {
        Self {
            checker_light: p.checker_light,
            checker_dark: p.checker_dark,
            checker_square: space.sm,
            swatch_ring: ink.muted.with_alpha(SWATCH_RING_ALPHA),
        }
    }

    /// The 2×2 checkerboard tile in the checker inks: one full period, stamped across the pane
    /// through `ImagePaint::tile` and `ImageFilter::Nearest`.
    pub(crate) fn checker(&self) -> Image {
        let [light, dark] = [self.checker_light, self.checker_dark].map(RgbaF32::to_srgba8);
        let mut tile = Image::blank(UVec2::splat(2));
        tile.fill_with(|at| if (at.x + at.y) % 2 == 0 { light } else { dark });
        tile
    }
}
