//! Anything a calibration bundle can carry.

use std::fmt;
use std::fmt::Display;
use std::fmt::Formatter;

use crate::calibration::master_role::MasterRole;

/// Anything a [`CalibrationMasters`](crate::calibration::calibration_masters::CalibrationMasters)
/// bundle can carry: one of the master frames, or the defect map derived from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationComponent {
    Master(MasterRole),
    Defects,
}

impl CalibrationComponent {
    pub(crate) const fn extname(self) -> &'static str {
        match self {
            Self::Master(role) => role.extname(),
            Self::Defects => "DEFECT_MAP",
        }
    }

    /// The component an `EXTNAME` names, or `None` for an extension this format does not define.
    pub(crate) fn from_extname(extname: &str) -> Option<Self> {
        MasterRole::ALL
            .into_iter()
            .map(Self::Master)
            .chain([Self::Defects])
            .find(|component| component.extname() == extname)
    }
}

impl From<MasterRole> for CalibrationComponent {
    fn from(role: MasterRole) -> Self {
        Self::Master(role)
    }
}

impl Display for CalibrationComponent {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Master(role) => role.fmt(f),
            Self::Defects => f.write_str("defects"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::calibration::calibration_component::CalibrationComponent;
    use crate::calibration::master_role::MasterRole;

    #[test]
    fn every_component_round_trips_through_its_extname() {
        // One name table: the writer stamps `extname()` and the reader recognizes the HDU through
        // `from_extname`, so a role that fails to round-trip vanishes from a saved bundle.
        for component in MasterRole::ALL
            .into_iter()
            .map(CalibrationComponent::Master)
            .chain([CalibrationComponent::Defects])
        {
            assert_eq!(
                CalibrationComponent::from_extname(component.extname()),
                Some(component)
            );
        }
        assert_eq!(CalibrationComponent::from_extname("MASTER_LIGHT"), None);
        // Only the flat is stored prepared.
        assert!(MasterRole::Flat.prepared());
        for role in [MasterRole::Dark, MasterRole::Bias, MasterRole::FlatDark] {
            assert!(!role.prepared(), "{role} must not be prepared");
        }
    }
}
