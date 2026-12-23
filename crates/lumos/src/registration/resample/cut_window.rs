//! [`CutWindow`]: an output pixel's window where [`InteriorWindow`] does not serve it.
//!
//! [`InteriorWindow`]: crate::registration::resample::interior_window::InteriorWindow

use simd::Isa;

use crate::image::flags::quality_flags::QualityFlags;
use crate::registration::resample::filled_window::FilledWindow;
use crate::registration::resample::flagged_sources::{FlaggedSources, Validity};
use crate::registration::resample::source_image::SourcePlane;
use crate::registration::resample::source_pos::SourceAt;
use crate::registration::resample::tap_window::{TapWindow, WindowWeights};
use crate::registration::resample::warp_kernel::{TapAxis, WarpKernel};

/// What a [`CutWindow`] is built in, kept from pixel to pixel.
#[derive(Debug, Default)]
pub(crate) struct WindowScratch {
    x: TapAxis,
    y: TapAxis,
    filled: FilledWindow,
}

/// A window the source edge cuts, a flagged pixel lies under, or more than a vector wide.
#[derive(Debug)]
pub(super) enum CutWindow<'w> {
    /// Every in-bounds tap holds data.
    Measured(TapWindow<'w>),
    /// Some tap does not.
    Filled(&'w FilledWindow),
}

impl<'w> CutWindow<'w> {
    /// The window of `kernel` at `at`, its excluded taps filled where `validity` is given; `None`
    /// when no tap lands in the source.
    #[inline(always)]
    pub(super) fn new<S: Isa>(
        isa: S,
        kernel: &WarpKernel,
        at: SourceAt,
        validity: Option<Validity<'_>>,
        scratch: &'w mut WindowScratch,
    ) -> Option<Self> {
        let WindowScratch { x, y, filled } = scratch;
        kernel.axis(isa, at.pos.x(), x);
        kernel.axis(isa, at.pos.y(), y);
        let window = TapWindow::new(x, y, at.size)?;
        Some(match validity {
            Some(validity) => {
                filled.fill(isa, &window, validity);
                Self::Filled(filled)
            }
            None => Self::Measured(window),
        })
    }

    pub(super) fn weights(&self) -> WindowWeights {
        match self {
            Self::Measured(window) => window.weights(),
            Self::Filled(window) => window.weights(),
        }
    }

    /// The share of the whole kernel's magnitude on source pixels that hold data.
    pub(super) fn coverage(&self) -> f32 {
        match self {
            Self::Measured(window) => window.coverage(),
            Self::Filled(window) => window.coverage(),
        }
    }

    #[inline(always)]
    pub(super) fn total<S: Isa>(&self, isa: S, plane: SourcePlane<'_>) -> f32 {
        match self {
            Self::Measured(window) => window.total(isa, plane),
            Self::Filled(window) => window.total(isa, plane),
        }
    }

    /// The carried flags of every source pixel this window gives nonzero weight. A carried value
    /// can be any amount from the truth (a clipped core can be any amount brighter), so any weight
    /// on it can move the sample by any amount.
    pub(super) fn carried(&self, flagged: &FlaggedSources<'_>) -> QualityFlags {
        match self {
            Self::Measured(window) => window.carried(flagged),
            Self::Filled(window) => window.carried(flagged),
        }
    }
}
