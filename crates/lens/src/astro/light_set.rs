//! [`LightSet`]: nights of lights, each with the masters it is calibrated by, as a
//! [`CustomValue`].
//!
//! A value joins the nights, as a node's ports are fixed. Refused: ports for a second and a third
//! night, a bound nobody chose; a node that calibrates and hands images on, which holds every light
//! in memory and loses the run's budget.

use std::fmt;
use std::fmt::{Display, Formatter};
use std::iter;

use scenarium::{CustomTypeId, CustomValue, DataType, DynamicValue, RamCounter};

use crate::astro::masters::Masters;

pub(crate) const LIGHT_SET_TYPE_ID: CustomTypeId =
    CustomTypeId::literal("cb6045a6-4af0-439a-a879-775361f733bb");

pub(crate) const LIGHT_SET_DATA_TYPE: DataType = DataType::Custom(LIGHT_SET_TYPE_ID);

/// Lights calibrated by one bundle of masters.
#[derive(Debug, Clone)]
pub(crate) struct Night {
    pub paths: Vec<String>,
    /// A [`Masters`], shared with the node that made it, or unbound for no calibration.
    masters: DynamicValue,
}

impl Night {
    /// The night of a node's lights and masters inputs, the first taken.
    pub(crate) fn of_inputs(lights: DynamicValue, masters: &DynamicValue) -> Self {
        Self {
            paths: lights
                .into_fs_paths()
                .unwrap_or_else(|other| other.required_fs_paths().to_vec()),
            masters: masters.clone(),
        }
    }

    pub(crate) fn masters(&self) -> Option<&Masters> {
        self.masters.as_custom::<Masters>()
    }
}

/// Nights of lights, stacked in their order.
#[derive(Debug, Clone)]
pub(crate) struct LightSet {
    pub nights: Vec<Night>,
}

impl LightSet {
    /// `night`, then the nights of `others`, a light set or unbound.
    pub(crate) fn joined(night: Night, others: &DynamicValue) -> Self {
        let others = others.as_custom::<Self>();
        Self {
            nights: iter::once(night)
                .chain(
                    others
                        .into_iter()
                        .flat_map(|set| set.nights.iter().cloned()),
                )
                .collect(),
        }
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = &String> {
        self.nights.iter().flat_map(|night| &night.paths)
    }
}

impl CustomValue for LightSet {
    fn custom_type_id(&self) -> CustomTypeId {
        LIGHT_SET_TYPE_ID
    }

    /// Its masters', which it keeps alive after the node that made them lets them go.
    fn count_ram(&self, ram: &mut RamCounter) {
        for night in &self.nights {
            night.masters.count_ram(ram);
        }
    }
}

impl Display for LightSet {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let count = self.paths().count();
        write!(f, "lights: {count}, nights: {}", self.nights.len())
    }
}

#[cfg(test)]
mod tests {
    use scenarium::{ConstValue, DynamicValue, RamCounter};

    use crate::astro::light_set::{LightSet, Night};
    use crate::astro::masters::Masters;
    use crate::astro::masters::test_internals::dark_bundle;

    /// The dark of 4 × 4 `f32`s, 64 bytes, and its map's mask, 4 rows padded to 128 bits, 64: 128
    /// bytes a bundle. A set of two nights one bundle calibrates holds it once, joined to a night
    /// of another both, and the bundles and the two sets counted together hold no more.
    #[test]
    fn nights_count_the_masters_they_share_once() {
        let masters = || DynamicValue::from_custom(Masters::from(dark_bundle()));
        let joined = |masters: &DynamicValue, others: &DynamicValue| {
            let lights = ConstValue::FsPaths(vec!["light.fits".to_owned()]).into();
            DynamicValue::from_custom(LightSet::joined(Night::of_inputs(lights, masters), others))
        };
        let held = |values: &[&DynamicValue]| {
            let mut ram = RamCounter::default();
            for value in values {
                value.count_ram(&mut ram);
            }
            ram.usage()
        };
        let (first, second) = (masters(), masters());
        let two = joined(&first, &joined(&first, &DynamicValue::Unbound));
        let three = joined(&second, &two);
        assert_eq!(held(&[&first]), 128);
        assert_eq!(held(&[&two]), 128);
        assert_eq!(held(&[&three]), 256);
        assert_eq!(held(&[&first, &second, &two, &three]), 256);
    }
}
