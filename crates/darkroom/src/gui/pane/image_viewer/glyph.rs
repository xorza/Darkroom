//! The viewer's own drawn vocabulary, past the shared [`Icon`] set: the backdrop swatches and
//! the checkerboard tile behind a transparent image.
//!
//! [`Icon`]: crate::gui::widgets::icon::Icon

use palantir::widget::Recorder;
use palantir::{Border, Rect, RgbaF32, Shape};

use crate::core::io::preferences::ViewerBg;
use crate::gui::theme::Theme;

/// A backdrop's swatch: a square the toolbar icon's size centered in the `s`-sized box, filled with
/// the one color it paints, `fill`, or a mini checker, rounded as a mark and ringed, so that it stands
/// off a bar of its own color.
pub(super) fn swatch(ui: &mut Recorder, theme: &Theme, s: f32, fill: Option<RgbaF32>) {
    let d = theme.icon.toolbar.icon;
    let o = (s - d) * 0.5;
    let radius = theme.radius.mark;
    let rect = Rect::new(o, o, d, d);
    if let Some(fill) = fill {
        ui.add_shape(Shape::rect().at(rect).corners(radius), fill);
    } else {
        let (light, dark) = (theme.viewer.checker_light, theme.viewer.checker_dark);
        ui.add_shape(Shape::rect().at(rect).corners(radius), dark);
        // Two light quads on the diagonal make the 2×2 mini checker.
        let h = d * 0.5;
        for cell in [Rect::new(o, o, h, h), Rect::new(o + h, o + h, h, h)] {
            ui.add_shape(Shape::rect().at(cell), light);
        }
    }
    // Ring on top so the checker quads can't cover it.
    ui.add_shape(
        Shape::rect().at(rect).corners(radius),
        Border::new(theme.viewer.swatch_ring, theme.stroke.line),
    );
}

/// The single color `mode` paints, or `None` for the checker, which is a
/// pattern. The one mapping the swatch and the viewer's backdrop both read.
pub(super) const fn flat_fill(theme: &Theme, mode: ViewerBg) -> Option<RgbaF32> {
    match mode {
        ViewerBg::Theme => Some(theme.canvas.bg),
        ViewerBg::Black => Some(RgbaF32::BLACK),
        ViewerBg::White => Some(RgbaF32::WHITE),
        ViewerBg::Checker => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use palantir::ColorScheme;

    /// Every flat backdrop maps to its one color, and the checker, a
    /// pattern, to none.
    #[test]
    fn each_flat_backdrop_has_one_fill_and_the_checker_none() {
        let theme = Theme::new(ColorScheme::Dark);
        assert_eq!(flat_fill(&theme, ViewerBg::Theme), Some(theme.canvas.bg));
        assert_eq!(flat_fill(&theme, ViewerBg::Black), Some(RgbaF32::BLACK));
        assert_eq!(flat_fill(&theme, ViewerBg::White), Some(RgbaF32::WHITE));
        assert_eq!(flat_fill(&theme, ViewerBg::Checker), None);
    }
}
