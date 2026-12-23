//! Carry [`lumos::CalibrationMasters`] from master creation to light stacking as a [`CustomValue`].

use std::fmt;
use std::fmt::{Display, Formatter};

use lumos::CalibrationMasters;
use scenarium::{CustomTypeId, CustomValue, DataType, RamCounter, RamUsage};

pub(crate) const MASTERS_TYPE_ID: CustomTypeId =
    CustomTypeId::literal("db1bc978-1d0b-4ffc-9a74-6220eff8908e");

pub(crate) const MASTERS_DATA_TYPE: DataType = DataType::Custom(MASTERS_TYPE_ID);

/// Calibration masters carried through the node graph.
#[derive(Debug)]
pub(crate) struct Masters {
    pub masters: CalibrationMasters,
}

impl CustomValue for Masters {
    fn custom_type_id(&self) -> CustomTypeId {
        MASTERS_TYPE_ID
    }

    fn count_ram(&self, ram: &mut RamCounter) {
        // Calibration frames are CPU-only (lumos has no GPU backend).
        ram.add(RamUsage {
            cpu: self.masters.ram_bytes(),
            gpu: 0,
        });
    }
}

impl Display for Masters {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut components = self.masters.components().peekable();
        if components.peek().is_none() {
            return f.write_str("no masters");
        }

        f.write_str("masters: ")?;
        for (idx, component) in components.enumerate() {
            if idx > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{component}")?;
        }
        if let Some(defects) = self.masters.defect_summary() {
            write!(f, "; {defects}")?;
        }
        Ok(())
    }
}

impl From<CalibrationMasters> for Masters {
    fn from(masters: CalibrationMasters) -> Self {
        Self { masters }
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use common::{Buffer2, CancelToken};
    use lumos::{
        CalibrationMasters, CalibrationSet, CfaImage, CfaType, ImageMetadata, SigmaThreshold,
    };

    /// A bundle of one dark master and the defect map built from it.
    pub(crate) fn dark_bundle() -> CalibrationMasters {
        CalibrationMasters::from_images(
            CalibrationSet {
                dark: Some(CfaImage::from_plane(
                    Buffer2::new_filled((4, 4), 0.1),
                    CfaType::Mono,
                    ImageMetadata::default(),
                )),
                ..CalibrationSet::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use lumos::CalibrationMasters;

    use crate::astro::masters::Masters;
    use crate::astro::masters::internals::dark_bundle;

    #[test]
    fn display_empty_bundle() {
        assert_eq!(
            Masters::from(CalibrationMasters::default()).to_string(),
            "no masters"
        );
    }

    #[test]
    fn display_lists_present_masters() {
        assert_eq!(
            Masters::from(dark_bundle()).to_string(),
            "masters: dark, defects; 0 defective pixels, 0.000%"
        );
    }
}
