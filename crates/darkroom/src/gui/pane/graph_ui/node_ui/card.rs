//! A node card's pieces: the padding its fact-strip footer shares with the header, and the values a
//! footer shows.

use std::fmt::Display;

use crate::gui::ui_action::Ui;
use palantir::{Spacing, Text, fmt};

use crate::gui::theme::Theme;
use crate::gui::widgets::support;

/// The padding of a card's header and of its fact-strip footer, one value so they can't be tuned
/// apart.
pub(crate) fn band_padding(theme: &Theme) -> Spacing {
    Spacing::xy(theme.space.md, theme.space.sm)
}

/// One mono-styled, unlabeled value for a figure whose own shape (`1920×1080`, `RGBA · 8-bit`) says
/// what it is. `value` renders into the record pass's text arena, so a per-frame fact strip builds
/// no `String`.
pub(crate) fn bare_value(ui: &mut Ui, theme: &Theme, value: impl Display) {
    let style = support::figure_text(ui, theme);
    Text::new(fmt!(ui, "{value}")).style(&style).show(ui);
}

/// A value behind a muted micro-label.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LabeledValue<'a, V> {
    pub(crate) label: &'a str,
    pub(crate) value: V,
}

impl<V: Display> LabeledValue<'_, V> {
    /// Shows the value as [`bare_value`] behind its label, as two `Text` widgets with no wrapping
    /// panel, so the caller's panel `gap` spaces the pair.
    pub(crate) fn show(self, ui: &mut Ui, theme: &Theme) {
        Text::new(self.label)
            .style(&support::muted_text(ui, theme, theme.font.caption))
            .show(ui);
        bare_value(ui, theme, self.value);
    }
}
