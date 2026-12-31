//! [`StatusColors`]: the run-status inks a node header reports with.

use palantir::RgbaF32;
use palantir::widget::{Lerp, ThemeSlots};

use crate::gui::theme::palette::Palette;

/// Semantic feedback colors shared across surfaces.
#[derive(Clone, Debug, PartialEq, Lerp, ThemeSlots)]
pub(crate) struct StatusColors {
    /// It worked / it ran.
    pub(crate) success: RgbaF32,
    /// It was reused from cache.
    pub(crate) info: RgbaF32,
    /// It is happening right now.
    pub(crate) busy: RgbaF32,
    /// It is incomplete but not broken.
    pub(crate) warning: RgbaF32,
    /// It failed.
    pub(crate) error: RgbaF32,
}

impl StatusColors {
    pub(super) const fn from_palette(p: &Palette) -> Self {
        Self {
            success: p.status_success,
            info: p.status_info,
            busy: p.status_busy,
            warning: p.status_warning,
            error: p.status_error,
        }
    }
}
