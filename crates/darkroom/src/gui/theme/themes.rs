//! [`Themes`]: the theme in each scheme, as the window is given it and as an update reads it.

use palantir::{Assets, ColorScheme, LoadedTheme, ThemeSet, Window};

use crate::gui::theme::Theme;
use crate::gui::theme::palette::Palette;

/// Ayu Graphite in both schemes, built once at launch, so a turn of the scheme rebuilds nothing.
/// The window holds the pair too: a record reads the theme it shows, which fades from one scheme to
/// the other ([`Recorder::theme_part`](palantir::widget::Recorder::theme_part)), and an update the
/// one it settles in ([`Self::settled`]).
#[derive(Debug)]
pub(crate) struct Themes {
    light: SchemeTheme,
    dark: SchemeTheme,
}

/// One scheme's theme: darkroom's own part, and palantir's, which paints its widgets alike.
#[derive(Debug)]
pub(crate) struct SchemeTheme {
    pub(crate) own: Theme,
    pub(crate) palantir: palantir::Theme,
}

impl SchemeTheme {
    pub(crate) fn new(scheme: ColorScheme) -> Self {
        Theme::build(&Palette::load(scheme))
    }

    /// The two as one theme for a window to show.
    pub(crate) fn load(&self, assets: &mut Assets) -> LoadedTheme {
        assets
            .load_theme(ThemeSet::from(self.palantir.clone()).with(self.own.clone()))
            .expect("darkroom's theme names no effect but palantir's own")
    }
}

impl Themes {
    pub(crate) fn new() -> Self {
        Self {
            light: SchemeTheme::new(ColorScheme::Light),
            dark: SchemeTheme::new(ColorScheme::Dark),
        }
    }

    pub(crate) const fn get(&self, scheme: ColorScheme) -> &SchemeTheme {
        match scheme {
            ColorScheme::Light => &self.light,
            ColorScheme::Dark => &self.dark,
        }
    }

    /// Darkroom's theme in the scheme `window` settles in.
    pub(crate) const fn settled(&self, window: &Window) -> &Theme {
        &self.get(window.color_scheme()).own
    }
}
