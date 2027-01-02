//! Filesystem, random, image and astronomy nodes for `scenarium`. `config_node` maps
//! `common::Introspect` fields to builder ports.

#![forbid(unsafe_code)]

mod astro;
mod blocking;
mod choice;
mod config_node;
mod fs_watch;
#[cfg(test)]
mod func_outputs;
mod image;
mod inputs;
mod node_listing;
mod random;
#[cfg(test)]
mod test_internals;

// Published surface: only what darkroom consumes.
pub use astro::nodes::astro_library;
pub use astro::nodes::ml_model::{MlModel, MlModelPaths};
pub use choice::Choice;
pub use fs_watch::fs_watch_library;
pub use image::display_stretch::{DisplayStretch, DisplayStretchError};
pub use image::nodes::image_library;
pub use image::{IMAGE_TYPE_ID, Image};
pub use random::random_library;
