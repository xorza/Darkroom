//! [`Themes`]: darkroom's theme in each scheme, and the one a frame shows.

use palantir::Window;
use palantir::{Assets, ColorScheme, LoadedTheme};

use crate::gui::theme::Theme;

/// Ayu Graphite in both schemes, built once at launch, so a turn of the scheme rebuilds nothing:
/// palantir holds the pair's widget halves and resolves the scheme each frame shows, from the
/// person's pick and the system's, and darkroom's own widgets read the half that scheme names.
#[derive(Debug)]
pub(crate) struct Themes {
    light: Theme,
    dark: Theme,
}

impl Themes {
    pub(crate) fn new() -> Self {
        Self {
            light: Theme::new(ColorScheme::Light),
            dark: Theme::new(ColorScheme::Dark),
        }
    }

    pub(crate) const fn get(&self, scheme: ColorScheme) -> &Theme {
        match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        }
    }

    /// The theme of the scheme `window` shows in, the one palantir's own widgets paint in.
    pub(crate) const fn shown(&self, window: &Window) -> &Theme {
        self.get(window.color_scheme())
    }

    /// `scheme`'s widget theme as palantir shows it, so its own widgets paint as darkroom's do.
    pub(crate) fn load(&self, scheme: ColorScheme, assets: &mut Assets) -> LoadedTheme {
        assets
            .load_theme(self.get(scheme).palantir.clone())
            .expect("darkroom's theme names no press effect")
    }
}
