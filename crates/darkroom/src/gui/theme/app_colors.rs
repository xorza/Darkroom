//! [`AppColors`]: the colors belonging to no single widget — the selection accent, the surround
//! and the link.

use palantir::RgbaF32;
use palantir::widget::{Lerp, ThemeSlots};

use crate::gui::theme::color;
use crate::gui::theme::palette::Palette;

/// How far a hovered link pulls toward the palette's lift, further than a port's hover lift: a
/// link is text, whose thin strokes need the larger step to read as lit.
const LINK_HOVER_LIFT: f32 = 0.5;

/// The colors that belong to no single widget.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct AppColors {
    /// The accent marks the selection (the rubber band and the selected node's border, one color
    /// from sweep to committed halo), the focus, a checked box and a dialog's main action, and
    /// nothing else: a link, a toggle that is on and a range's fill are neutral. Refused: the
    /// accent on every control, where the selected node was one lime thing among ten.
    pub(crate) accent: RgbaF32,
    /// The band the menu bar, the status bar and every tab strip sit on: between `canvas.bg` and
    /// the nodes, so the surround recedes and the selected tab, which takes `canvas.bg`, reads
    /// as one with the graph.
    pub(crate) surround_bg: RgbaF32,
    /// A text link at rest, and lifted halfway to the palette's lift under the pointer: lighter on
    /// a dark ground, darker on a light one.
    pub(crate) link: RgbaF32,
    pub(crate) link_hovered: RgbaF32,
}

impl AppColors {
    pub(super) const fn from_palette(p: &Palette) -> Self {
        Self {
            accent: p.accent,
            surround_bg: p.surround_bg,
            link: p.link,
            link_hovered: color::toward(p.link, p.lift, LINK_HOVER_LIFT),
        }
    }

    /// Rubber-band interior: `accent` at 12%, pairing with [`Self::selection_border`]. Translucent,
    /// so the nodes and wires the band sweeps show through.
    pub(crate) const fn selection_fill(&self) -> RgbaF32 {
        self.accent.with_alpha(0.12)
    }

    /// Rubber-band outline — `accent` near-opaque.
    pub(crate) const fn selection_border(&self) -> RgbaF32 {
        self.accent.with_alpha(0.85)
    }
}
