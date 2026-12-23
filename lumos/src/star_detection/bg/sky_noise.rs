//! [`SkyNoise`]: what detection keeps of the sky once it is subtracted.

use crate::bg_mesh::BgMesh;
use crate::bg_mesh::mesh_spline::MeshSpline;
use crate::bg_mesh::mesh_surface::MeshSurface;
use crate::bg_mesh::tile_stats::{TileComponent, TileStats};
use crate::image::masked_plane::MaskedPlane;
use crate::math::statistics;
use crate::scratch_pool::{Pooled, ScratchPool};
use crate::star_detection::bg::workspace::BgWorkspace;
use crate::star_detection::star_detection_config::bg_config::BgConfig;

/// A per-pixel σ is floored at this fraction of the frame's typical tile σ: far enough below the
/// real noise never to bind on a healthy estimate, far enough above zero that a degenerate tile
/// cannot collapse the threshold onto the sky.
const NOISE_FLOOR_FRACTION: f32 = 1e-4;

/// The sky's noise per pixel, read a row or a pixel at a time, and its floor: all the stages after
/// the sky's removal need of it. They read the residual `pixels − bg` and never see the sky level.
#[derive(Debug)]
pub(crate) struct SkyNoise {
    pub(crate) noise: Pooled<MeshSurface>,
    /// The frame's median σ, 0 where no tile of it spreads.
    pub(crate) median: f32,
    /// The floor every threshold built from [`Self::noise`] applies to it ([`FrameSigma`]).
    pub(crate) floor: f32,
}

impl SkyNoise {
    /// The noise of `plane` alone, for a plane whose sky is already out, leaving out the pixels its
    /// mask sets. Only the σ spline runs.
    pub(crate) fn measure(
        plane: MaskedPlane<'_>,
        config: &BgConfig,
        surfaces: &ScratchPool<MeshSurface>,
        workspace: &mut BgWorkspace,
    ) -> Self {
        let MaskedPlane { pixels, mask } = plane;
        let mesh = workspace
            .mesh
            .measure(pixels, mask, None, config.mesh_params());
        Self::of_mesh(
            mesh,
            surfaces,
            MeshReaders {
                spline: &mut workspace.spline,
                values: &mut workspace.values,
            },
        )
    }

    pub(super) fn of_mesh(
        mesh: &BgMesh,
        surfaces: &ScratchPool<MeshSurface>,
        readers: MeshReaders<'_>,
    ) -> Self {
        let MeshReaders { spline, values } = readers;
        let FrameSigma { median, floor } = FrameSigma::of(mesh, values);
        let mut noise = surfaces.acquire();
        spline.solve(mesh, TileComponent::Sigma, &mut noise);
        Self {
            noise,
            median,
            floor,
        }
    }
}

/// What reads a measured mesh out to a frame: its spline, and the noise floor's median buffer.
#[derive(Debug)]
pub(super) struct MeshReaders<'a> {
    pub(super) spline: &'a mut MeshSpline,
    pub(super) values: &'a mut Vec<f32>,
}

/// The per-pixel σ floor for a frame whose typical noise is `scale`. Shared so the estimator and
/// the tests' synthetic uniform maps state the fraction alike.
pub(crate) fn noise_floor_for(scale: f32) -> f32 {
    (scale * NOISE_FLOOR_FRACTION).max(f32::MIN_POSITIVE)
}

/// A frame's median σ, 0 where no tile of it spreads, and its own floor for a per-pixel estimate.
///
/// The spline can carry σ to zero wherever a tile came out flat, which would collapse
/// `bg + σ·noise` onto `bg` and match every pixel above the sky. A fixed constant cannot guard
/// that: the decoder's span sets the magnitude, and a 32-bit integer FITS has its whole noise range
/// near `1e-8`. A fraction of the frame's own median tile σ scales with whatever it is handed.
///
/// With no tile of measurable spread (a synthetic or wholly saturated frame) the sky level stands
/// in: the interpolated background does not reproduce a constant sky exactly, and without a margin
/// above that jitter the whole frame labels as one component.
#[derive(Debug, Clone, Copy)]
struct FrameSigma {
    median: f32,
    floor: f32,
}

impl FrameSigma {
    fn of(grid: &BgMesh, values: &mut Vec<f32>) -> Self {
        let mut median = |of: fn(&TileStats) -> f32| {
            values.clear();
            values.extend(
                grid.stats
                    .pixels()
                    .iter()
                    .map(of)
                    .filter(|value| value.is_finite() && *value > 0.0),
            );
            if values.is_empty() {
                0.0
            } else {
                statistics::median_mut(values)
            }
        };
        let sigma = median(|tile| tile.sigma);
        let scale = if sigma > 0.0 {
            sigma
        } else {
            median(|tile| tile.sky.abs())
        };
        Self {
            median: sigma,
            floor: noise_floor_for(scale),
        }
    }
}
