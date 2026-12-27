//! [`Checker`]: the checkerboard behind a transparent image, as a texture.

use palantir::{Assets, ImageHandle};

use crate::gui::theme::Theme;

const FITS: &str = "checker image fits every supported GPU";

/// The 2×2 tile a viewer's backdrop repeats. One serves both schemes, which paint one checker
/// (`theme::tests::both_schemes_paint_one_checker`).
#[derive(Debug)]
pub(crate) struct Checker {
    tile: ImageHandle,
}

impl Checker {
    pub(crate) fn load(assets: &mut Assets, theme: &Theme) -> Self {
        Self {
            tile: assets.load_image(&theme.viewer.checker()).expect(FITS),
        }
    }

    pub(crate) const fn tile(&self) -> &ImageHandle {
        &self.tile
    }

    /// Fill the tile again where a lost device took its texture: `theme` holds its texels, so the
    /// image needs no copy to survive the loss.
    pub(crate) fn refill(&self, assets: &mut Assets, theme: &Theme) {
        if !self.tile.is_resident() {
            assets
                .update_image(&self.tile, &theme.viewer.checker())
                .expect(FITS);
        }
    }
}

#[cfg(test)]
mod tests {
    use palantir::internals::{headless_test_gpu, isolated_headless_test_gpu};
    use palantir::{ColorScheme, OffscreenHost};

    use crate::gui::theme::Theme;
    use crate::gui::theme::checker::Checker;

    /// A new device holds none of the old one's textures, and a refill fills the same handle
    /// again.
    #[test]
    fn a_checker_tile_fills_again_on_a_new_device() {
        let theme = Theme::new(ColorScheme::Dark);
        let first = isolated_headless_test_gpu();
        let mut host = OffscreenHost::builder(first.handles()).build();
        let mut assets = host.assets();
        let checker = Checker::load(&mut assets, &theme);
        assert!(checker.tile().is_resident());

        let device = headless_test_gpu();
        host.recover(device.handles());
        assert!(!checker.tile().is_resident());

        checker.refill(&mut assets, &theme);
        assert!(checker.tile().is_resident());
    }
}
