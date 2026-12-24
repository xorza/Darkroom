//! Defective-pixel detection and correction.
//!
//! **Hot** pixels (abnormally high dark current) come from the master dark: subtract a robust
//! per-color tiled background, then threshold the residual against a robust scale. **Cold/dead**
//! pixels (abnormally low response) come from the master flat via a local-neighbourhood ratio
//! test. Both are corrected by the median of their neighbours under the same filter: the same
//! color, and on a Bayer sensor the same phase, which keeps the CFA pattern for demosaicing and
//! carries no Gr/Gb imbalance into a repair.
//!
//! # Hot pixels (from the dark)
//!
//! - **MAD, not standard deviation:** the standard deviation is pulled by the very outliers being
//!   detected; MAD stays accurate with up to 49% of pixels outliers. σ ≈ 1.4826 × MAD for a
//!   normal distribution (1/Φ⁻¹(0.75)).
//! - **Broad dark structure:** per-color tile skies (each tile's Pearson mode, see [`ColorMesh`])
//!   are bilinearly interpolated into a smooth dark-current model before thresholding, which keeps
//!   isolated pixels and same-color clusters as positive residuals. A pixel the model calls hot is
//!   confirmed against a robust plane through its color's photosites 6 to 8 pixels around it
//!   ([`RingReference`]), so amp glow that curves faster than the tiles, or rises past the outer
//!   ones, does not become a defect.
//! - **Adaptive sampling:** exact medians are slow on full-resolution sensors, so each color
//!   receives up to 100K samples, distributed across its CFA phases and the full sensor rows and
//!   columns.
//! - **Zero MAD:** a perfectly stable master can have zero MAD because its samples occupy one
//!   quantization level. The σ floor follows the RAW ADC step propagated through master-frame
//!   stacking, with floating-point resolution as the fallback when source quantization is unknown.
//!
//! # Cold/dead pixels (from the flat)
//!
//! A *global* threshold cannot find dead pixels in a real flat: vignetting spreads the per-color
//! values so wide that `median − kσ` falls below zero. Instead a pixel is dead when it reads below
//! [`DEAD_PIXEL_FRACTION`] of its local level, which tracks vignetting; dust shadows dim by far less
//! than half. The level is the hot pixels' two: the color's mesh screens, and the ring confirms. A
//! median of the nearest neighbours would not do: in a pair of dead columns most of a pixel's
//! neighbours are dead, and vouch for it.
//!
//! The ring passes over a defect up to about 11 pixels across, and holds past that while under half
//! of its photosites are dead: a block of 14 × 14 fills 75 of the 168 around its centre. The tiles'
//! median filter covers for a tile more than half dead whose neighbours are sound.

pub(crate) mod defect_summary;
pub(crate) mod ring_reference;
pub(crate) mod sampling;
pub(crate) mod sigma_threshold;

use arrayvec::ArrayVec;
use common::{CancelToken, PerWorker, par};
use rayon::prelude::*;

use crate::bg_mesh::color_mesh::ColorMesh;
use crate::bit_buffer2::BitBuffer2;
use crate::calibration::defect_map::defect_summary::{ColorDefects, DefectSummary};
use crate::calibration::defect_map::ring_reference::{RingFrame, RingReference};
use crate::calibration::defect_map::sampling::ColorResiduals;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::error::CalibrationError;
use crate::error::Cancelled;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_lattice::{CfaLattice, Gathered};
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::per_color::PerColor;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::masked_plane::MaskedPlane;
use crate::math::statistics::median_mad::MedianMad;
use crate::math::statistics::spread::Spread;
use common::USize2;

/// A mask of defective pixels: **hot** pixels from a master dark, and **cold/dead** pixels from a
/// master flat.
///
/// The two come from different masters by necessity: a dark has no illumination, so dead pixels
/// read the same near-zero as a normal dark pixel and only show as dark spots in an illuminated
/// flat.
#[derive(Debug, Clone)]
pub(crate) struct DefectMap {
    hot: HotPixels,
    cold_idxs: Vec<usize>,
    /// Every defect, hot or cold, once: what a repair keeps out of its neighbours.
    mask: BitBuffer2,
    /// Pixels set in `mask`; a pixel both hot and dead counts once.
    count: usize,
    /// The positions in `hot`'s lists a dark's scale is fitted on: [`HotPixels::brightest`].
    brightest: Vec<usize>,
    size: USize2,
}

/// The hot pixels of a dark: each one's flat index, and how far it stands above the dark around it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HotPixels {
    pub(crate) idxs: Vec<usize>,
    /// Per index, in the dark's units: its residual over the robust plane through the ring of its
    /// color's photosites, or over the color's mesh background where the ring has too few. Always
    /// positive.
    pub(crate) excess: Vec<f32>,
    /// Per index, in the dark's units: the dark's background noise there, the σ the detection's
    /// cut was a multiple of. Always positive.
    pub(crate) noise: Vec<f32>,
}

impl HotPixels {
    /// Every hot pixel of a master dark of a `cfa_type` sensor, before [`Self::capped`]: fit a robust broad per-color
    /// background, then threshold the residual at `median + kσ` for its CFA color. Per-color keeps
    /// green (50% of Bayer data) from masking red/blue defects.
    ///
    /// # Errors
    ///
    /// [`CalibrationError::Cancelled`] if cancellation is requested before detection completes.
    pub(crate) fn detect(
        image: &CfaImage,
        cfa_type: CfaType,
        sigma_threshold: SigmaThreshold,
        cancel: &CancelToken,
    ) -> Result<Self, CalibrationError> {
        Cancelled::check(cancel)?;

        let data = image.data();
        let size = data.size();
        let sigma_floor = residual_sigma_floor(image);
        let bg = ColorMesh::measure(
            MaskedPlane::from(data),
            &cfa_type,
            BG_TILE_SIZE,
            sigma_floor,
        );
        Cancelled::check(cancel)?;
        let residuals = ColorResiduals {
            data,
            cfa_type,
            bg: &bg,
        };
        let stats = compute_per_color_residual_stats(residuals, sigma_floor);

        // The broad model reads each color's tile skies rather than same-color neighbour medians,
        // so a compact same-color cluster stays an outlier. What it calls hot must also stand as
        // far above the ring's plane, which follows the structure the tiles cannot. A row a task,
        // its worker's ring taken once for the row's pixels.
        let rings = PerWorker::new(RingReference::default);
        let (idxs, (excess, noise)): (Vec<usize>, (Vec<f32>, Vec<f32>)) =
            par::into_iter(0..size.height)
                .flat_map_iter(|y| {
                    let mut ring = rings.get();
                    let (stats, cfa_type, bg) = (&stats, &cfa_type, &bg);
                    (y * size.width..(y + 1) * size.width).filter_map(move |i| {
                        if cancel.is_cancelled() {
                            return None;
                        }
                        let point = size.point_of(i);
                        let color = cfa_type.slot_at(point);
                        let ColorStats { median, sigma } = stats[color];
                        let local = bg.at(color, point);
                        let noise = sigma.max(local.noise);
                        let cut = sigma_threshold.get() * noise;
                        let residual = data[i] - local.sky;
                        if residual <= median + cut {
                            return None;
                        }
                        match ring.at(RingFrame::of(data), cfa_type, point) {
                            Some(level) => {
                                let excess = data[i] - level;
                                (excess > cut).then_some((i, (excess, noise)))
                            }
                            None => Some((i, (residual - median, noise))),
                        }
                    })
                })
                .unzip();

        Cancelled::check(cancel)?;
        Ok(Self {
            idxs,
            excess,
            noise,
        })
    }

    /// The most hot pixels a color of `photosites` keeps: [`MAX_HOT_PERCENT`] of them, at least
    /// [`MIN_HOT_CAP`].
    const fn cap(photosites: usize) -> usize {
        let share = photosites * MAX_HOT_PERCENT / 100;
        if share > MIN_HOT_CAP {
            share
        } else {
            MIN_HOT_CAP
        }
    }

    /// These hot pixels with each color past [`Self::cap`] held to it: the brightest excesses
    /// kept, the first in index order of those tied at the cut.
    pub(crate) fn capped(self, cfa: &CfaType, size: USize2) -> Self {
        let photosites = cfa.photosites_per_color(size);
        let color_of = |idx: usize| cfa.slot_at(size.point_of(idx));
        let mut counts = [0usize; 3];
        for &idx in &self.idxs {
            counts[color_of(idx)] += 1;
        }
        let mut cut = [None; 3];
        for (color, &photosites) in photosites.iter().enumerate() {
            let cap = Self::cap(photosites);
            if counts[color] <= cap {
                continue;
            }
            let mut excesses: Vec<f32> = self
                .idxs
                .iter()
                .zip(&self.excess)
                .filter(|&(&idx, _)| color_of(idx) == color)
                .map(|(_, &excess)| excess)
                .collect();
            let (_, &mut threshold, _) =
                excesses.select_nth_unstable_by(cap - 1, |a, b| b.total_cmp(a));
            let above = excesses
                .iter()
                .filter(|&&excess| excess > threshold)
                .count();
            cut[color] = Some((threshold, cap - above));
        }
        if cut.iter().all(Option::is_none) {
            return self;
        }
        let mut kept = Self::default();
        for ((idx, excess), noise) in self.idxs.into_iter().zip(self.excess).zip(self.noise) {
            let keep = match &mut cut[color_of(idx)] {
                None => true,
                Some((threshold, ties)) => {
                    if excess > *threshold {
                        true
                    } else if excess == *threshold && *ties > 0 {
                        *ties -= 1;
                        true
                    } else {
                        false
                    }
                }
            };
            if keep {
                kept.idxs.push(idx);
                kept.excess.push(excess);
                kept.noise.push(noise);
            }
        }
        kept
    }

    /// The positions, ascending, of the [`MAX_SCALE_PIXELS`] of largest excess, the first of those
    /// tied at the cut; all of them when there are fewer.
    fn brightest(&self) -> Vec<usize> {
        let mut positions: Vec<usize> = (0..self.excess.len()).collect();
        if positions.len() > MAX_SCALE_PIXELS {
            positions.select_nth_unstable_by(MAX_SCALE_PIXELS - 1, |&a, &b| {
                self.excess[b]
                    .total_cmp(&self.excess[a])
                    .then_with(|| a.cmp(&b))
            });
            positions.truncate(MAX_SCALE_PIXELS);
            positions.sort_unstable();
        }
        positions
    }
}

impl DefectMap {
    /// An empty map for a sensor of `size`.
    pub(crate) fn new(size: USize2) -> Self {
        Self {
            hot: HotPixels::default(),
            cold_idxs: Vec::new(),
            mask: BitBuffer2::new_default(size),
            count: 0,
            brightest: Vec::new(),
            size,
        }
    }

    /// A map with these defect lists, or `None` when an index lies outside `size`.
    pub(crate) fn from_lists(size: USize2, hot: HotPixels, cold_idxs: Vec<usize>) -> Option<Self> {
        debug_assert_eq!(hot.idxs.len(), hot.excess.len());
        debug_assert_eq!(hot.idxs.len(), hot.noise.len());
        let pixel_count = size.pixel_count();
        if hot
            .idxs
            .iter()
            .chain(&cold_idxs)
            .any(|&idx| idx >= pixel_count)
        {
            return None;
        }
        let mut map = Self::new(size);
        map.hot = hot;
        map.cold_idxs = cold_idxs;
        map.index();
        Some(map)
    }

    pub(crate) const fn size(&self) -> USize2 {
        self.size
    }

    pub(crate) const fn hot(&self) -> &HotPixels {
        &self.hot
    }

    /// The positions in [`Self::hot`]'s lists of the pixels a dark's scale is fitted on: the
    /// brightest, chosen on the dark alone.
    pub(crate) fn brightest_hot(&self) -> &[usize] {
        &self.brightest
    }

    pub(crate) fn contains(&self, idx: usize) -> bool {
        self.mask.get(idx)
    }

    /// Flat indices of cold/dead pixels.
    pub(crate) fn cold_idxs(&self) -> &[usize] {
        &self.cold_idxs
    }

    /// Resident RAM held by the map.
    pub(crate) const fn ram_bytes(&self) -> usize {
        self.hot.idxs.len() * (size_of::<usize>() + 2 * size_of::<f32>())
            + (self.cold_idxs.len() + self.brightest.len()) * size_of::<usize>()
            + BitBuffer2::heap_bytes(self.mask.size())
    }

    /// How many pixels the map names, in all and per color of `cfa`, the filter of the masters.
    pub(crate) fn summary(&self, cfa: &CfaType) -> DefectSummary {
        let photosites = cfa.photosites_per_color(self.size);
        let mut colors = PerColor::from_fn(cfa, |slot| ColorDefects {
            photosites: photosites[slot],
            ..ColorDefects::default()
        });
        let color_of = |idx: usize| cfa.slot_at(self.size.point_of(idx));
        for &idx in &self.hot.idxs {
            colors.slot_mut(color_of(idx)).hot += 1;
        }
        for (slot, &photosites) in photosites.iter().enumerate() {
            let defects = colors.slot_mut(slot);
            defects.at_hot_cap = defects.hot == HotPixels::cap(photosites);
        }
        for &idx in &self.cold_idxs {
            colors.slot_mut(color_of(idx)).cold += 1;
        }
        self.mask
            .for_each_set(|point| colors.slot_mut(cfa.slot_at(point)).defective += 1);
        DefectSummary {
            hot_pixels: self.hot.idxs.len(),
            cold_pixels: self.cold_idxs.len(),
            defective_pixels: self.count,
            pixels: self.size.pixel_count(),
            colors,
        }
    }

    /// Detect **hot** pixels from a master dark and store them. Calls are chainable with `?`, in
    /// any order. The dark is the map's sensor size, and `cfa_type` that sensor's pattern, which the
    /// dark's own files may not name.
    ///
    /// # Errors
    ///
    /// [`CalibrationError::Cancelled`] if cancellation is requested before detection completes.
    pub(crate) fn detect_hot(
        mut self,
        dark: &CfaImage,
        cfa_type: CfaType,
        sigma_threshold: SigmaThreshold,
        cancel: &CancelToken,
    ) -> Result<Self, CalibrationError> {
        self.assert_size(dark);
        self.hot = HotPixels::detect(dark, cfa_type, sigma_threshold, cancel)?
            .capped(&cfa_type, dark.size());
        self.index();
        Ok(self)
    }

    /// Detect **cold/dead** pixels from a master flat and store them. The flat is the map's
    /// sensor size.
    ///
    /// # Errors
    ///
    /// [`CalibrationError::Cancelled`] if cancellation is requested before detection completes.
    pub(crate) fn detect_cold(
        mut self,
        flat: &CfaImage,
        cancel: &CancelToken,
    ) -> Result<Self, CalibrationError> {
        self.assert_size(flat);
        self.cold_idxs = detect_cold_pixels(flat, cancel)?;
        self.index();
        Ok(self)
    }

    fn assert_size(&self, master: &CfaImage) {
        let size = master.size();
        debug_assert!(
            size == self.size,
            "a {size:?} master cannot feed a defect map for {:?}",
            self.size
        );
    }

    /// Derive the mask, its count and the brightest from the two lists.
    fn index(&mut self) {
        self.mask = BitBuffer2::new_default(self.size);
        for &idx in self.hot.idxs.iter().chain(&self.cold_idxs) {
            self.mask.set(idx, true);
        }
        self.count = self.mask.count_ones();
        self.brightest = self.hot.brightest();
    }

    /// Replace defective pixels on raw CFA data with the median of same-color CFA neighbors, and
    /// flag them [`QualityFlags::DEFECT`] and [`QualityFlags::REPAIRED`]: the value left there is
    /// the neighbours', and a combine with other frames at that pixel can leave it out.
    ///
    /// The image is the map's sensor size, and `unmeasured` its [`CfaImage::unmeasured_mask`],
    /// which the defects join.
    pub(crate) fn correct(&self, image: &mut CfaImage, unmeasured: Option<&mut BitBuffer2>) {
        self.assert_size(image);
        if self.count == 0 {
            return;
        }
        // Every defect and every unmeasured pixel is masked, so each repair draws only on measured
        // neighbours: a clustered defect cannot pull a bad value into a neighbour's median, and
        // the repairs, which read none of each other, are gathered in parallel. A pixel in both
        // lists is repaired twice to the same value.
        let mask = match unmeasured {
            Some(unmeasured) => {
                unmeasured.or_with(&self.mask);
                &*unmeasured
            }
            None => &self.mask,
        };
        let lattice = CfaLattice::new(&image.cfa_type());
        let plane = MaskedPlane {
            pixels: image.data(),
            mask: Some(mask),
        };
        let gathered = PerWorker::new(Gathered::default);
        // A defect whose every neighbour is masked keeps its value and what bounds it, and is not
        // marked repaired.
        let (repaired, values): (Vec<usize>, Vec<f32>) =
            par::chunks(&self.hot.idxs, REPAIRS_PER_TASK)
                .chain(par::chunks(&self.cold_idxs, REPAIRS_PER_TASK))
                .flat_map_iter(|idxs| {
                    let mut scratch = gathered.get();
                    let lattice = &lattice;
                    idxs.iter().filter_map(move |&idx| {
                        let value = lattice.median(plane, self.size.point_of(idx), &mut scratch)?;
                        Some((idx, value))
                    })
                })
                .unzip();
        let data = image.data_mut();
        for (&idx, value) in repaired.iter().zip(values) {
            data[idx] = value;
        }
        for idxs in [&self.hot.idxs, &self.cold_idxs] {
            image.add_flags_at(QualityFlags::DEFECT, idxs);
        }
        image.mark_repaired(QualityFlags::default(), &repaired);
    }
}

/// The most hot pixels a color keeps, as a share of its photosites: 1%, the share Siril's cosmetic
/// correction flags in red. A dark of many frames measures its σ so finely that a fixed multiple of
/// it reaches into the dark current's own spread; past this share the cut rises to the excess that
/// keeps it, the brightest, which a dark-scale fit and a repair want most.
const MAX_HOT_PERCENT: usize = 1;
/// The least cap a color takes: a share of a crop of a few thousand photosites would cap a handful
/// of pixels. Every sensor of a megapixel and up caps at its share.
const MIN_HOT_CAP: usize = 64;

/// The most hot pixels a dark's scale is fitted on. The fit weighs a pixel by its excess squared,
/// so the brightest hold nearly all of what a color's cap keeps, at a fifteenth of the rings on a
/// sensor of 24 megapixels.
const MAX_SCALE_PIXELS: usize = 16_384;

/// The repairs one task gathers: enough that taking the worker's scratch costs nothing beside them.
const REPAIRS_PER_TASK: usize = 1024;

const MAX_MEDIAN_SAMPLES: usize = 100_000;

/// The tile size of a master's broad per-color background: enough Bayer red/blue samples for a
/// robust median, much smaller than sensor-scale gradients, vignetting and amp glow.
const BG_TILE_SIZE: usize = 64;

/// `1 / Φ⁻¹(0.99)`: the 1st percentile of `N(m, σ)` lies `Φ⁻¹(0.99)·σ` below `m`, so this turns
/// that distance back into σ.
const LOWER_RESIDUAL_P1_TO_SIGMA: f32 = 0.429_858_32;
// Five expected tail samples keep one sparse defect from defining the scale on tiny images.
const MIN_TAIL_SCALE_SAMPLES: usize = 500;

/// A flat pixel reading below this fraction of its color's local level is dead. 0.5 sits well
/// below vignetting and dust shadows, which dim by far less.
const DEAD_PIXEL_FRACTION: f32 = 0.5;

fn residual_sigma_floor(image: &CfaImage) -> f32 {
    if let Some(sigma) = image
        .metadata
        .derived
        .quantization_sigma()
        .filter(|sigma| sigma.is_finite() && *sigma > 0.0)
    {
        return sigma;
    }
    // The smallest difference the frame's samples can even represent at its own magnitude.
    let magnitude = par::iter(image.data())
        .map(|value| value.abs())
        .reduce(|| 0.0, f32::max);
    Spread::resolution(magnitude)
}

/// Flag cold/dead pixels in a master flat: those below [`DEAD_PIXEL_FRACTION`] of their color's
/// mesh, and of the plane through the ring around them where the flat holds one.
fn detect_cold_pixels(
    image: &CfaImage,
    cancel: &CancelToken,
) -> Result<Vec<usize>, CalibrationError> {
    Cancelled::check(cancel)?;

    let data = image.data();
    let size = data.size();
    let cfa_type = image.cfa_type();
    // Its noise is not read, so nothing floors it.
    let bg = ColorMesh::measure(MaskedPlane::from(data), &cfa_type, BG_TILE_SIZE, 0.0);

    // A row a task, its worker's ring taken once for the row's pixels.
    let rings = PerWorker::new(RingReference::default);
    let idxs = par::into_iter(0..size.height)
        .flat_map_iter(|y| {
            let mut ring = rings.get();
            let (cfa_type, bg) = (&cfa_type, &bg);
            (y * size.width..(y + 1) * size.width).filter(move |&i| {
                if cancel.is_cancelled() {
                    return false;
                }
                let point = size.point_of(i);
                let dead_beside = |level: f32| data[i] < DEAD_PIXEL_FRACTION * level;
                dead_beside(bg.at(cfa_type.slot_at(point), point).sky)
                    && ring
                        .at(RingFrame::of(data), cfa_type, point)
                        .is_none_or(dead_beside)
            })
        })
        .collect();

    Cancelled::check(cancel)?;
    Ok(idxs)
}

/// Per-CFA-color robust residual statistics used to threshold hot pixels.
#[derive(Debug, Clone, Copy)]
struct ColorStats {
    /// Median residual for the color (the hot-detection center).
    median: f32,
    /// Robust σ from MAD and the lower residual tail, resolution-floored. No samples gives `∞`.
    sigma: f32,
}

/// Per-CFA-color robust background-subtracted stats, indexed by color (0=R/mono, 1=G, 2=B).
///
/// `sigma` takes the larger of MAD and the Gaussian-calibrated distance from the median down to the
/// 1st residual percentile. The latter keeps broad model error and column structure, which spread
/// a residual both ways, out of the defect tail; a hot pixel only reads high, so the lower tail
/// holds none of them whatever their density. (The upper tail falls inside the defects once they
/// pass 1% of a color, as on an uncooled sensor's dark.) It is floored at the master image's
/// quantization/numeric resolution so a zero-MAD plateau does not turn every representable
/// deviation into a defect. A color with no samples gets `sigma = ∞` so it never flags.
fn compute_per_color_residual_stats(
    residuals: ColorResiduals<'_>,
    sigma_floor: f32,
) -> ArrayVec<ColorStats, 3> {
    let color_count = residuals.cfa_type.color_count();
    let mut stats = ArrayVec::new();

    for color in 0..color_count {
        let mut samples = residuals.samples(color);

        if samples.is_empty() {
            stats.push(ColorStats {
                median: 0.0,
                sigma: f32::INFINITY,
            });
            continue;
        }

        let lower_tail = (samples.len() >= MIN_TAIL_SCALE_SAMPLES).then(|| {
            let p1_idx = (samples.len() - 1) / 100;
            *samples.select_nth_unstable_by(p1_idx, f32::total_cmp).1
        });
        let residual = MedianMad::of_mut(&mut samples);
        let MedianMad { median, mad, .. } = residual;
        let tail_sigma = lower_tail.map_or(0.0, |p1| (median - p1) * LOWER_RESIDUAL_P1_TO_SIGMA);
        let sigma = residual.sigma().max(tail_sigma).max(sigma_floor);

        tracing::debug!(
            "Defect residual stats color={color}: median={median:.6}, MAD={mad:.6}, \
             tail_sigma={tail_sigma:.6}, floor={sigma_floor:.6}, sigma={sigma:.6}"
        );
        stats.push(ColorStats { median, sigma });
    }

    stats
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
