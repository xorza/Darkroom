//! Astro [`nodes`] share [`Image`](crate::image::Image) wires with image operations. Frames stay
//! planar until an interleaved operation needs them.

mod config;
mod light_set;
mod masters;
pub(crate) mod nodes;
