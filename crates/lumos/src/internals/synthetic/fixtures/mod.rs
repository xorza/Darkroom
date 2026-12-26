//! Forward-model field fixtures for benchmarks and integration tests.
//!
//! Star fields rendered through a realistic [`Camera`] into a [`SimFrame`]: benches take
//! `frame.image`, tests grade against `frame.truth`.

use crate::internals::synthetic::camera::Camera;
use crate::internals::synthetic::observe::{Observation, SimFrame, render};
use crate::internals::synthetic::scene::{BgField, Scatter, Scene, StarPlacement};
use common::USize2;

/// The total-flux range of [`star_field`]'s stars, log-uniform: bright, and clear of saturation on
/// the 0.1 sky at the 4-px FWHM.
pub(crate) const STAR_FIELD_FLUX: (f32, f32) = (5.0, 14.0);

/// [`star_field`]'s flat sky.
pub(crate) const STAR_FIELD_SKY: f32 = 0.1;

/// How far [`star_field`] keeps its stars from the frame's edge, in pixels.
pub(crate) const STAR_FIELD_MARGIN: f64 = 16.0;

/// [`star_field`]'s PSF FWHM, in pixels.
pub(crate) const STAR_FIELD_FWHM: f32 = 4.0;

/// A uniform-random field of `star_count` bright, cleanly-detected stars over a modest sky.
pub(crate) fn star_field(size: USize2, star_count: usize, seed: u64) -> SimFrame {
    let scene = Scene::scatter(
        size,
        Scatter {
            count: star_count,
            flux: STAR_FIELD_FLUX,
            placement: StarPlacement::Uniform {
                margin: STAR_FIELD_MARGIN,
            },
            seed,
        },
        BgField::Uniform {
            level: STAR_FIELD_SKY,
        },
    );
    render(
        &scene,
        &Camera::realistic(STAR_FIELD_FWHM),
        &Observation::reference(seed),
    )
}

/// A crowded central cluster of `star_count` heavily blended stars over a dark sky.
pub(crate) fn cluster_field(size: USize2, star_count: usize, seed: u64) -> SimFrame {
    let scene = Scene::scatter(
        size,
        Scatter {
            count: star_count,
            flux: (5.0, 20.0),
            placement: StarPlacement::Cluster,
            seed,
        },
        BgField::Uniform { level: 0.05 },
    );
    render(
        &scene,
        &Camera::realistic(3.5),
        &Observation::reference(seed),
    )
}

#[cfg(test)]
mod tests;
