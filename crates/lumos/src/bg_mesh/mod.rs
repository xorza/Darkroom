//! Tiled sky-background mesh estimator (SExtractor/SEP style). A [`BgMesh`] holds one robust sky
//! value and noise per box of a grid, with a 3×3 grid median filter; [`mesh_spline::MeshSpline`]
//! carries a mesh's statistics to every pixel by a C² natural bicubic spline.

pub(crate) mod color_mesh;
pub(crate) mod mesh_axis;
pub(crate) mod mesh_spline;
pub(crate) mod mesh_surface;
pub(crate) mod mesh_workspace;
pub(crate) mod nearest_ring;
pub(crate) mod spline;
pub(crate) mod tile_stats;

use std::mem;
use std::ops::RangeInclusive;

use common::{Buffer2, par};
use rayon::prelude::*;

use crate::bg_mesh::mesh_axis::MeshAxis;
use crate::bg_mesh::nearest_ring::NearestRing;
use crate::bg_mesh::tile_stats::{TileInput, TileScratch, TileStats};
use crate::math::statistics;
use crate::scratch_pool::ScratchPool;
use common::{USize2, USizeRect2};
use glam::USizeVec2;

/// Tile grid with each tile's statistics and centre.
#[derive(Debug)]
pub(crate) struct BgMesh {
    pub(crate) stats: Buffer2<TileStats>,
    /// X-coordinates of tile centres, one per tile column.
    pub(crate) centers_x: Vec<f32>,
    pub(crate) centers_y: Vec<f32>,
    tile_size: usize,
    size: USize2,
    /// Which tiles measured their own statistics; the others were filled from them.
    measured: Vec<bool>,
}

impl BgMesh {
    pub(crate) fn is_measured(&self, tx: usize, ty: usize) -> bool {
        self.measured[ty * self.stats.width() + tx]
    }

    /// The statistics of the tiles that measured their own, row by row.
    pub(crate) fn measured_stats(&self) -> impl Iterator<Item = &TileStats> {
        self.stats
            .pixels()
            .iter()
            .zip(&self.measured)
            .filter_map(|(stats, &measured)| measured.then_some(stats))
    }

    /// A `BgMesh` with preallocated, unfilled buffers.
    ///
    /// `tile_size` is clamped to the image, so a small image yields a coarse, possibly single-tile
    /// grid, which the spline degenerates to a constant fill. Populated only by
    /// [`MeshWorkspace`](mesh_workspace::MeshWorkspace).
    fn new_uninit(size: USize2, tile_size: usize) -> Self {
        debug_assert!(size.pixel_count() > 0, "a mesh needs pixels, not {size}");
        debug_assert!(tile_size > 0, "a mesh needs a tile size");
        let tile_size = clamped_tile_size(size, tile_size);
        let cols = MeshAxis::new(size.width, tile_size);
        let rows = MeshAxis::new(size.height, tile_size);
        let (tiles_x, tiles_y) = (cols.count(), rows.count());
        let n = tiles_x * tiles_y;

        let centers_x = (0..tiles_x).map(|tile| cols.centre(tile)).collect();
        let centers_y = (0..tiles_y).map(|tile| rows.centre(tile)).collect();
        Self {
            stats: Buffer2::new_default((tiles_x, tiles_y)),
            centers_x,
            centers_y,
            tile_size,
            size,
            measured: vec![false; n],
        }
    }

    fn matches_layout(&self, size: USize2, tile_size: usize) -> bool {
        self.size == size && self.tile_size == clamped_tile_size(size, tile_size)
    }

    pub(crate) fn sigma_range(&self) -> RangeInclusive<f32> {
        let stats = self.stats.pixels();
        let low = stats
            .iter()
            .map(|tile| tile.sigma)
            .fold(f32::INFINITY, f32::min);
        let high = stats
            .iter()
            .map(|tile| tile.sigma)
            .fold(f32::NEG_INFINITY, f32::max);
        low..=high
    }

    /// Every tile's statistics, a bad tile's taken from its good neighbours (see
    /// [`Self::fill_bad_tiles`]). When the mask leaves no good tile, every tile is measured
    /// without it.
    fn fill_tile_stats(&mut self, input: &TileInput<'_>, tile_scratch: &ScratchPool<TileScratch>) {
        let tiles_x = self.stats.width();
        let cols = MeshAxis::new(self.size.width, self.tile_size);
        let rows = MeshAxis::new(self.size.height, self.tile_size);
        let tile_at = |idx: usize| {
            let (tx, ty) = (idx % tiles_x, idx / tiles_x);
            USizeRect2::new(
                USizeVec2::new(cols.start(tx), rows.start(ty)),
                USizeVec2::new(cols.end(tx), rows.end(ty)),
            )
        };

        self.measured.resize(self.stats.pixels().len(), false);
        par::iter_mut(self.stats.pixels_mut())
            .zip(par::iter_mut(&mut self.measured))
            .enumerate()
            .for_each(|(idx, (out, measured))| {
                let scratch = &mut tile_scratch.acquire();
                let stats = TileStats::compute(input, tile_at(idx), scratch);
                *measured = stats.is_some();
                *out = stats.unwrap_or_default();
            });
        if self.measured.iter().all(|&measured| measured) {
            return;
        }
        if !self.measured.contains(&true) {
            let unmasked = TileInput {
                mask: None,
                ..*input
            };
            par::iter_mut(self.stats.pixels_mut())
                .enumerate()
                .for_each(|(idx, out)| {
                    let scratch = &mut tile_scratch.acquire();
                    // A test that takes no pixel of a tile leaves nothing to measure.
                    *out = TileStats::compute(&unmasked, tile_at(idx), scratch).unwrap_or_default();
                });
            return;
        }
        self.fill_bad_tiles();
    }

    /// Give each bad tile the median sky, σ and noise of the good tiles on its [`NearestRing`], as
    /// SExtractor fills a bad mesh from its neighbours. Read from the measured tiles only, so a fill
    /// never feeds another.
    fn fill_bad_tiles(&mut self) {
        let measured = &self.measured;
        let stats = self.stats.pixels();
        let nearest = NearestRing::new(self.stats.size(), measured);
        let fills: Vec<(usize, TileStats)> = par::into_iter(0..measured.len())
            .filter(|&idx| !measured[idx])
            .map(|idx| {
                let ring = nearest.tiles(idx);
                let median = |get: fn(&TileStats) -> f32| {
                    let mut values: Vec<f32> = ring.iter().map(|&tile| get(&stats[tile])).collect();
                    statistics::median_mut(&mut values)
                };
                let filled = TileStats {
                    sky: median(|stats| stats.sky),
                    sigma: median(|stats| stats.sigma),
                    noise: median(|stats| stats.noise),
                };
                (idx, filled)
            })
            .collect();
        for (idx, filled) in fills {
            self.stats.pixels_mut()[idx] = filled;
        }
    }

    /// The 3×3 median of every tile, to reject tiles a bright object spoiled.
    ///
    /// Past the grid's edge the window reads the grid point-reflected through the nearest edge
    /// tile, `2·v(edge) − v(mirror)`, the linear continuation of the sky. SExtractor's window cut
    /// at the edge is lopsided and pulls every edge tile half a tile inward on a gradient; the
    /// reflected one is symmetric, so on a plane its median is the centre exactly, corners too. One
    /// spoiled edge tile still loses the vote: at a corner it and its reflections make 4 of 9.
    fn apply_median_filter(&mut self, scratch: &mut Buffer2<TileStats>) {
        let tiles_x = self.stats.width();
        let tiles_y = self.stats.height();

        if tiles_x < 3 || tiles_y < 3 {
            return;
        }

        let src = &self.stats;
        let dst = scratch.pixels_mut();
        let last = USizeVec2::new(tiles_x - 1, tiles_y - 1);

        par::iter_mut(dst).enumerate().for_each(|(idx, out)| {
            let tile = USizeVec2::new(idx % tiles_x, idx / tiles_x);

            let mut skies = [0.0f32; 9];
            let mut sigmas = [0.0f32; 9];
            let mut noises = [0.0f32; 9];
            let mut count = 0;

            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    let x = Reflection::of(tile.x, dx, last.x);
                    let y = Reflection::of(tile.y, dy, last.y);
                    let edge = src[(x.pivot, y.pivot)];
                    let reflected = if x.pivot == x.mirror && y.pivot == y.mirror {
                        edge
                    } else {
                        let inner = src[(x.mirror, y.mirror)];
                        TileStats {
                            sky: 2.0 * edge.sky - inner.sky,
                            sigma: 2.0 * edge.sigma - inner.sigma,
                            noise: 2.0 * edge.noise - inner.noise,
                        }
                    };
                    skies[count] = reflected.sky;
                    sigmas[count] = reflected.sigma;
                    noises[count] = reflected.noise;
                    count += 1;
                }
            }

            out.sky = statistics::median_mut(&mut skies);
            // A steep σ gradient can reflect below zero, which no noise level is.
            out.sigma = statistics::median_mut(&mut sigmas).max(0.0);
            out.noise = statistics::median_mut(&mut noises).max(0.0);
        });

        mem::swap(&mut self.stats, scratch);
    }
}

/// The tile a window offset reads along one axis: `pivot` and `mirror` are both the neighbour
/// itself inside `0..=last`, else the edge tile it reflects through and that tile's inner
/// neighbour, whose difference continues the grid linearly.
#[derive(Debug, Clone, Copy)]
struct Reflection {
    pivot: usize,
    mirror: usize,
}

impl Reflection {
    const fn of(idx: usize, delta: isize, last: usize) -> Self {
        let (pivot, mirror) = match idx.checked_add_signed(delta) {
            Some(neighbour) if neighbour <= last => (neighbour, neighbour),
            Some(_) => (last, last - 1),
            None => (0, 1),
        };
        Self { pivot, mirror }
    }
}

/// The tile size a grid over `size` uses: `tile_size` cut to the image's shorter side.
const fn clamped_tile_size(size: USize2, tile_size: usize) -> usize {
    let side = if size.width < size.height {
        size.width
    } else {
        size.height
    };
    if tile_size < side { tile_size } else { side }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
