//! Astro [`nodes`] share [`Image`](crate::image::Image) wires with image operations. Frames stay
//! planar until an interleaved operation needs them.

mod config;
mod light_names;
pub(crate) mod light_set;
pub(crate) mod masters;
pub(crate) mod nodes;
