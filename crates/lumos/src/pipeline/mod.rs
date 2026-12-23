//! End-to-end registered stacking: lights detected, registered to a reference, warped and
//! combined, and after that, where a run asks for it, drizzled from their own pixels.
//!
//! Three entries (lights in memory [`AlignStackConfig::align_stack_images`], calibrated lights on
//! disk [`AlignStackConfig::align_stack_paths`], RAW lights calibrated on the way
//! [`AlignStackConfig::calibrate_align_stack_paths`]) run one of two schedules: every light
//! detected before any registers, or, for lights on disk against a named reference whose frame the
//! master takes, each light through all of it in one pass. Either chooses a memory tier
//! ([`StorageTier`](crate::frame_store::storage_tier::StorageTier)) first; an all-RAM run and a
//! memory-bounded one differ in where a [`ParkedImage`](crate::ingest::parked_image::ParkedImage)
//! lives, not in which code executes.
//!
//! [`AlignStackConfig::align_stack_images`]: align_stack_config::AlignStackConfig::align_stack_images
//! [`AlignStackConfig::align_stack_paths`]: align_stack_config::AlignStackConfig::align_stack_paths
//! [`AlignStackConfig::calibrate_align_stack_paths`]: align_stack_config::AlignStackConfig::calibrate_align_stack_paths

pub(crate) mod align_stack_config;
pub(crate) mod align_stack_result;
mod align_stack_run;
mod alignment;
pub(crate) mod anchor;
pub(crate) mod calibrated_lights;
mod detected_light;
pub(crate) mod drop_reason;
pub(crate) mod error;
pub(crate) mod frame_filter;
mod frame_registrar;
pub(crate) mod frame_registration;
pub(crate) mod framing;
mod group_masters;
mod held_reference;
mod light_files;
mod light_shape;
mod light_source;
mod light_worker;
mod master_grid;
mod mosaic_preparation;
mod prepared_light;
pub(crate) mod reference;
mod registered_set;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
