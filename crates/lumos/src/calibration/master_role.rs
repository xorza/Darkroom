//! The four master frames a calibration bundle can carry.

use std::fmt;
use std::fmt::{Display, Formatter};

use crate::combine::stack_config::StackConfig;
use crate::image::metadata::calibration_state::CalibrationState;

/// One of the four master frames a bundle can carry.
///
/// Split from
/// [`CalibrationComponent`](crate::calibration::calibration_component::CalibrationComponent) so
/// that everything indexed by role is total: the defect map is a component of a bundle but not a
/// master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MasterRole {
    Dark,
    Flat,
    Bias,
    /// Master dark frame taken at the flat exposure time.
    FlatDark,
}

impl MasterRole {
    /// The four roles, in bundle order. Adding a fifth is a compile error in
    /// [`CalibrationSet`](crate::calibration::calibration_set::CalibrationSet).
    pub const ALL: [Self; 4] = [Self::Dark, Self::Flat, Self::Bias, Self::FlatDark];

    /// The role's `EXTNAME` in a saved bundle, which writer and reader share.
    pub(crate) const fn extname(self) -> &'static str {
        match self {
            Self::Dark => "MASTER_DARK",
            Self::Flat => "MASTER_FLAT",
            Self::Bias => "MASTER_BIAS",
            Self::FlatDark => "MASTER_FLAT_DARK",
        }
    }

    /// The parts a frame of this role records: the bias alone for a bias frame, the bias and the
    /// dark signal for a dark or a flat-dark, and the flat's response beside both for a flat. A
    /// master removes from the frame it is taken from what of this it still holds.
    pub(crate) const fn signal(self) -> CalibrationState {
        match self {
            Self::Bias => CalibrationState::BIAS,
            Self::Dark | Self::FlatDark => CalibrationState::ADDITIVE,
            Self::Flat => CalibrationState::ADDITIVE.union(CalibrationState::FLAT),
        }
    }

    /// Whether a master of this role is dark signal of one exposure and temperature: a dark or a
    /// flat-dark.
    pub(super) const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::FlatDark)
    }

    /// What a master of this role may have lost before it serves the set: a bias nothing; a dark
    /// or flat-dark its bias, leaving the dark signal alone; a flat both additive parts, never its
    /// own response.
    pub(super) const fn may_have_lost(self) -> CalibrationState {
        match self {
            Self::Bias => CalibrationState::NONE,
            Self::Dark | Self::FlatDark => CalibrationState::BIAS,
            Self::Flat => CalibrationState::ADDITIVE,
        }
    }

    /// Whether this role is stored already prepared (bias/flat-dark subtracted, per-color
    /// normalized and clamped). Only the flat is.
    pub(crate) const fn prepared(self) -> bool {
        matches!(self, Self::Flat)
    }

    /// The preset this role's frames stack under, the one role → preset table. Darks, biases and
    /// flat-darks are a Winsorized mean at any frame count; flats a σ-clipped mean that falls back
    /// to the median below 8 frames. Each preset carries its own small-frame fallback
    /// (`Combine::small_n`).
    pub const fn stack_config(self) -> StackConfig {
        match self {
            Self::Dark | Self::FlatDark | Self::Bias => StackConfig::bias_or_dark(),
            Self::Flat => StackConfig::flat(),
        }
    }
}

impl Display for MasterRole {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dark => "dark",
            Self::Flat => "flat",
            Self::Bias => "bias",
            Self::FlatDark => "flat-dark",
        })
    }
}
