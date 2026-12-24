//! Per-tile SExtractor sky estimation: pixel collection, σ-clipped statistics, and the
//! crowding-aware Pearson-mode sky read about the tile's own plane.

use common::Buffer2;

use crate::bit_buffer2::BitBuffer2;
use crate::image::cfa::mosaic::Mosaic;
use crate::math::plane_moments::PlaneMoments;
use crate::math::statistics::clipped_stats::{ClippedStats, SigmaClip};
use crate::scratch_pool::Shapeless;
use common::USizeRect2;
use glam::{DVec2, IVec2, USizeVec2};

/// Maximum samples per tile for statistics computation.
pub(super) const MAX_TILE_SAMPLES: usize = 1024;
const _: () = assert!(
    MAX_TILE_SAMPLES.is_multiple_of(2),
    "sample_ordinal needs an even count"
);

/// The clip width, in σ, of the tile statistics and of the plane fit's survivors.
const CLIP_KAPPA: f32 = 3.0;

/// How many times the tile's plane is refitted to the clip survivors about the last plane. The
/// first fit clips about a flat sky, whose σ the gradient inflates, so faint star wings tilt it;
/// the second clips at the noise's own width. A third measured no better.
const PLANE_FITS: usize = 2;

/// What every tile of a mesh is measured from.
#[derive(Debug, Clone, Copy)]
pub(super) struct TileInput<'a> {
    pub(super) pixels: &'a Buffer2<f32>,
    pub(super) mask: Option<&'a BitBuffer2>,
    pub(super) color: Option<ColorSites>,
    pub(super) sigma_clip_max_iterations: usize,
    pub(super) noise_floor: f32,
}

/// One color of a mosaic: the photosites of `mosaic` of color `color`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ColorSites {
    pub(crate) mosaic: Mosaic,
    pub(crate) color: usize,
}

impl ColorSites {
    const fn takes(self, pos: USizeVec2) -> bool {
        self.mosaic.slot_at(pos) == self.color
    }
}

/// A tile's working buffers, kept across tiles by the mesh's scratch pool.
#[derive(Debug, Default)]
pub(super) struct TileScratch {
    pub(super) samples: TileSamples,
    /// The samples less the tile's plane, reordered by the clip.
    detrended: Vec<f32>,
    pub(super) deviations: Vec<f32>,
}

impl Shapeless for TileScratch {}

/// A tile's samples with their doubled offsets from its centre (see [`centred`]).
#[derive(Debug, Default)]
pub(super) struct TileSamples {
    pub(super) values: Vec<f32>,
    offsets: Vec<IVec2>,
}

/// Tile statistics computed during background estimation.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TileStats {
    /// Sky level at the tile's centre: SExtractor's crowding-aware estimator over the survivors of
    /// a clip about the tile's own plane.
    pub(crate) sky: f32,
    /// The background RMS: the MAD's σ of the clip survivors of the raw samples, which counts the
    /// sky's change across the tile as well as the noise. SExtractor takes their standard
    /// deviation, which a star's wing the clip left moves.
    pub(crate) sigma: f32,
    /// The spread of the clip survivors about the tile's plane: the noise alone.
    pub(crate) noise: f32,
}

/// The slope of a plane over one tile, per unit of a doubled, centred offset (see [`centred`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TileSlope(DVec2);

impl TileSlope {
    /// The plane's rise from the tile's centre to the sample at `offset`.
    fn at(self, offset: IVec2) -> f64 {
        self.0.dot(offset.as_dvec2())
    }

    /// The least-squares slope of the `samples` whose value off this plane lies within `band` of
    /// `center`. `None` when those samples do not span a plane: fewer than three, or all on one
    /// line.
    fn refit(self, samples: &TileSamples, center: f32, band: f32) -> Option<Self> {
        let mut moments = PlaneMoments::default();
        for (&value, &offset) in samples.values.iter().zip(&samples.offsets) {
            let value = f64::from(value);
            if (value - self.at(offset) - f64::from(center)).abs() <= f64::from(band) {
                moments.add(offset, value);
            }
        }
        Some(Self(moments.plane()?.slope))
    }
}

/// Which of a tile's statistics a spline interpolates, so one loop serves both planes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TileComponent {
    Sky,
    Sigma,
}

impl TileStats {
    pub(crate) const fn get(self, component: TileComponent) -> f32 {
        match component {
            TileComponent::Sky => self.sky,
            TileComponent::Sigma => self.sigma,
        }
    }

    /// Compute the sky, about the tile's own plane, and the raw clipped σ of the pixels of `tile`,
    /// or `None` for a bad tile: one whose mask leaves less than half of it.
    ///
    /// With a mask, only unmasked pixels are used. Below half the tile they are margins of the
    /// mask and no longer span the tile the plane fit assumes, so the grid takes the tile from its
    /// good neighbours, as photutils excludes boxes past `exclude_percentile` and SExtractor flags
    /// bad meshes.
    ///
    /// The sky reads the samples less a plane fitted to the clip survivors, unlike SExtractor,
    /// photutils and `NoiseChisel`, which read raw pixels. On a sloped sky the slope widens the raw
    /// clip past a bright star's wings and the Pearson mode reads the star's skew against an
    /// inflated σ, pulling the sky down. The plane is zero at the tile's centre, so a planar sky's
    /// level stays.
    ///
    /// σ keeps the raw spread: the detector thresholds against it, and a σ about the plane would
    /// drop the threshold under the mesh's model error, joining stars into large regions on a
    /// vignetted or nebulous field.
    ///
    /// `input.color`, when given, limits the tile to the photosites of that color; the half is
    /// then of those photosites.
    pub(super) fn compute(
        input: &TileInput<'_>,
        tile: USizeRect2,
        scratch: &mut TileScratch,
    ) -> Option<Self> {
        let TileScratch {
            samples,
            detrended,
            deviations,
        } = scratch;
        samples.values.clear();
        samples.offsets.clear();

        match (input.mask, input.color) {
            (mask, Some(color)) => {
                let selection = ColorTile { mask, color, tile };
                let counted = selection.count();
                if counted.unmasked == 0 || 2 * counted.unmasked < counted.eligible {
                    return None;
                }
                samples.collect_eligible(input.pixels, &selection, counted.unmasked);
            }
            (Some(m), None) => {
                let unmasked = count_unmasked_pixels(m, tile);
                if 2 * unmasked < tile.area() {
                    return None;
                }
                samples.collect_unmasked(input.pixels, m, tile, unmasked);
            }
            (None, None) => samples.collect_tile(input.pixels, tile),
        }
        debug_assert!(
            !samples.values.is_empty(),
            "a tile holds at least one pixel"
        );

        let samples = &*samples;
        let clipped = |slope: TileSlope, detrended: &mut Vec<f32>, deviations: &mut Vec<f32>| {
            detrended.clear();
            detrended.extend(
                samples
                    .values
                    .iter()
                    .zip(&samples.offsets)
                    .map(|(&value, &offset)| (f64::from(value) - slope.at(offset)) as f32),
            );
            ClippedStats::sigma_clipped(
                detrended,
                deviations,
                SigmaClip {
                    kappa: CLIP_KAPPA,
                    iterations: input.sigma_clip_max_iterations,
                },
            )
        };
        let mut slope = TileSlope::default();
        // A zero slope leaves every sample as it is: these are the raw statistics.
        let raw = clipped(slope, detrended, deviations);
        let mut stats = raw;
        for _ in 0..PLANE_FITS {
            let Some(fit) = slope.refit(samples, stats.median, CLIP_KAPPA * stats.sigma) else {
                break;
            };
            slope = fit;
            stats = clipped(slope, detrended, deviations);
        }

        Some(Self {
            sky: sextractor_sky(&stats),
            sigma: raw.sigma.max(input.noise_floor),
            noise: stats.sigma.max(input.noise_floor),
        })
    }
}

/// SExtractor's crowding-aware sky estimator (Bertin & Arnouts 1996, `back.c`).
///
/// Clipping leaves a bright-ward tail from faint sources, so `mean > median > mode` and the
/// median alone over-estimates the sky. Pearson's empirical mode `2.5·median − 1.5·mean` cancels
/// that skew. When the tile is strongly skewed (crowded: `|mean − median| ≥ 0.3·σ`) the
/// extrapolation is unreliable and the plain median is used, as for σ = 0, where the clip
/// separated no outliers and the mean is untrustworthy.
fn sextractor_sky(stats: &ClippedStats) -> f32 {
    if (stats.mean - stats.median).abs() < 0.3 * stats.sigma {
        2.5 * stats.median - 1.5 * stats.mean
    } else {
        stats.median
    }
}

/// The `k`-th of `count` ordinals picked from `0..candidates`: one in each equal stretch, and
/// point-symmetric, `k` and `count − 1 − k` summing to `candidates − 1`. Over a tile in raster order
/// that is the reflection through its centre, so the samples centre on it exactly and a gradient
/// moves no sky.
///
/// The place within a stretch runs through the golden-ratio sequence, `k/φ mod 1`, which fills an
/// interval as evenly as a sequence can at every length. A fixed place steps in phase with the rows:
/// 1024 of a 1024 px tile would read two columns, and could take a star's disk for the sky.
///
/// `count` is at most `candidates`, and even whenever `candidates` is, so an odd count has a middle
/// ordinal to take.
const fn sample_ordinal(k: usize, count: usize, candidates: usize) -> usize {
    if 2 * k + 1 == count {
        return (candidates - 1) / 2;
    }
    if 2 * k >= count {
        return candidates - 1 - sample_ordinal(count - 1 - k, count, candidates);
    }
    let start = k * candidates / count;
    let end = (k + 1) * candidates / count;
    // 2³²/φ.
    let fraction = (k as u64 * 2_654_435_769) & 0xffff_ffff;
    start + ((fraction * (end - start) as u64) >> 32) as usize
}

/// How many of `candidates` pixels a tile samples: all up to [`MAX_TILE_SAMPLES`], which is even as
/// [`sample_ordinal`] needs.
const fn sample_count(candidates: usize) -> usize {
    if candidates < MAX_TILE_SAMPLES {
        candidates
    } else {
        MAX_TILE_SAMPLES
    }
}

/// The offset of pixel `(x, y)` from the centre of `tile`, doubled, so it is an integer on a tile
/// of any parity and the plane fit's position moments are exact.
fn centred(tile: USizeRect2, x: usize, y: usize) -> IVec2 {
    let axis = |at: usize, min: usize, side: usize| {
        let doubled = i32::try_from(2 * (at - min)).expect("a tile side is below 2^30");
        doubled - i32::try_from(side - 1).expect("a tile side is below 2^30")
    };
    IVec2::new(
        axis(x, tile.min.x, tile.width()),
        axis(y, tile.min.y, tile.height()),
    )
}

impl TileSamples {
    /// Every pixel of `tile`, or [`MAX_TILE_SAMPLES`] of them picked by [`sample_ordinal`], each
    /// with its [`centred`] offset.
    fn collect_tile(&mut self, pixels: &Buffer2<f32>, tile: USizeRect2) {
        let width = pixels.width();
        let tile_width = tile.width();
        let candidates = tile.area();
        let count = sample_count(candidates);
        self.values.reserve_exact(count);
        self.offsets.reserve_exact(count);
        for k in 0..count {
            let ordinal = sample_ordinal(k, count, candidates);
            let (x, y) = (
                tile.min.x + ordinal % tile_width,
                tile.min.y + ordinal / tile_width,
            );
            self.values.push(pixels[y * width + x]);
            self.offsets.push(centred(tile, x, y));
        }
    }

    /// The `unmasked_count` pixels of `tile` that `mask` leaves, or [`MAX_TILE_SAMPLES`] of them
    /// picked by [`sample_ordinal`], each with its [`centred`] offset.
    #[inline]
    fn collect_unmasked(
        &mut self,
        pixels: &Buffer2<f32>,
        mask: &BitBuffer2,
        tile: USizeRect2,
        unmasked_count: usize,
    ) {
        debug_assert_eq!(unmasked_count, count_unmasked_pixels(mask, tile));
        let sample_count = sample_count(unmasked_count);
        if sample_count == 0 {
            return;
        }

        let width = pixels.width();
        let mut next_ordinal = sample_ordinal(0, sample_count, unmasked_count);
        let mut ordinal = 0;
        let mut selected_count = 0;

        for y in tile.min.y..tile.max.y {
            let row_start = y * width;
            let mask_row = mask.row_words(y);
            let mut x = tile.min.x;

            while x < tile.max.x {
                let word_idx = x / 64;
                let bit_offset = x % 64;
                let mask_word = mask_row[word_idx];
                let bits_to_process = (64 - bit_offset).min(tile.max.x - x);
                let mut bits = unmasked_bits(mask_word, bit_offset, bits_to_process);
                while bits != 0 {
                    if ordinal == next_ordinal {
                        let col = x + bits.trailing_zeros() as usize;
                        self.values.push(pixels[row_start + col]);
                        self.offsets.push(centred(tile, col, y));
                        selected_count += 1;
                        if selected_count == sample_count {
                            return;
                        }
                        next_ordinal = sample_ordinal(selected_count, sample_count, unmasked_count);
                    }
                    ordinal += 1;
                    bits &= bits - 1;
                }
                x += bits_to_process;
            }
        }
        unreachable!("unmasked pixel count changed between sampling passes");
    }

    /// The pixels `selection` takes, `candidates` of them, or [`MAX_TILE_SAMPLES`] picked by
    /// [`sample_ordinal`], each with its [`centred`] offset.
    fn collect_eligible(
        &mut self,
        pixels: &Buffer2<f32>,
        selection: &ColorTile<'_>,
        candidates: usize,
    ) {
        let count = sample_count(candidates);
        self.values.reserve_exact(count);
        self.offsets.reserve_exact(count);
        let tile = selection.tile;
        let mut ordinal = 0;
        for y in tile.min.y..tile.max.y {
            for x in tile.min.x..tile.max.x {
                if !selection.takes(USizeVec2::new(x, y)) {
                    continue;
                }
                if self.values.len() < count
                    && ordinal == sample_ordinal(self.values.len(), count, candidates)
                {
                    self.values.push(pixels[(x, y)]);
                    self.offsets.push(centred(tile, x, y));
                }
                ordinal += 1;
            }
        }
        debug_assert_eq!(self.values.len(), count);
    }
}

/// One tile's photosites of one color, and the mask that leaves some of them out.
#[derive(Debug)]
struct ColorTile<'a> {
    mask: Option<&'a BitBuffer2>,
    color: ColorSites,
    tile: USizeRect2,
}

/// A tile's photosites of the color, and how many of those the mask leaves.
#[derive(Debug, Clone, Copy)]
struct EligibleCount {
    eligible: usize,
    unmasked: usize,
}

impl ColorTile<'_> {
    fn count(&self) -> EligibleCount {
        let mut count = EligibleCount {
            eligible: 0,
            unmasked: 0,
        };
        for y in self.tile.min.y..self.tile.max.y {
            for x in self.tile.min.x..self.tile.max.x {
                let pos = USizeVec2::new(x, y);
                if self.color.takes(pos) {
                    count.eligible += 1;
                    count.unmasked += usize::from(!self.masked(pos));
                }
            }
        }
        count
    }

    fn takes(&self, pos: USizeVec2) -> bool {
        self.color.takes(pos) && !self.masked(pos)
    }

    fn masked(&self, pos: USizeVec2) -> bool {
        self.mask.is_some_and(|mask| mask.get_at(pos))
    }
}

#[inline]
fn count_unmasked_pixels(mask: &BitBuffer2, tile: USizeRect2) -> usize {
    let mut count = 0;

    for y in tile.min.y..tile.max.y {
        let mask_row = mask.row_words(y);
        let mut x = tile.min.x;
        while x < tile.max.x {
            let word_idx = x / 64;
            let bit_offset = x % 64;
            let bits_to_process = (64 - bit_offset).min(tile.max.x - x);
            count += unmasked_bits(mask_row[word_idx], bit_offset, bits_to_process).count_ones()
                as usize;
            x += bits_to_process;
        }
    }

    count
}

#[inline]
const fn unmasked_bits(mask_word: u64, bit_offset: usize, bits_to_process: usize) -> u64 {
    let relevant_bits = if bits_to_process == 64 {
        !0
    } else {
        ((1u64 << bits_to_process) - 1) << bit_offset
    };
    (!mask_word & relevant_bits) >> bit_offset
}

#[cfg(test)]
mod tests;
