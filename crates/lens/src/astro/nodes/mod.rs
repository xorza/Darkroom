//! Assembly for the `lumos`-backed Astro node library.

mod calibration;
mod io;
mod ml;
pub(crate) mod ml_model;
mod processing;
mod runtime;
mod stacking;

use lumos::{Framing, OnnxRuntime};
use scenarium::{CustomType, LibraryBuilder};

use crate::astro::config;
use crate::astro::config::sensor::SensorChoice;
use crate::astro::light_set::LIGHT_SET_TYPE_ID;
use crate::astro::masters::MASTERS_TYPE_ID;
use crate::astro::nodes::ml_model::MlModelPaths;
use crate::choice::Choice;

/// The Astro nodes, the ML ones defaulting to `model_paths` and loading their models into `onnx`.
pub fn astro_library(model_paths: &MlModelPaths, onnx: &OnnxRuntime) -> LibraryBuilder {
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
    ml::register(&mut library, model_paths, onnx);
    library
}

#[cfg(test)]
mod tests;
