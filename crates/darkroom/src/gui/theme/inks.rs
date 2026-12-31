//! [`Inks`]: the text inks.

use palantir::RgbaF32;
use palantir::widget::{Lerp, ThemeSlots};

use crate::gui::theme::palette::Palette;

/// The inks text is drawn in, loudest first.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct Inks {
    /// Primary ink: titles, values, body text.
    pub(crate) text: RgbaF32,
    /// De-emphasized ink: secondary text, a resting control's glyph, hints.
    pub(crate) muted: RgbaF32,
    /// A control that answers nothing now.
    pub(crate) disabled: RgbaF32,
}

impl Inks {
    pub(super) const fn from_palette(p: &Palette) -> Self {
        Self {
            text: p.text,
            muted: p.text_muted,
            disabled: p.text_disabled,
        }
    }
}
