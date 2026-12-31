//! [`BarTheme`]: the glass a floating bar wears.

use palantir::widget::{Lerp, ThemeSlots};
use palantir::{Chrome, Material, MenuTheme, Shadow};

/// A floating bar's box: its panel over the material under it, as palantir's popups pair the two.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct BarTheme {
    pub(crate) panel: Chrome,
    pub(crate) material: Option<Material>,
}

impl BarTheme {
    /// The menu's glass without its shadow: a bar stands over the canvas for as long as the pane
    /// does, where a popup has just risen.
    pub(super) fn over(menu: &MenuTheme) -> Self {
        Self {
            panel: menu.panel.clone().with_shadow(Shadow::NONE),
            material: menu.material.clone(),
        }
    }
}
