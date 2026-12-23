//! [`DropReason`]: why a light is not in the stack.

use std::fmt;
use std::fmt::{Display, Formatter};

use crate::registration::error::RegistrationError;

/// Why a light was left out of a registered stack.
#[derive(Debug, Clone, thiserror::Error)]
pub enum DropReason {
    /// Registration refused it.
    #[error(transparent)]
    Unregistered(#[from] RegistrationError),
    /// The run's [`FrameFilter`](crate::FrameFilter) judged it worse than the others.
    #[error("{measure} of {value:.2}, over the limit of {limit:.2} the other lights set")]
    Filtered {
        measure: FilterMeasure,
        value: f32,
        limit: f32,
    },
}

/// What a [`FrameFilter`](crate::FrameFilter) judges a light by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMeasure {
    /// Its stars' median FWHM in pixels, raised by up to three times as it has fewer stars than the
    /// light with the most.
    Score,
    /// Its stars' median eccentricity.
    Eccentricity,
}

impl Display for FilterMeasure {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Score => "a star width, weighed by the star count,",
            Self::Eccentricity => "a star eccentricity",
        })
    }
}
