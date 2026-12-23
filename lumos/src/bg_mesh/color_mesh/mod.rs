//! [`ColorMesh`]: the local sky and noise of each color of a mosaic, between tile centres.

use arrayvec::ArrayVec;
use common::Buffer2;

use crate::bg_mesh::mesh_workspace::{
    DEFAULT_SIGMA_CLIP_MAX_ITERATIONS, MedianFilter, MeshParams, MeshWorkspace,
};
use crate::bg_mesh::tile_stats::{ColorSites, TileStats};
use crate::image::cfa::cfa_type::CfaType;
use crate::image::masked_plane::MaskedPlane;
use glam::USizeVec2;

/// A tile mesh per color of a mosaic, one for a mono plane, read bilinearly between the tile
/// centres.
///
/// Bilinear rather than the bicubic [`MeshSurface`](crate::bg_mesh::mesh_surface::MeshSurface)
/// star detection reads: its readers take one pixel at a time in no row order, where the spline
/// solves a whole row of tiles for each, and a k-σ cut needs no continuous slope.
///
/// Each color's tiles measure that color's photosites alone, so colors at different levels each
/// get their own sky and noise. The 3×3 median over the tiles keeps a tile spoiled by hot pixels
/// or a bright object from reaching its neighbours.
#[derive(Debug)]
pub(crate) struct ColorMesh {
    colors: ArrayVec<Buffer2<TileStats>, 3>,
    x: Vec<Span>,
    y: Vec<Span>,
}

/// The background at one pixel of one color: the sky, and the noise about the tiles' planes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LocalBg {
    pub(crate) sky: f32,
    pub(crate) noise: f32,
}

/// Where one coordinate falls between two tile centres.
#[derive(Debug, Clone, Copy)]
struct Span {
    lower: usize,
    upper: usize,
    fraction: f32,
}

impl ColorMesh {
    /// The meshes of `plane` in tiles of `tile_size`, no tile's noise under `noise_floor`
    /// ([`MeshParams::noise_floor`]).
    pub(crate) fn measure(
        plane: MaskedPlane<'_>,
        cfa: &CfaType,
        tile_size: usize,
        noise_floor: f32,
    ) -> Self {
        let MaskedPlane {
            pixels,
            mask: excluded,
        } = plane;
        let workspace = &mut MeshWorkspace::default();
        let params = MeshParams {
            tile_size,
            sigma_clip_max_iterations: DEFAULT_SIGMA_CLIP_MAX_ITERATIONS,
            median_filter: MedianFilter::Apply,
            noise_floor,
        };
        let mut colors = ArrayVec::new();
        let mut x = Vec::new();
        let mut y = Vec::new();
        for color in 0..cfa.color_count() {
            let mosaic = cfa.mosaic().map(|mosaic| ColorSites { mosaic, color });
            let grid = workspace.measure(pixels, excluded, mosaic, params);
            colors.push(grid.stats.clone());
            if x.is_empty() {
                x = spans(pixels.width(), &grid.centers_x);
                y = spans(pixels.height(), &grid.centers_y);
            }
        }
        Self { colors, x, y }
    }

    /// No more than the noise [`Self::at`] gives any pixel of `color` in row `y`: linear between
    /// the tile centres and past the outer ones, it is least at a centre or at an end of the row.
    pub(crate) fn noise_floor(&self, color: usize, y: usize) -> f32 {
        let tiles = &self.colors[color];
        let row = self.y[y];
        let noise = |tx: usize| {
            let (upper, lower) = (tiles[(tx, row.lower)].noise, tiles[(tx, row.upper)].noise);
            upper + row.fraction * (lower - upper)
        };
        let ends = [self.x.first(), self.x.last()].into_iter().flatten();
        let at_ends = ends.map(|x| noise(x.lower) + x.fraction * (noise(x.upper) - noise(x.lower)));
        let (least, greatest) = (0..tiles.width())
            .map(noise)
            .chain(at_ends)
            .fold((f32::INFINITY, 0.0f32), |(least, greatest), noise| {
                (least.min(noise), greatest.max(noise))
            });
        // What the roundings of two interpolations in another order can differ by.
        (least - 8.0 * f32::EPSILON * greatest).max(0.0)
    }

    /// The sky and noise of `color` at `pos`, bilinear between the four nearest tile centres and
    /// continued linearly past the outer ones.
    pub(crate) fn at(&self, color: usize, pos: USizeVec2) -> LocalBg {
        let tiles = &self.colors[color];
        let x = self.x[pos.x];
        let y = self.y[pos.y];
        let corner = |tx: usize, ty: usize| tiles[(tx, ty)];
        let lerp = |a: f32, b: f32, t: f32| a + t * (b - a);
        let mix = |get: fn(TileStats) -> f32| {
            let top = lerp(
                get(corner(x.lower, y.lower)),
                get(corner(x.upper, y.lower)),
                x.fraction,
            );
            let bottom = lerp(
                get(corner(x.lower, y.upper)),
                get(corner(x.upper, y.upper)),
                x.fraction,
            );
            lerp(top, bottom, y.fraction)
        };
        LocalBg {
            sky: mix(|tile| tile.sky),
            // The linear continuation can carry σ below zero past a steep edge, which no noise is.
            noise: mix(|tile| tile.noise).max(0.0),
        }
    }
}

/// For every coordinate of an axis of `length`, the tile centres it falls between.
fn spans(length: usize, centres: &[f32]) -> Vec<Span> {
    if centres.len() == 1 {
        return vec![
            Span {
                lower: 0,
                upper: 0,
                fraction: 0.0,
            };
            length
        ];
    }
    (0..length)
        .map(|pos| {
            let pos = pos as f32;
            let upper = centres
                .partition_point(|&centre| centre <= pos)
                .clamp(1, centres.len() - 1);
            let lower = upper - 1;
            Span {
                lower,
                upper,
                fraction: (pos - centres[lower]) / (centres[upper] - centres[lower]),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
