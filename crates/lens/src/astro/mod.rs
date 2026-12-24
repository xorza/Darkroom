//! Astro [`nodes`] share [`Image`](crate::image::Image) wires with image operations. Frames stay
//! planar until an interleaved operation needs them.

mod config;
pub(crate) mod light_set;
pub(crate) mod masters;
pub(crate) mod nodes;
