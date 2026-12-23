//! [`LightSet`]: nights of lights, each with the masters it is calibrated by, as a
//! [`CustomValue`].
//!
//! A value joins the nights, as a node's ports are fixed. Refused: ports for a second and a third
//! night, a bound nobody chose; a node that calibrates and hands images on, which holds every light
//! in memory and loses the run's budget.

use std::fmt;
use std::fmt::{Display, Formatter};
use std::iter;

use scenarium::{CustomTypeId, CustomValue, DataType, DynamicValue, RamUsage};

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
    fn ram_bytes(&self) -> RamUsage {
        let masters = self.nights.iter().filter_map(Night::masters);
        masters.fold(RamUsage::default(), |sum, masters| {
            let ram = masters.ram_bytes();
            RamUsage {
                cpu: sum.cpu + ram.cpu,
                gpu: sum.gpu + ram.gpu,
            }
        })
    }
}

impl Display for LightSet {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let count = self.paths().count();
        write!(f, "lights: {count}, nights: {}", self.nights.len())
    }
}
