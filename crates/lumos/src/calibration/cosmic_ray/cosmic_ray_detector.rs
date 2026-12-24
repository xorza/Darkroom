//! [`CosmicRayDetector`]: single-frame cosmic-ray rejection, its working set kept across frames.

use common::{PerWorker, par};
use glam::USizeVec2;
use rayon::prelude::*;

use crate::bg_mesh::color_mesh::ColorMesh;
use crate::bit_buffer2::BitBuffer2;
use crate::calibration::cosmic_ray::cosmic_ray_config::CosmicRayConfig;
use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::calibration::cosmic_ray::hit_growth::HitGrowth;
use crate::calibration::cosmic_ray::kept_out::KeptOut;
use crate::calibration::cosmic_ray::lattice::Lattice;
use crate::calibration::cosmic_ray::mosaic_view::MosaicView;
use crate::calibration::cosmic_ray::noise_model::{NoiseModel, PixelBgs};
use crate::calibration::cosmic_ray::pixel_repair::{PixelRepair, Replacement};
use crate::calibration::cosmic_ray::significance::{BAND_ROWS, BandScratch, Significance};
use crate::calibration::cosmic_ray::{BG_TILE_SIZE, FINE_STRUCTURE_SIGMA_FLOOR};
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::masked_plane::MaskedPlane;

/// The steps a repaired pixel moves the figures of its grid within: `S'` by `median₅(S)`'s 2 and
/// `median₅(I)`'s 2, and `F` by `median₇`'s 3 and `median₃`'s 1.
const REPAIR_REACH: usize = 4;

/// The masks a detector keeps, of a frame's size.
const DETECTOR_MASKS: usize = 2;

/// Detects and in-paints cosmic rays in calibrated mosaics one at a time, keeping its masks and
/// scratch between frames.
#[derive(Debug)]
pub(crate) struct CosmicRayDetector {
    /// The pixels a pass has to judge.
    candidates: BitBuffer2,
    /// Every pixel in-painted so far.
    found: BitBuffer2,
    bands: PerWorker<BandScratch>,
}

impl CosmicRayDetector {
    pub(crate) fn new() -> Self {
        Self {
            candidates: BitBuffer2::empty(),
            found: BitBuffer2::empty(),
            bands: PerWorker::default(),
        }
    }

    /// The bytes a detection over a `lattice` allocates beside the mosaic, `workers` at work on it,
    /// but for the lists of its hits.
    pub(super) const fn heap_bytes(lattice: Lattice, workers: usize) -> usize {
        DETECTOR_MASKS * BitBuffer2::heap_bytes(lattice.size)
            + (workers + 1) * BandScratch::heap_bytes(lattice)
    }

    /// Detect and in-paint cosmic rays in `image`, in place, under `config`, and flag every
    /// in-painted pixel [`QualityFlags::COSMIC_RAY`] and [`QualityFlags::REPAIRED`]. Saturated star
    /// cores and pixels with no measurement are kept out of detection, the background and every
    /// in-paint's sources, as [`KeptOut`] says. Returns the number of pixels corrected, or an
    /// error with the frame untouched, for an X-Trans mosaic or when the parametric noise model
    /// needs an ADC step or a pedestal the frame does not record.
    pub(crate) fn reject(
        &mut self,
        image: &mut CfaImage,
        config: &CosmicRayConfig,
    ) -> Result<usize, CosmicRayError> {
        let cfa_type = image.cfa_type();
        let size = image.data().size();
        let lattice = Lattice::of(&cfa_type, size)?;
        let noise = NoiseModel::resolve(&config.noise, &image.metadata)?;
        let kept_out = KeptOut::of(image.data(), image.flags());
        let never_flagged = kept_out.as_ref().map(|kept_out| &kept_out.never_flagged);
        // Measured once, before any repair: a hit spoils a tile's statistics no more than a star
        // does, and the mesh's clip and median filter keep both out.
        let mesh = ColorMesh::measure(
            MaskedPlane {
                pixels: image.data(),
                mask: never_flagged,
            },
            &cfa_type,
            BG_TILE_SIZE,
            image.metadata.derived.quantization_sigma().unwrap_or(0.0),
        );
        let edit = image.data_mut_with_gain();
        let bgs = PixelBgs {
            mesh: &mesh,
            flat_gain: edit.flat_gain.map(|gain| &**gain),
        };
        let Self {
            candidates,
            found,
            bands,
        } = self;
        candidates.clear_to(size);
        found.clear_to(size);
        for pass in 1..=config.max_iterations {
            let view = MosaicView {
                data: edit.data,
                cfa_type,
                lattice,
                noise,
                bgs,
            };
            let detection = DetectionPass {
                view,
                config,
                found,
                never_flagged,
                bands,
            };
            if pass == 1 {
                detection.scan(candidates);
            }
            let hits = detection.hits(candidates);
            if hits.is_empty() {
                break;
            }
            for hit in hits {
                found.set_at(hit, true);
            }
            let repaired = PixelRepair {
                view,
                flagged: found,
                unread: kept_out.as_ref().map(|kept_out| &kept_out.unread),
            }
            .replacements();
            for &Replacement { pos, value } in &repaired {
                edit.data[size.idx_of(pos)] = value;
            }
            if pass == config.max_iterations {
                break;
            }
            // Only where a repair moved a figure, or a neighbour a star is told by, can a pixel that
            // was no hit be one now.
            candidates.clear_to(size);
            for &Replacement { pos, .. } in &repaired {
                let mosaic = Lattice { size, step: 1 };
                for at in lattice
                    .box_about(pos, REPAIR_REACH)
                    .chain(mosaic.box_about(pos, 1))
                {
                    candidates.set_at(at, true);
                }
            }
        }
        let count = found.count_ones();
        if count > 0 {
            let mut idxs = Vec::with_capacity(count);
            found.for_each_set(|pos| idxs.push(size.idx_of(pos)));
            image.mark_repaired(QualityFlags::COSMIC_RAY, &idxs);
        }
        Ok(count)
    }
}

/// One pass over a frame as the last one left it. Every color is judged before any is repaired.
#[derive(Debug)]
struct DetectionPass<'a> {
    view: MosaicView<'a>,
    config: &'a CosmicRayConfig,
    found: &'a BitBuffer2,
    never_flagged: Option<&'a BitBuffer2>,
    bands: &'a PerWorker<BandScratch>,
}

impl DetectionPass<'_> {
    /// Into `candidates`, every pixel whose Laplacian could pass at the least noise of its row.
    fn scan(&self, candidates: &mut BitBuffer2) {
        let least = self.least_laplacian();
        candidates
            .par_rows_mut()
            .enumerate()
            .for_each(|(y, words)| {
                let bound = least * self.view.noise_floor(y);
                let mut scratch = self.bands.get();
                let laplacian = scratch.row(self.view.lattice.size.width);
                self.view.laplacian_row(y, laplacian);
                for (word, values) in words.iter_mut().zip(laplacian.chunks(64)) {
                    // Most words hold no candidate, and the count runs as vectors.
                    let above = values.iter().map(|&value| u32::from(value > bound));
                    if above.sum::<u32>() > 0 {
                        *word = values.iter().enumerate().fold(0, |bits, (bit, &value)| {
                            bits | (u64::from(value > bound) << bit)
                        });
                    }
                }
            });
    }

    /// The noises `L⁺` has to reach before `S'` can pass: `N` is at least the local σ and
    /// `median₅(S)` at least 0, so `S' ≤ L⁺/(2σ)`. A little less, for the roundings of `N`.
    fn least_laplacian(&self) -> f32 {
        2.0 * self.config.detection_sigma * (1.0 - 1e-6)
    }

    /// The pixels among `candidates` that are hits, and those their hits grow into, one that
    /// several reach more than once.
    fn hits(&self, candidates: &BitBuffer2) -> Vec<USizeVec2> {
        let height = self.view.lattice.size.height;
        par::into_iter(0..height.div_ceil(BAND_ROWS))
            .flat_map_iter(|band| {
                let rows = band * BAND_ROWS..((band + 1) * BAND_ROWS).min(height);
                let mut hits = Vec::new();
                let mut scratch = self.bands.get();
                let mut significance = Significance::over(self.view, &rows, &mut scratch);
                candidates.for_each_set_in(rows, |pos| {
                    if self.is_hit(pos, &mut significance) {
                        self.grow(pos, &mut significance, &mut hits);
                    }
                });
                hits
            })
            .collect()
    }

    /// Whether `pos` is a hit, as astroscrappy tells one: `S' > detection_sigma` **and** the
    /// contrast to the fine structure `S' > contrast_limit·(F/N)`. Then that it is no star
    /// ([`MosaicView::is_star`]), which on a mosaic the contrast cannot tell: two pixels of one
    /// color are two apart, and `median₃` erases a sharp star there as it does a hit.
    ///
    /// The contrast is van Dokkum's `L⁺/F > contrast_limit` in astroscrappy's noise-normalized
    /// form: `S'` against `contrast_limit·(F/N)` puts `F` in the units of `S'`, so the default
    /// carries the same star-core protection as astroscrappy/ccdproc; raw `L⁺ > contrast_limit·F`
    /// is ~2× more aggressive.
    fn is_hit(&self, pos: USizeVec2, significance: &mut Significance<'_>) -> bool {
        let Self { view, config, .. } = self;
        if !self.takes(pos)
            || view.laplacian(pos) <= self.least_laplacian() * view.bg(pos).local.noise
        {
            return false;
        }
        let value = significance.at(pos);
        value > config.detection_sigma
            && value
                > config.contrast_limit
                    * significance
                        .fine_structure(pos)
                        .max(FINE_STRUCTURE_SIGMA_FLOOR)
            && !view.is_star(pos)
    }

    fn grow(&self, hit: USizeVec2, significance: &mut Significance<'_>, hits: &mut Vec<USizeVec2>) {
        HitGrowth {
            lattice: self.view.lattice,
            inner: self.config.detection_sigma,
            outer: self.config.detection_sigma * self.config.growth_fraction,
        }
        .of(
            hit,
            |at| self.takes(at).then(|| significance.at(at)),
            |at| hits.push(at),
        );
    }

    /// Whether a pass may flag `pos`: not found before, nor kept out, as astroscrappy's `goodpix`.
    fn takes(&self, pos: USizeVec2) -> bool {
        !self.found.get_at(pos) && self.never_flagged.is_none_or(|never| !never.get_at(pos))
    }
}
