//! [`TextTiers`]: the styles darkroom sets its text in.

use palantir::widget::{Lerp, ThemeSlots};
use palantir::{FontFamily, FontWeight, TextSteps, TextStyle};

use crate::gui::theme::inks::Inks;

/// A style for each kind of text, by its prominence. A label in the ink of a status, a log level or a
/// port takes one of these with that color.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct TextTiers {
    /// What most text is, and what a palantir widget sets its label in.
    pub(crate) body: TextStyle,
    pub(crate) body_muted: TextStyle,

    /// At the caption size, for a note beside the body or under it.
    pub(crate) small: TextStyle,
    pub(crate) small_muted: TextStyle,

    /// A node's name in the inspector, a dialog's title. The canvas draws a node's name bold too,
    /// at the body tier its row has room for.
    pub(crate) title: TextStyle,

    /// Over a section of a pane.
    pub(crate) heading: TextStyle,

    /// Over a group: a column of the interface table, a preferences section, a palette category.
    pub(crate) caption: TextStyle,

    /// A readout in the monospace family, so its digits hold their column.
    pub(crate) figure: TextStyle,
    pub(crate) figure_muted: TextStyle,
    /// [`Self::figure`] at the caption size.
    pub(crate) small_figure: TextStyle,
    pub(crate) small_figure_muted: TextStyle,
}

impl TextTiers {
    /// The tiers over `ambient`, the text of palantir's own widgets.
    pub(super) const fn over(ambient: TextStyle, font: &TextSteps, ink: &Inks) -> Self {
        let body = ambient.with_font_size(font.body).with_color(ink.text);
        let small = body.with_font_size(font.caption);
        let small_muted = small.with_color(ink.muted);
        let figure = body.with_family(FontFamily::MONO);
        let small_figure = small.with_family(FontFamily::MONO);
        Self {
            body,
            body_muted: body.with_color(ink.muted),
            small,
            small_muted,
            title: body.with_font_size(font.title).bold(),
            heading: body.with_weight(FontWeight::SEMI_BOLD),
            caption: small_muted.with_weight(FontWeight::SEMI_BOLD),
            figure,
            figure_muted: figure.with_color(ink.muted),
            small_figure,
            small_figure_muted: small_figure.with_color(ink.muted),
        }
    }
}
