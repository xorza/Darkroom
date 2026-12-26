//! Local contrast enhancement via Contrast-Limited Adaptive Histogram Equalization (CLAHE).
//!
//! A **display-domain** (post-stretch, `[0,1]`) operation: tile the image, equalize each tile's
//! histogram with a clip limit, and bilinearly blend the per-tile mappings. Runs on the combined
//! intensity and scales channels by `f(I)/I` so hue is preserved.

use std::array;

use common::{Buffer2, Introspect, USize2, par};
use rayon::prelude::*;

use crate::bg_mesh::nearest_ring::NearestRing;
use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::image::intensity::Intensity;
use crate::image::linear_image::LinearImage;
use crate::image_ops::error::OpError;

const BIN_COUNT: usize = 256;

/// The pixels a tile is asked for, 4 a bin, so that the cumulative fraction of its clipped
/// histogram is meaningful.
const TILE_PIXELS_MIN: usize = 4 * BIN_COUNT;

/// Local contrast enhancement of a *stretched* (display-domain) image in place via CLAHE.
#[derive(Debug, Clone, Copy, Introspect)]
#[config(type_id = "eb0062ca-cef9-4fef-a52b-cf3e8e0fce3c")]
pub struct LocalContrast {
    /// Tile grid count per axis. Fewer/larger tiles = broader structure; ~8 is typical.
    #[config(
        help = "Tiles along each side of the image. Fewer, larger tiles bring out broader structure.",
        min = 1
    )]
    pub tiles: usize,
    /// Histogram clip limit (`≥ 1`): the per-level amplification cap. `1` ≈ no enhancement; 2–4
    /// typical.
    #[config(
        help = "The most the contrast is raised at one level: 1 is hardly any, 2 to 4 usual.",
        min = 1.0
    )]
    pub clip_limit: f32,
    /// Blend with the original in `[0, 1]`: `1` = full CLAHE, `0` = identity.
    #[config(
        help = "Share of the enhanced image over the original: 0 keeps the original, 1 is the full effect.",
        min = 0.0,
        max = 1.0
    )]
    pub strength: f32,
}

impl Default for LocalContrast {
    fn default() -> Self {
        Self {
            tiles: 8,
            clip_limit: 2.0,
            strength: 0.8,
        }
    }
}

impl LocalContrast {
    /// Enhance the local contrast of `image` in place.
    ///
    /// # Errors
    /// [`OpError::Config`] on out-of-range parameters; [`OpError::NoData`] when no tile holds the
    /// data to measure it by.
    pub fn apply(&self, image: &mut LinearImage) -> Result<(), OpError> {
        self.validate()?;
        if self.strength == 0.0 {
            return Ok(());
        }
        let mapped = self.map(image.intensity())?;
        image.set_intensity(&mapped);
        Ok(())
    }

    /// The CLAHE mapping on the combined intensity plane.
    #[expect(clippy::cast_sign_loss, reason = "a square root is non-negative")]
    fn map(&self, intensity: Intensity<'_>) -> Result<Buffer2<f32>, OpError> {
        let size = intensity.size();
        // A no-op on a real megapixel frame.
        let max_tiles =
            ((size.pixel_count() as f64 / TILE_PIXELS_MIN as f64).sqrt() as usize).max(1);
        let tiles = self.tiles.min(max_tiles);
        let grid = TileGrid {
            cols: TileAxis::new(size.width, tiles),
            rows: TileAxis::new(size.height, tiles),
        };
        let luts = grid.luts(intensity, self.clip_limit)?;
        Ok(grid.apply(intensity, &luts, self.strength))
    }

    fn validate(&self) -> Result<(), InvalidConfigField> {
        ConfigField::count("local contrast tiles", self.tiles)
            .must_be("at least 1", self.tiles >= 1)?;
        ConfigField::new("local contrast clip_limit", self.clip_limit)
            .finite_and("finite and at least 1", |value| value >= 1.0)?;
        ConfigField::new("local contrast strength", self.strength)
            .finite_and("finite and in [0, 1]", |value| (0.0..=1.0).contains(&value))
    }
}

/// A tile's mapping: the clipped histogram's cumulative fraction at each bin edge, `BIN_COUNT + 1`
/// nodes from 0 to 1. Linear between edges, so a value maps continuously, not to its bin's one
/// level.
type TileLut = [f32; BIN_COUNT + 1];

/// Clip every bin at `clip` and hand the excess back evenly, the remainder one apiece to bins at a
/// stride of `BIN_COUNT / remainder` as OpenCV's CLAHE does; the lowest bins alone would lift the
/// dark end.
fn clip_histogram(hist: &mut [u32; BIN_COUNT], clip: u32) {
    let mut excess = 0u32;
    for c in hist.iter_mut() {
        if *c > clip {
            excess += *c - clip;
            *c = clip;
        }
    }
    let share = excess / BIN_COUNT as u32;
    let mut remainder = (excess % BIN_COUNT as u32) as usize;
    for c in hist.iter_mut() {
        *c += share;
    }
    if let Some(stride) = BIN_COUNT.checked_div(remainder) {
        let stride = stride.max(1);
        let mut bin = 0;
        while bin < BIN_COUNT && remainder > 0 {
            hist[bin] += 1;
            bin += stride;
            remainder -= 1;
        }
    }
}

/// How one axis of `extent` pixels splits into tiles: tile `t` covers `[t·extent/n,
/// (t+1)·extent/n)`, never empty as at most `extent` tiles are made, and sits at the mean index of
/// its pixels.
#[derive(Debug)]
struct TileAxis {
    bounds: Vec<usize>,
    centres: Vec<f32>,
}

#[derive(Debug, Clone, Copy)]
struct Blend {
    lower: usize,
    upper: usize,
    weight: f32,
}

impl TileAxis {
    fn new(extent: usize, tiles: usize) -> Self {
        let tiles = tiles.clamp(1, extent);
        let bounds: Vec<usize> = (0..=tiles).map(|t| t * extent / tiles).collect();
        let centres = bounds
            .windows(2)
            .map(|edge| (edge[0] + edge[1] - 1) as f32 * 0.5)
            .collect();
        Self { bounds, centres }
    }

    const fn tiles(&self) -> usize {
        self.centres.len()
    }

    fn blend(&self, x: usize) -> Blend {
        let x = x as f32;
        let upper = self.centres.partition_point(|&centre| centre <= x);
        if upper == 0 || upper == self.tiles() {
            let edge = upper.min(self.tiles() - 1);
            return Blend {
                lower: edge,
                upper: edge,
                weight: 0.0,
            };
        }
        let (c0, c1) = (self.centres[upper - 1], self.centres[upper]);
        Blend {
            lower: upper - 1,
            upper,
            weight: (x - c0) / (c1 - c0),
        }
    }
}

#[derive(Debug)]
struct TileGrid {
    cols: TileAxis,
    rows: TileAxis,
}

impl TileGrid {
    /// Each tile's mapping, from its data alone. A tile is measured from [`TILE_PIXELS_MIN`] data
    /// pixels, or from half of its own where that is fewer, which serves an image of one small
    /// tile. Another takes the mean, node by node, of the mappings on its [`NearestRing`], as
    /// SExtractor fills a bad mesh from its neighbours. Refused: the identity for it, which blends
    /// into the data beside it; a blend over the measured tiles alone, a branch at every pixel.
    ///
    /// # Errors
    /// [`OpError::NoData`] when no tile is measured.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the clip limit is at least 1 by construction"
    )]
    fn luts(&self, intensity: Intensity<'_>, clip_limit: f32) -> Result<Vec<TileLut>, OpError> {
        let width = intensity.size().width;
        let Self { cols, rows } = self;
        let size = USize2::new(cols.tiles(), rows.tiles());
        let mut luts = vec![[0.0f32; BIN_COUNT + 1]; size.pixel_count()];
        let mut measured = vec![false; luts.len()];
        let tiles = par::iter_mut(&mut luts).zip(par::iter_mut(&mut measured));
        tiles.enumerate().for_each(|(idx, (lut, measured))| {
            let (tx, ty) = (idx % cols.tiles(), idx / cols.tiles());
            let (x0, x1) = (cols.bounds[tx], cols.bounds[tx + 1]);
            let mut hist = [0u32; BIN_COUNT];
            for y in rows.bounds[ty]..rows.bounds[ty + 1] {
                for idx in y * width + x0..y * width + x1 {
                    if !intensity.is_fill(idx) {
                        hist[bin_of(intensity.at(idx))] += 1;
                    }
                }
            }
            let count: u32 = hist.iter().sum();
            let pixels = (x1 - x0) * (rows.bounds[ty + 1] - rows.bounds[ty]);
            *measured = count as usize >= TILE_PIXELS_MIN.min(pixels.div_ceil(2));
            if !*measured {
                return;
            }
            let clip = (clip_limit * count as f32 / BIN_COUNT as f32).max(1.0) as u32;
            clip_histogram(&mut hist, clip);
            let total: u32 = hist.iter().sum();
            let mut cum = 0u32;
            lut[0] = 0.0;
            for (b, &c) in hist.iter().enumerate() {
                cum += c;
                lut[b + 1] = cum as f32 / total as f32;
            }
        });
        if !measured.contains(&true) {
            return Err(OpError::NoData);
        }
        if measured.contains(&false) {
            let nearest = NearestRing::new(size, &measured);
            for idx in (0..measured.len()).filter(|&idx| !measured[idx]) {
                let ring = nearest.tiles(idx);
                luts[idx] = array::from_fn(|node| {
                    ring.iter().map(|&tile| luts[tile][node]).sum::<f32>() / ring.len() as f32
                });
            }
        }
        Ok(luts)
    }

    /// Map each pixel's intensity through the bilinearly interpolated four-tile mapping, blended
    /// with the original by `strength`.
    fn apply(&self, intensity: Intensity<'_>, luts: &[TileLut], strength: f32) -> Buffer2<f32> {
        let Self { cols, rows } = self;
        let size = intensity.size();
        let col_blends: Vec<Blend> = (0..size.width).map(|x| cols.blend(x)).collect();
        let mut out = Buffer2::new_default(size);
        par::chunks_mut(out.pixels_mut(), size.width)
            .enumerate()
            .for_each(|(y, orow)| {
                let row = rows.blend(y);
                let (top, bottom) = (row.lower * cols.tiles(), row.upper * cols.tiles());
                for (x, (o, col)) in orow.iter_mut().zip(&col_blends).enumerate() {
                    let v = intensity.at(y * size.width + x);
                    let at = |tile: usize| map_through(&luts[tile], v);
                    let upper_row = at(top + col.lower)
                        + col.weight * (at(top + col.upper) - at(top + col.lower));
                    let lower_row = at(bottom + col.lower)
                        + col.weight * (at(bottom + col.upper) - at(bottom + col.lower));
                    let mapped = upper_row + row.weight * (lower_row - upper_row);
                    *o = v + strength * (mapped - v);
                }
            });
        out
    }
}

#[inline]
#[expect(
    clippy::cast_sign_loss,
    reason = "the value is clamped into [0, 1] first"
)]
fn map_through(lut: &TileLut, v: f32) -> f32 {
    let pos = v.clamp(0.0, 1.0) * BIN_COUNT as f32;
    let bin = (pos as usize).min(BIN_COUNT - 1);
    let fraction = pos - bin as f32;
    lut[bin] + fraction * (lut[bin + 1] - lut[bin])
}

#[inline]
#[expect(
    clippy::cast_sign_loss,
    reason = "the value is clamped into [0, 1] first"
)]
fn bin_of(v: f32) -> usize {
    ((v.clamp(0.0, 1.0) * BIN_COUNT as f32) as usize).min(BIN_COUNT - 1)
}

#[cfg(test)]
mod tests;
