//! [`TintScale`]: the strengths of a wash.

use palantir::widget::{Lerp, ThemeSlots};

/// How strongly an ink washes over the ground under it, composited by
/// [`color::wash`](crate::gui::theme::color::wash): three strengths the eye tells apart, so a
/// tinted surface reads at one of them wherever it sits, and the one a ghost's ink keeps.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct TintScale {
    /// A callout's ground: the body ink stays the loudest thing on it.
    pub(crate) faint: f32,
    /// A chip's ground, a focused row, an "on" button: a state the eye should find.
    pub(crate) soft: f32,
    /// An "on" button under the pointer, a step over [`Self::soft`] and, in the muted ink on a
    /// dark card, over the hover lift.
    pub(crate) strong: f32,
    /// What a ghost's ink keeps over its ground: it reads as kept, under what is live.
    pub(crate) ghost: f32,
}

impl TintScale {
    pub(super) const DEFAULT: Self = Self {
        faint: 0.10,
        soft: 0.14,
        strong: 0.34,
        ghost: 0.55,
    };
}
