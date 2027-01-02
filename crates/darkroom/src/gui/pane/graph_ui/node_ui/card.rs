//! A node card's pieces: the padding its footer shares with the header, the margin its ports hang
//! by, and the values a footer shows.

use std::fmt::Display;

use palantir::{Spacing, Text, fmt};

use crate::core::document::port_ref::PortKind;
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;

/// The padding of a card's header and of its footer, one value so they can't be tuned
/// apart.
pub(crate) fn band_padding(theme: &Theme) -> Spacing {
    Spacing::xy(theme.space.md, theme.space.sm)
}

/// The margin that hangs a port glyph of `radius` on the body's edge on `kind`'s side, its center
/// on the edge: past the column inset (`port.col_pad_x`) and the body's stroke, which folds into
/// the body's content padding, then out by `radius`. It takes back the glyph's width and its cell's
/// `space.xs` gap, so the label beside it starts at the column inset whatever the glyph's size, and
/// where a row has no glyph.
pub(super) fn port_margin(theme: &Theme, kind: PortKind, radius: f32) -> Spacing {
    let overhang = radius + theme.port.col_pad_x + theme.card.border_width;
    let back = overhang - 2.0 * radius - theme.space.xs;
    match kind {
        PortKind::Input => Spacing::new(-overhang, 0.0, back, 0.0),
        PortKind::Output => Spacing::new(back, 0.0, -overhang, 0.0),
    }
}

/// One mono-styled, unlabeled value in the muted ink, as a footer is quiet, for a figure whose own shape (`1920×1080`, `RGBA · 8-bit`) says
/// what it is. `value` renders into the record pass's text arena, so a per-frame fact strip builds
/// no `String`.
pub(crate) fn bare_value(ui: &mut Ui, theme: &Theme, value: impl Display) {
    Text::new(fmt!(ui, "{value}"))
        .style(&theme.text.small_figure_muted)
        .show(ui);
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
            .style(&theme.text.small_muted)
            .show(ui);
        bare_value(ui, theme, self.value);
    }
}

#[cfg(test)]
mod tests {
    use palantir::ColorScheme;

    use super::*;
    use crate::gui::pane::graph_ui::node_ui::port_glyph;

    /// A port glyph hangs on the body's edge and takes no room in its cell, so every label starts
    /// at the column inset, the border plus `space.md`, as the header's title does: the glyph's
    /// left edge sits a radius out from the body's edge, and its margins, width and the cell's gap
    /// sum to zero, for the plain 12 px circle, a required input's bigger one, and on either side.
    #[test]
    fn a_port_glyph_hangs_on_the_edge_and_leaves_its_label_at_the_inset() {
        let theme = Theme::new(ColorScheme::Dark);
        let inset = theme.card.border_width + theme.port.col_pad_x;
        assert_eq!(inset, theme.card.border_width + theme.space.md);
        // A required input's disc: the 12 px port and a 2 px ring each side, 12 + 2 × 2 = 16.
        let enlarged = port_glyph::enlarged_diameter(theme.port.size, theme.stroke.line);
        assert_eq!(enlarged, 16.0);
        for radius in [theme.port.radius(), enlarged * 0.5] {
            let input = port_margin(&theme, PortKind::Input, radius);
            let [left, _, right, _] = input.to_array();
            // From the body's outer edge: the cell starts at the inset, the glyph a margin before
            // it.
            assert_eq!(inset + left, -radius, "the glyph's center is on the edge");
            assert_eq!(
                left + 2.0 * radius + right + theme.space.xs,
                0.0,
                "{radius}"
            );
            let output = port_margin(&theme, PortKind::Output, radius);
            assert_eq!(output.to_array(), [right, 0.0, left, 0.0], "mirrored");
        }
    }
}
