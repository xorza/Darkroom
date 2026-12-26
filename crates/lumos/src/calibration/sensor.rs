//! [`Sensor`]: the pattern, row order and extent a frame, a master or a defect map is of.

use crate::calibration::calibration_component::CalibrationComponent;
use crate::calibration::defect_map::DefectMap;
use crate::calibration::error::CalibrationError;
use crate::calibration::master_role::MasterRole;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::metadata::image_provenance::RowOrder;
use common::USize2;

/// The sensor a component is of: its CFA pattern and the order its rows are stored in, where it
/// states them, and extent.
///
/// A defect map states no pattern, and neither does a bias or a dark whose files name none: it is
/// subtracted by position alone, and a program that drops `BAYERPAT` from a color camera's darks
/// leaves them looking mono, as they hold no color. A flat is divided by color, so its pattern
/// counts whoever named it, and so does a light's.
///
/// Rows are never reordered, so a master stored from the other end than a light lies upside down
/// against it. A source that states no order cannot be told either way, and is compared with none.
///
/// Masters combine pixel for pixel by flat index, so every component that meets another must be of
/// one sensor. Masters come from user-chosen files, so another sensor is bad input to refuse,
/// naming its role, not an invariant to assert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sensor {
    cfa_type: Option<CfaType>,
    row_order: Option<RowOrder>,
    size: USize2,
}

impl Sensor {
    /// The sensor of a frame to calibrate.
    pub(crate) fn of(image: &CfaImage) -> Self {
        Self {
            cfa_type: Some(image.cfa_type()),
            row_order: image.metadata.derived.row_order(),
            size: image.size(),
        }
    }

    pub(crate) fn of_master(role: MasterRole, master: &CfaImage) -> Self {
        let patternless = role != MasterRole::Flat && master.metadata.derived.pattern_inferred();
        Self {
            cfa_type: (!patternless).then(|| master.cfa_type()),
            row_order: master.metadata.derived.row_order(),
            size: master.size(),
        }
    }

    /// The pattern its photosites are told apart by: the one stated, else mono.
    pub(crate) fn pattern(self) -> CfaType {
        self.cfa_type.unwrap_or(CfaType::Mono)
    }

    pub(super) const fn of_defects(map: &DefectMap) -> Self {
        Self {
            cfa_type: None,
            row_order: None,
            size: map.size(),
        }
    }

    pub(crate) const fn size(self) -> USize2 {
        self.size
    }

    /// The sensor every one of `components` is of, its pattern and row order the first ones stated,
    /// or `None` when there are none. Each is refused as [`Self::admit`] refuses it.
    pub(crate) fn shared(
        components: impl IntoIterator<Item = (CalibrationComponent, Self)>,
    ) -> Result<Option<Self>, CalibrationError> {
        let mut shared: Option<Self> = None;
        for (component, sensor) in components {
            shared = Some(match shared {
                None => sensor,
                Some(shared) => {
                    shared.admit([(component, sensor)])?;
                    Self {
                        cfa_type: shared.cfa_type.or(sensor.cfa_type),
                        row_order: shared.row_order.or(sensor.row_order),
                        ..shared
                    }
                }
            });
        }
        Ok(shared)
    }

    /// Refuse the first of `components` that is not of this sensor: of another row order, then of
    /// another pattern, where it states one, then of another extent.
    pub(crate) fn admit(
        self,
        components: impl IntoIterator<Item = (CalibrationComponent, Self)>,
    ) -> Result<(), CalibrationError> {
        for (component, sensor) in components {
            if let (Some(expected), Some(master)) = (self.row_order, sensor.row_order)
                && master != expected
            {
                let CalibrationComponent::Master(component) = component else {
                    unreachable!("a defect map states no row order")
                };
                return Err(CalibrationError::RowOrderMismatch {
                    component,
                    expected,
                    master,
                });
            }
            if let (Some(expected), Some(master)) = (self.cfa_type, sensor.cfa_type)
                && master != expected
            {
                let CalibrationComponent::Master(component) = component else {
                    unreachable!("a defect map states no pattern")
                };
                return Err(CalibrationError::CfaPatternMismatch {
                    component,
                    expected,
                    master,
                });
            }
            if sensor.size != self.size {
                return Err(CalibrationError::SizeMismatch {
                    component,
                    expected: self.size,
                    master: sensor.size,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::calibration::calibration_component::CalibrationComponent;
    use crate::calibration::defect_map::DefectMap;
    use crate::calibration::error::CalibrationError;
    use crate::calibration::master_role::MasterRole;
    use crate::calibration::sensor::Sensor;
    use crate::image::cfa::bayer_pattern::BayerPattern;
    use crate::image::cfa::cfa_type::CfaType;
    use crate::image::cfa::mosaic::Mosaic;
    use crate::internals::cfa::constant_cfa;
    use common::USize2;

    /// The first component sets the sensor; each other is refused on its pattern before its extent.
    /// A defect map states no pattern, so only its extent is compared. No components give `None`.
    #[test]
    fn the_first_component_sets_the_sensor_the_rest_are_refused_against() {
        let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
        let bias = constant_cfa(USize2::new(2, 2), 0.1, rggb);
        let dark = constant_cfa(USize2::new(4, 2), 0.1, CfaType::Mono);
        let master = |role: MasterRole, image| {
            (
                CalibrationComponent::Master(role),
                Sensor::of_master(role, image),
            )
        };
        assert_eq!(
            Sensor::shared([
                master(MasterRole::Bias, &bias),
                master(MasterRole::Dark, &dark)
            ]),
            Err(CalibrationError::CfaPatternMismatch {
                component: MasterRole::Dark,
                expected: rggb,
                master: CfaType::Mono,
            })
        );
        let defects = DefectMap::new(USize2::new(2, 4));
        assert_eq!(
            Sensor::shared([
                master(MasterRole::Bias, &bias),
                (CalibrationComponent::Defects, Sensor::of_defects(&defects)),
            ]),
            Err(CalibrationError::SizeMismatch {
                component: CalibrationComponent::Defects,
                expected: USize2::new(2, 2),
                master: USize2::new(2, 4),
            })
        );
        let same = DefectMap::new(USize2::new(2, 2));
        assert_eq!(
            Sensor::shared([
                master(MasterRole::Bias, &bias),
                (CalibrationComponent::Defects, Sensor::of_defects(&same)),
            ]),
            Ok(Some(Sensor::of(&bias)))
        );
        assert_eq!(Sensor::shared([]), Ok(None));
    }

    /// A bias or a dark of files that name no pattern states none, so it takes the pattern of
    /// whichever component states one, before it or after it, and a frame of any pattern; one that
    /// states mono, and a flat whoever named its pattern, hold a mosaic off.
    #[test]
    fn an_additive_master_of_files_that_name_no_pattern_takes_any() {
        let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
        let size = USize2::new(2, 2);
        let mosaic = constant_cfa(size, 0.1, rggb);
        let stated = constant_cfa(size, 0.1, CfaType::Mono);
        let mut inferred = stated.clone();
        inferred.metadata.derived.mark_pattern_inferred();
        let mismatch = |component, expected, master| {
            Err(CalibrationError::CfaPatternMismatch {
                component,
                expected,
                master,
            })
        };
        for role in [MasterRole::Bias, MasterRole::Dark, MasterRole::FlatDark] {
            let taken = (role.into(), Sensor::of_master(role, &inferred));
            let flat = (
                MasterRole::Flat.into(),
                Sensor::of_master(MasterRole::Flat, &mosaic),
            );
            for components in [[taken, flat], [flat, taken]] {
                assert_eq!(
                    Sensor::shared(components),
                    Ok(Some(Sensor::of(&mosaic))),
                    "{role}"
                );
            }
            assert_eq!(Sensor::of(&mosaic).admit([taken]), Ok(()), "{role}");
            assert_eq!(
                Sensor::of(&mosaic).admit([(role.into(), Sensor::of_master(role, &stated))]),
                mismatch(role, rggb, CfaType::Mono),
                "{role}"
            );
        }
        let flat = MasterRole::Flat;
        assert_eq!(
            Sensor::of(&mosaic).admit([(flat.into(), Sensor::of_master(flat, &inferred))]),
            mismatch(flat, rggb, CfaType::Mono)
        );
        assert_eq!(
            Sensor::of(&inferred).admit([(flat.into(), Sensor::of_master(flat, &mosaic))]),
            mismatch(flat, CfaType::Mono, rggb)
        );
    }
}
