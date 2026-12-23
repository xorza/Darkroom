//! Assembly for the `lumos`-backed Astro node library.

mod calibration;
mod io;
mod ml;
mod processing;
mod runtime;
mod stacking;

use std::path::PathBuf;

use lumos::Framing;
use scenarium::{CustomType, LibraryBuilder};

use crate::astro::config;
use crate::astro::config::choice::Choice;
use crate::astro::config::sensor::SensorChoice;
use crate::astro::light_set::LIGHT_SET_TYPE_ID;
use crate::astro::masters::MASTERS_TYPE_ID;

/// The ONNX files the ML nodes load, each unset until a person picks one: lumos ships no model,
/// and a bare file name would resolve against a working directory nobody chose. A missing field
/// reads as unset.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MlModelPaths {
    pub denoise: Option<PathBuf>,
    pub star_removal: Option<PathBuf>,
}

pub fn astro_library(model_paths: &MlModelPaths) -> LibraryBuilder {
    let mut library = LibraryBuilder::default();
    library.add_custom_type(MASTERS_TYPE_ID, CustomType::new("Masters"));
    library.add_custom_type(LIGHT_SET_TYPE_ID, CustomType::new("Light Set"));
    config::register_builders(&mut library);
    SensorChoice::register(&mut library);
    Framing::register(&mut library);
    io::register(&mut library);
    calibration::register(&mut library);
    stacking::register(&mut library);
    processing::register(&mut library);
    ml::register(&mut library, model_paths);
    library
}

#[cfg(test)]
mod tests;
