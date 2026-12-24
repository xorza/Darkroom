//! [`BackgroundFit`]: the background between two frames, as a quadratic over the pixels they share,
//! or as a plane where a quadratic would extrapolate.

use std::array;

use common::{USize2, USizeRect2};
use nalgebra::DMatrix;

use crate::math::lstsq::Lstsq;
use crate::math::statistics;
use crate::math::statistics::median_mad::MedianMad;
use crate::noise::CLIP_SIGMAS;

/// Tiles across a frame's width, each at least [`MIN_TILE_SIZE`] pixels.
const TILE_COLS: usize = 24;
const MIN_TILE_SIZE: usize = 64;

/// The fewest samples whose median counts: it scatters by a fifth of a sample's own noise.
const MIN_TILE_SAMPLES: usize = 32;

/// The fewest tiles a fit rests on, four for each of its terms, and the fewest rows and columns of
/// them: a quadratic over a strip narrower than that says nothing across it.
const MIN_TILES: usize = 24;
const MIN_TILE_SPAN: usize = 4;

/// Passes that drop the tiles [`CLIP_SIGMAS`] off the fit: those a nebula or a star's halo fills,
/// where the two frames' seeing or gain leaves a difference.
const CLIP_PASSES: usize = 2;

const TERMS: usize = 6;
/// The terms of a plane, the first of a quadratic's.
const PLANE_TERMS: usize = 3;

/// Fits a quadratic, or a plane, to the differences of two frames' samples, and holds what the fits
/// of one worker reuse. Six terms follow any gradient a sky has over one field and no nebula.
#[derive(Debug, Default)]
pub(crate) struct BackgroundFit {
    sums: Vec<TileSum>,
    /// The differences, tile after tile, each tile's from `starts`.
    differences: Vec<f32>,
    starts: Vec<usize>,
    tiles: Vec<Tile>,
    residuals: Vec<f64>,
}

/// The samples of a tile, and the sums of their columns and rows.
#[derive(Debug, Clone, Copy, Default)]
struct TileSum {
    count: usize,
    x: usize,
    y: usize,
}

/// A tile's median difference, at the mean position of its samples.
#[derive(Debug, Clone, Copy)]
struct Tile {
    terms: [f64; TERMS],
    median: f64,
    count: f64,
    kept: bool,
}

impl Tile {
    /// The terms of a quadratic at `(u, v)`.
    fn terms_at(u: f64, v: f64) -> [f64; TERMS] {
        [1.0, u, v, u * u, u * v, v * v]
    }

    /// The inverse of the median's scatter, but for the samples' own noise.
    fn weight(&self) -> f64 {
        self.count.sqrt()
    }
}

impl BackgroundFit {
    /// The bytes a fit over `samples` samples of a `size` frame holds.
    pub(super) fn heap_bytes(size: USize2, samples: usize) -> usize {
        let tiles = TileGrid::of(size).count();
        // A row of the fit is its terms and its median, and which tile it is.
        let row = (TERMS + 1) * size_of::<f64>() + size_of::<&Tile>();
        let tile = size_of::<TileSum>() + size_of::<Tile>() + size_of::<f64>() + row;
        samples * size_of::<f32>() + tiles * tile + (tiles + 1) * size_of::<usize>()
    }

    /// The coefficients of `1, u, v, u², uv, v²` that lie closest to `differences`, a value at each
    /// of the pixels `idxs` of a `size` frame, `u` and `v` a pixel's centre in its width and height
    /// from −0.5 to 0.5, the last three 0 where a quadratic would extrapolate over `read`, the
    /// pixels the frame itself has; `None` where too few tiles hold samples.
    ///
    /// Each tile gives its median, which its stars do not move, weighed by its count.
    pub(super) fn fit(
        &mut self,
        size: USize2,
        idxs: &[usize],
        differences: impl Iterator<Item = f32>,
        read: USizeRect2,
    ) -> Option<[f32; TERMS]> {
        let grid = TileGrid::of(size);
        if grid.count() < MIN_TILES {
            return None;
        }
        self.gather(grid, size, idxs, differences);
        self.measure(size);
        if self.tiles.len() < MIN_TILES || !self.spans(grid) {
            return None;
        }
        let order = if self.quadratic_holds(size, read) {
            TERMS
        } else {
            PLANE_TERMS
        };
        let mut terms = self.solve(order)?;
        for _ in 0..CLIP_PASSES {
            self.clip(&terms);
            // Tiles that fit but for rounding may leave too few in the clip to say more.
            let Some(clipped) = self.solve(order) else {
                break;
            };
            terms = clipped;
        }
        Some(terms.map(|term| term as f32))
    }

    /// Sort `differences` by tile, and sum each tile's positions.
    fn gather(
        &mut self,
        grid: TileGrid,
        size: USize2,
        idxs: &[usize],
        differences: impl Iterator<Item = f32>,
    ) {
        let at = |idx: usize| (idx % size.width, idx / size.width);
        self.sums.clear();
        self.sums.resize(grid.count(), TileSum::default());
        for &idx in idxs {
            let (x, y) = at(idx);
            let sum = &mut self.sums[grid.tile(x, y)];
            sum.count += 1;
            sum.x += x;
            sum.y += y;
        }
        self.starts.clear();
        self.starts.reserve_exact(grid.count() + 1);
        self.starts.push(0);
        let mut start = 0;
        self.starts.extend(self.sums.iter().map(|sum| {
            start += sum.count;
            start
        }));
        self.differences.clear();
        self.differences.reserve_exact(idxs.len());
        self.differences.resize(idxs.len(), 0.0);
        // Each tile fills from its end down, its count left to place.
        let mut placed = 0;
        for (&idx, difference) in idxs.iter().zip(differences) {
            let (x, y) = at(idx);
            let tile = grid.tile(x, y);
            let sum = &mut self.sums[tile];
            sum.count -= 1;
            self.differences[self.starts[tile] + sum.count] = difference;
            placed += 1;
        }
        debug_assert_eq!(placed, idxs.len(), "a difference a sample");
    }

    /// Each tile of enough samples: its median and where it stands.
    fn measure(&mut self, size: USize2) {
        let Self {
            sums,
            differences,
            starts,
            tiles,
            ..
        } = self;
        tiles.clear();
        for (sum, span) in sums.iter().zip(starts.windows(2)) {
            let samples = &mut differences[span[0]..span[1]];
            if samples.len() < MIN_TILE_SAMPLES {
                continue;
            }
            let count = samples.len() as f64;
            let across =
                |sum: usize, extent: usize| (sum as f64 / count + 0.5) / extent as f64 - 0.5;
            let (u, v) = (across(sum.x, size.width), across(sum.y, size.height));
            tiles.push(Tile {
                terms: Tile::terms_at(u, v),
                median: f64::from(statistics::median_mut(samples)),
                count,
                kept: true,
            });
        }
    }

    /// Whether the measured tiles lie on enough rows and columns of `grid`.
    fn spans(&self, grid: TileGrid) -> bool {
        let measured = |tile: usize| self.starts[tile + 1] - self.starts[tile] >= MIN_TILE_SAMPLES;
        let cols = (0..grid.cols)
            .filter(|&col| (0..grid.rows).any(|row| measured(row * grid.cols + col)))
            .count();
        let rows = (0..grid.rows)
            .filter(|&row| (0..grid.cols).any(|col| measured(row * grid.cols + col)))
            .count();
        cols >= MIN_TILE_SPAN && rows >= MIN_TILE_SPAN
    }

    /// Whether a quadratic fitted to every measured tile is known over all of `read` to a tile's
    /// median: its variance, largest at a corner of `read`, is at most that of the median of a tile
    /// of the middle count. Judged before any tile is clipped, so that where the frames lie decides
    /// the order and not their noise.
    ///
    /// Two frames that share a strip say little of the curvature across it, and a quadratic goes on
    /// growing past its edge: at 30 % shared its error at the far side is 0.4σ of a frame's pixel,
    /// a plane's 0.04σ.
    fn quadratic_holds(&mut self, size: USize2, read: USizeRect2) -> bool {
        debug_assert!(read.area() > 0, "a frame that shares pixels has some");
        self.residuals.clear();
        self.residuals
            .extend(self.tiles.iter().map(|tile| tile.count));
        let tile_count = statistics::median_mut(&mut self.residuals);
        let design = Lstsq::new(self.design(TERMS));
        let across = |at: usize, extent: usize| (at as f64 + 0.5) / extent as f64 - 0.5;
        let (us, vs) = (
            [read.min.x, read.max.x - 1].map(|x| across(x, size.width)),
            [read.min.y, read.max.y - 1].map(|y| across(y, size.height)),
        );
        us.into_iter()
            .flat_map(|u| vs.map(|v| (u, v)))
            .all(|(u, v)| {
                design
                    .leverage(&Tile::terms_at(u, v))
                    .is_some_and(|leverage| leverage * tile_count <= 1.0)
            })
    }

    /// The first `order` terms of each kept tile, weighed.
    fn design(&self, order: usize) -> DMatrix<f64> {
        let kept: Vec<&Tile> = self.tiles.iter().filter(|tile| tile.kept).collect();
        DMatrix::from_fn(kept.len(), order, |row, term| {
            kept[row].weight() * kept[row].terms[term]
        })
    }

    /// The polynomial of the first `order` terms closest to the kept tiles, the rest 0.
    fn solve(&self, order: usize) -> Option<[f64; TERMS]> {
        let medians: Vec<f64> = self
            .tiles
            .iter()
            .filter(|tile| tile.kept)
            .map(|tile| tile.weight() * tile.median)
            .collect();
        let solution =
            Lstsq::new(self.design(order)).solve(&DMatrix::from_vec(medians.len(), 1, medians))?;
        Some(array::from_fn(|term| {
            if term < order {
                solution[(term, 0)]
            } else {
                0.0
            }
        }))
    }

    /// Keep the tiles whose weighed residual from `terms` is within the clip of their spread.
    fn clip(&mut self, terms: &[f64; TERMS]) {
        let residual = |tile: &Tile| {
            let fitted: f64 = terms.iter().zip(&tile.terms).map(|(a, b)| a * b).sum();
            tile.weight() * (tile.median - fitted)
        };
        self.residuals.clear();
        self.residuals.extend(self.tiles.iter().map(residual));
        let spread = MedianMad::of_mut(&mut self.residuals);
        let reach = CLIP_SIGMAS * spread.sigma();
        for tile in &mut self.tiles {
            // The bound is included: the residuals of an exact fit are all 0, and so is their MAD.
            tile.kept = (residual(tile) - spread.median).abs() <= reach;
        }
    }
}

/// The square tiles a frame is cut in, those at its right and bottom edges partial.
#[derive(Debug, Clone, Copy)]
struct TileGrid {
    tile_size: usize,
    cols: usize,
    rows: usize,
}

impl TileGrid {
    fn of(size: USize2) -> Self {
        let tile_size = size.width.div_ceil(TILE_COLS).max(MIN_TILE_SIZE);
        Self {
            tile_size,
            cols: size.width.div_ceil(tile_size),
            rows: size.height.div_ceil(tile_size),
        }
    }

    const fn count(self) -> usize {
        self.cols * self.rows
    }

    const fn tile(self, x: usize, y: usize) -> usize {
        y / self.tile_size * self.cols + x / self.tile_size
    }
}

#[cfg(test)]
mod tests {
    use common::{USize2, USizeRect2};
    use glam::USizeVec2;

    use crate::combine::normalization::background_fit::{BackgroundFit, TERMS};
    use crate::internals::assertions::assert_close;

    /// The fit of `level`, a function of `u` and `v`, at the pixels of a `size` frame `keep` keeps,
    /// read over the whole frame.
    fn fit(
        size: USize2,
        keep: impl Fn(usize, usize) -> bool,
        level: impl Fn(f64, f64) -> f64,
    ) -> Option<[f32; TERMS]> {
        fit_read_to(size, keep, level, size.width)
    }

    /// As [`fit`], read over the first `cols` columns.
    fn fit_read_to(
        size: USize2,
        keep: impl Fn(usize, usize) -> bool,
        level: impl Fn(f64, f64) -> f64,
        cols: usize,
    ) -> Option<[f32; TERMS]> {
        let idxs: Vec<usize> = (0..size.pixel_count())
            .filter(|idx| keep(idx % size.width, idx / size.width))
            .collect();
        let differences = idxs.iter().map(|idx| {
            let across = |at: usize, extent: usize| (at as f64 + 0.5) / extent as f64 - 0.5;
            level(
                across(idx % size.width, size.width),
                across(idx / size.width, size.height),
            ) as f32
        });
        let read = USizeRect2::new(USizeVec2::ZERO, USizeVec2::new(cols, size.height));
        BackgroundFit::default().fit(size, &idxs, differences, read)
    }

    const SIZE: USize2 = USize2::new(512, 384);

    /// Over 8 × 6 tiles a plane comes back to its rounding, though a nebula 1 brighter fills five
    /// tiles of 48, one in ten: least squares over every tile would move the level by 0.1.
    ///
    /// A curved background comes back within what a tile's median at its middle leaves out: a
    /// square's mean over a tile `w` wide is `w²/12` above its middle, 1/768 and 1/432 here, so no
    /// term is off by more than the two together, 0.0036 of the largest coefficient.
    #[test]
    fn a_gradient_is_recovered_under_a_nebula() {
        let plane = |u: f64, v: f64| 0.25 - 0.01 * u + 0.02 * v;
        let nebula = |u: f64, v: f64| {
            let inside = u > -0.125 && u < 0.5 && v > 0.0 && v < 1.0 / 6.0;
            plane(u, v) + f64::from(u8::from(inside))
        };
        let expected = [0.25, -0.01, 0.02, 0.0, 0.0, 0.0];
        for terms in [
            fit(SIZE, |_, _| true, plane),
            fit(SIZE, |_, _| true, nebula),
        ] {
            for (term, expected) in terms.unwrap().into_iter().zip(expected) {
                assert_close!(term, expected, 1e-6);
            }
        }

        let expected = [1.0, 0.5, -0.25, 2.0, -1.0, 1.5];
        let curved = fit(
            SIZE,
            |_, _| true,
            |u, v| 1.0 + 0.5 * u - 0.25 * v + 2.0 * u * u - u * v + 1.5 * v * v,
        );
        for (term, expected) in curved.unwrap().into_iter().zip(expected) {
            assert_close!(term, expected, 0.0036 * 2.0);
        }
    }

    /// A strip of 6 × 10 tiles, a quarter of the frame's width, holds a curvature of 0.2 where it is
    /// read alone. Read over the whole frame, three widths past the strip, a quadratic would be a
    /// guess, and the fit is a plane.
    ///
    /// Alone, a median over a 64 px tile stands `64²/12/1536²` = 1.4e-4 above the parabola at its
    /// middle, all tiles alike, which the level takes: the curvature is the tiles' own.
    #[test]
    fn a_fit_read_past_its_samples_is_a_plane() {
        let size = USize2::new(1536, 640);
        let level = |u: f64, _: f64| 0.25 + 0.1 * u + 0.2 * u * u;
        let shared = |x: usize, _: usize| x < 384;
        let wide = fit_read_to(size, shared, level, size.width).unwrap();
        assert_eq!(wide[3..], [0.0; 3]);
        assert!(wide[1] != 0.0);
        let own = fit_read_to(size, shared, level, 384).unwrap();
        assert_close!(own[3], 0.2, 1e-4);
    }

    /// A fit asks for 24 tiles of 32 samples over 4 rows and 4 columns. 300 × 200 holds 5 × 4 = 20
    /// tiles; 256 × 384 holds 4 × 6 = 24, and one column of pixels less measures as many. A strip of
    /// 3 tiles' width in 512 × 640 measures 30 tiles in 3 columns, and one of 4 tiles' in 4. Of
    /// pixels 16 apart a tile holds 16, and of ones 8 apart 64.
    #[test]
    fn too_little_shared_gives_no_gradient() {
        let flat = |_: f64, _: f64| 0.5;
        let fitted = |width, height, keep: &dyn Fn(usize, usize) -> bool| {
            fit(USize2::new(width, height), keep, flat).is_some()
        };
        assert!(!fitted(300, 200, &|_, _| true));
        assert!(fitted(256, 384, &|_, _| true));
        assert!(fitted(255, 384, &|_, _| true));
        assert!(!fitted(512, 640, &|x, _| x < 192));
        assert!(fitted(512, 640, &|x, _| x < 256));
        assert!(!fitted(512, 640, &|_, y| y < 192));
        assert!(!fitted(512, 640, &|x, y| x % 16 == 0 && y % 16 == 0));
        assert!(fitted(512, 640, &|x, y| x % 8 == 0 && y % 8 == 0));
    }
}
