//! [`MeasuredSet`]: a stored set with the norms its combine applies, and the pass that gathers and
//! reduces every pixel of it.

pub(super) mod band_medians;
mod chunk_gather;
mod chunk_reducer;
mod combine_pass;
pub(super) mod combine_scratch;
pub(super) mod frame_weights;
pub(super) mod normalized_stats;
mod output_planes;
pub(super) mod quantization;
mod row_tallies;
pub(super) mod sample_noise;
pub(crate) mod trail_masks;

use std::array;

use common::{Buffer2, par};
use imaginarium::PlanarImage;

use crate::combine::combined::{FrameTerms, SlotTerms};
use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::combine_pass::{CombinePass, TrailStep};
use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::normalized_stats::NormalizedStats;
use crate::combine::measured_set::output_planes::OutputPlanes;
use crate::combine::measured_set::sample_noise::SampleNoise;
use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::norm_fit::NormFit;
use crate::combine::planned_combine::CombineCost;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stored_set::StoredSet;
use crate::frame::capture_conditions::{self, CaptureConditions};
use crate::frame::frame_norm::{FrameNorm, GainSource, SlotNorm};
use crate::frame::frame_stats::FrameStats;
use crate::frame_store::stored_layout::StoredLayout;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::stack_record::{self, StackRecord};
use crate::image::quality_map::QualityMap;
use crate::memory::memory_stage::MemoryStage;
use crate::stack_product::StackProduct;
use crate::stack_product::coverage::Coverage;
use crate::stack_product::quality_planes::QualityPlanes;
use crate::stack_product::run_report::{CombineReport, MemoryReport, RunReport};
use crate::stack_product::weight_plane::{WeightKind, WeightPlane};

/// Channel-shaped result of one combine pass. A plane is `None` when [`QualityPlanes`] did not
/// ask for it.
#[derive(Debug)]
pub(super) struct CombineOutput {
    pixels: PlanarImage,
    /// The share of frames gathered at each pixel, when coverage was asked for: measured where
    /// some frame carries frame quality, one plane or one per channel when a frame is gathered by
    /// each channel's own rule, and [`Coverage::Full`] otherwise.
    coverage: Option<Coverage>,
    weight: Option<WeightPlane>,
    inverse_variance: Option<PlanarImage>,
    dispersion: Option<PlanarImage>,
    /// The stack's flags, for a frame set where a frame carries flags or is not gathered at every
    /// pixel — see [`MeasuredSet::flag_plane`]: `NO_DATA` where no frame reached a pixel,
    /// `SATURATED` where a sample its value is made of was.
    flags: Option<Buffer2<u8>>,
    /// The samples left out on a trail, where trails grow.
    pub(super) trails: Option<TrailMasks>,
    report: RunReport,
}

/// What a combine pass reduces each pixel to, what it gathers beside the samples, and how many
/// samples it keeps at the least.
#[derive(Debug, Clone, Copy)]
pub(super) struct CombineRequest<'a> {
    pub(super) combine: Combine,
    /// Per-frame weights; `None` weighs every frame equally.
    pub(super) weights: Option<&'a FrameWeights>,
    pub(super) planes: QualityPlanes,
    pub(super) min_survivors: usize,
    /// The frames' noise, for a reducer that measures a spread or a variance; `None` gathers no
    /// noise.
    pub(super) noise: Option<&'a SampleNoise>,
}

/// The frames feeding one combine, and the norms that put them on one scale.
#[derive(Debug)]
pub(super) struct MeasuredSet {
    pub(super) set: StoredSet,
    /// How the frames' per-slot figures index a pixel: by channel, or by color of a mosaic.
    pub(super) slots: Slots,
    /// Each frame's map onto the common scale; `None` when every frame is combined as it stands.
    pub(super) norms: Option<Vec<FrameNorm>>,
}

impl MeasuredSet {
    /// `set`, its norms measured under `normalization`.
    pub(super) fn new(set: StoredSet, normalization: Normalization) -> Result<Self, StackError> {
        let slots = Slots::of_frames(set.frames(), set.desc());
        let norms = NormFit {
            frames: set.frames(),
            reference: set.reference(),
            domain: set.domain(),
            slots,
            cancel: set.cancel(),
        }
        .norms(normalization)?;
        Ok(Self { set, slots, norms })
    }

    /// Each frame's source statistics, with the norm that carries them into the combine's units.
    pub(super) fn normalized(&self) -> NormalizedStats<'_, impl Iterator<Item = &FrameStats>> {
        NormalizedStats {
            stats: self.set.frames().iter().map(|frame| &frame.admitted.stats),
            norms: self.norms.as_deref(),
            slots: self.slots,
        }
    }

    /// The weights `weighting` asks for, or `None` for equal ones.
    ///
    /// # Errors
    /// [`StackError::NoNoiseToWeigh`] for a frame with no measured noise, and
    /// [`StackError::UnknownFwhm`] for one of no measured width where the width weighs.
    pub(super) fn weights(&self, weighting: Weighting) -> Result<Option<FrameWeights>, StackError> {
        let noise = || FrameWeights::inverse_variance(self.normalized());
        Ok(match weighting {
            Weighting::Equal => None,
            Weighting::Noise => Some(noise()?),
            Weighting::PointSource => Some(noise()?.over_widths(&self.widths()?)),
        })
    }

    /// How each frame is taken under `weights`, equal ones for `None`.
    pub(super) fn terms(&self, weights: Option<&FrameWeights>) -> Vec<FrameTerms> {
        let frames = self.set.frames().iter().enumerate();
        frames
            .map(|(idx, frame)| FrameTerms {
                slots: (0..self.slots.count())
                    .map(|slot| SlotTerms {
                        norm: self
                            .norms
                            .as_ref()
                            .map_or(SlotNorm::IDENTITY, |norms| norms[idx].slots[slot]),
                        weight: weights.map_or(1.0, |weights| weights.weight(idx, slot)),
                        noise: frame.admitted.stats.ccd_noise(slot),
                    })
                    .collect(),
                pixel_area: frame.pixel_area,
            })
            .collect()
    }

    /// Each frame's FWHM over the reference's.
    fn widths(&self) -> Result<Vec<f32>, StackError> {
        let frames = self.set.frames();
        let fwhm = |idx: usize| {
            frames[idx]
                .median_fwhm
                .ok_or(StackError::UnknownFwhm { idx })
        };
        let reference = fwhm(self.set.reference())?;
        (0..frames.len())
            .map(|idx| Ok(fwhm(idx)? / reference))
            .collect()
    }

    /// The header of the stack: the reference's, with what the frames share of what each states,
    /// the first one's dates, and the record of them all. The gain is the stack's own to state.
    fn header(&self) -> ObservationHeader {
        let frames = self.set.frames();
        let conditions =
            CaptureConditions::shared(frames.iter().map(|frame| frame.admitted.facts.conditions));
        let headers = || frames.iter().map(|frame| &frame.image.metadata.header);
        let first = |date: fn(&ObservationHeader) -> Option<&str>| {
            stack_record::earliest(headers().map(date)).map(str::to_owned)
        };
        ObservationHeader {
            date_obs: first(|header| header.date_obs.as_deref()),
            date_local: first(|header| header.date_local.as_deref()),
            exposure_time: conditions.exposure_time,
            ccd_temp: conditions.ccd_temp,
            camera_temp: conditions.camera_temp,
            gain: conditions.setting.gain,
            iso: conditions.setting.iso,
            offset: conditions.setting.offset,
            xbinning: conditions.setting.xbinning,
            ybinning: conditions.setting.ybinning,
            filter: capture_conditions::agreed(headers().map(|header| header.filter.as_deref()))
                .map(str::to_owned),
            airmass: capture_conditions::agreed(headers().map(|header| header.airmass)),
            egain: None,
            stack: Some(StackRecord::of(headers())),
            ..self.set.metadata().header.clone()
        }
    }

    /// Assemble the combined image, geometric coverage, and per-channel survivor quality.
    /// `electrons_per_unit` is what a unit of the image holds, where that is known.
    pub(super) fn finish_product(
        &self,
        combined: CombineOutput,
        quantization_sigma: Option<f32>,
        electrons_per_unit: Option<f64>,
    ) -> StackProduct {
        let CombineOutput {
            pixels,
            coverage,
            weight,
            inverse_variance: inverse_variance_pixels,
            dispersion: dispersion_pixels,
            flags,
            trails: _,
            report,
        } = combined;
        let frames = self.set.frames();
        // Every frame carries the first one's pattern: `SetFacts` held them to it.
        let cfa_type = frames[0].admitted.facts.cfa_type;
        // Every saturated sample of the stack is flagged only when every frame's was.
        let saturation_flagged = frames
            .iter()
            .all(|frame| frame.admitted.facts.saturation_flagged);
        let dark_comparison = frames
            .iter()
            .filter_map(|frame| frame.admitted.facts.dark_comparison)
            .reduce(DarkComparison::union);
        // The reference frame's facts with the combine's own quantization σ, saturation record, dark
        // comparison and domain, and no mosaic noise: what the reference's decoder and demosaic
        // recorded describes one frame, not the stack. A master carries no flat gain.
        let mut facts = self
            .set
            .metadata()
            .derived
            .clone()
            .rebuild()
            .quantization_sigma(quantization_sigma)
            .mosaic_noise(None)
            .saturation_flagged(saturation_flagged)
            .dark_comparison(dark_comparison);
        if let Some(domain) = self.set.domain() {
            facts = facts.domain(domain.clone());
        }
        let mut image = LinearImage::new(
            pixels,
            flags.and_then(PixelFlags::from_bytes),
            ImageMetadata {
                header: self.header(),
                derived: facts.build(),
            },
        );
        image.metadata.state_stack_gain(electrons_per_unit);
        StackProduct {
            image,
            coverage,
            weight,
            inverse_variance: inverse_variance_pixels.map(QualityMap::from),
            dispersion: dispersion_pixels.map(QualityMap::from),
            cfa_type,
            report,
        }
    }

    /// [`CombineReport::aperture_variance_ratio`] of these frames: the largest any has, where they
    /// came from different mosaics.
    fn aperture_variance_ratio(&self) -> Option<[f32; 3]> {
        self.set
            .frames()
            .iter()
            .filter_map(|frame| frame.admitted.facts.photosite_shares)
            .map(|shares| shares.map(f32::recip))
            .reduce(|largest, ratio| array::from_fn(|channel| largest[channel].max(ratio[channel])))
    }

    /// The combine: for each output pixel, gather the frames that cover it, reduce them as the
    /// request's [`Combine`] says, and write the value plus whichever [`QualityPlanes`] were
    /// requested.
    /// Under growing trails the chunks that hold one are combined again without the samples on it.
    pub(super) fn process_chunked(&self, request: CombineRequest<'_>) -> CombineOutput {
        let CombineRequest {
            combine,
            weights,
            planes,
            noise,
            ..
        } = request;
        debug_assert!(noise.is_none_or(|noise| noise.slots() == self.slots));
        let set = &self.set;
        let desc = set.desc();
        let chunking = set.chunk_rows(self.combine_stage(combine, planes));
        let mut pass = CombinePass::new(self, request, chunking.units);
        let trails = match combine.trails() {
            None => {
                pass.walk(TrailStep::None);
                None
            }
            Some(growth) => {
                let mut trails = TrailMasks::new(desc.size(), set.frames().len());
                pass.walk(TrailStep::Mark(&mut trails));
                trails.grow(growth, set.cancel());
                pass.walk(TrailStep::LeaveOut(&trails));
                Some(trails)
            }
        };
        let tallies = pass.tallies();
        let CombinePass {
            pixels,
            planes:
                OutputPlanes {
                    coverage,
                    weight,
                    inverse_variance,
                    dispersion,
                    flags,
                },
            ..
        } = pass;
        CombineOutput {
            pixels,
            coverage: planes.coverage.then(|| {
                coverage.map_or(Coverage::Full, |pixels| {
                    Coverage::PerPixel(QualityMap::from(pixels))
                })
            }),
            weight: weight.map(|pixels| WeightPlane {
                map: QualityMap::from(pixels),
                kind: weights.map_or(WeightKind::Count, FrameWeights::kind),
            }),
            inverse_variance,
            dispersion,
            flags,
            trails,
            report: RunReport {
                combine: CombineReport {
                    excluded_samples: tallies.excluded,
                    kept_flagged_samples: tallies.kept,
                    rejected_low: tallies.rejected.low as u64,
                    rejected_high: tallies.rejected.high as u64,
                    trail_samples: tallies.trail_samples,
                    small_n_fallback_pixels: tallies.small_n_fallback_pixels,
                    pixel_gain_frames: self.frames_scaled_by(GainSource::Pixels),
                    assumed_gain_frames: self.frames_scaled_by(GainSource::Assumed),
                    variance_bg_only: planes.inverse_variance
                        && noise.is_some_and(|noise| noise.first_without_gain().is_some()),
                    aperture_variance_ratio: self.aperture_variance_ratio(),
                },
                memory: MemoryReport {
                    spilled_frames: set.spilled_frames() as u64,
                    parked_lights: 0,
                    overcommit_bytes: chunking.overcommit_bytes,
                    planned_peak_bytes: set.tier().planned_peak_bytes(),
                },
                calibration: None,
                drizzle: None,
            },
        }
    }

    fn frames_scaled_by(&self, source: GainSource) -> u64 {
        let norms = self.norms.iter().flatten();
        norms.filter(|norm| norm.source == source).count() as u64
    }

    /// Whether the combine writes the coverage `planes` asks for: when some frame carries quality,
    /// without which every pixel is wholly covered, which one number says as well as a plane of
    /// `1.0`.
    fn covers_partly(&self, planes: QualityPlanes) -> bool {
        planes.coverage
            && self
                .set
                .frames()
                .iter()
                .any(|frame| !frame.quality.is_none())
    }

    /// Whether the combine writes a flag plane: when a frame carries flags, whose saturation the
    /// stack keeps, or carries frame quality, which can leave a pixel no frame reached.
    fn flag_plane(&self) -> bool {
        self.set
            .frames()
            .iter()
            .any(|frame| frame.flags().is_some() || !frame.quality.is_none())
    }

    /// Whether `combine` reads the image around a pixel of this set. A mosaic's neighbours are of
    /// other colors, whose levels say nothing of its structure.
    fn reads_structure(&self, combine: Combine) -> bool {
        combine.reads_structure() && self.slots.mosaic().is_none()
    }

    /// `combine` as a stage of rows: the [`CombineCost`] of the frames' layouts, the coverage
    /// planes when any are gathered, the flag plane when the combine writes one, what a clip that
    /// knows the image's structure reads around each pixel, and the masks of growing trails.
    fn combine_stage(&self, combine: Combine, planes: QualityPlanes) -> MemoryStage {
        let frames = self.set.frames();
        CombineCost {
            desc: self.set.desc(),
            quality: planes,
            coverage_planes: usize::from(self.covers_partly(planes)),
            flag_planes: usize::from(self.flag_plane()),
            frame_pixel_bytes: frames
                .iter()
                .map(|frame| StoredLayout::of(frame).pixel_bytes())
                .sum(),
            frame_count: frames.len(),
            structure: self.reads_structure(combine),
            trails: combine.trails().is_some(),
            // The pool the combine leases from holds one scratch for each worker of the pool it
            // runs on.
            workers: par::threads(),
        }
        .stage(0)
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::combine::measured_set::MeasuredSet;
    use crate::combine::normalization::Normalization;
    use crate::combine::stack_frame::StackFrame;
    use crate::combine::stored_set::StoredSet;
    use crate::image::frame::{Frame, Samples};
    use crate::progress::progress_monitor::ProgressMonitor;

    impl MeasuredSet {
        /// [`StoredSet::from_images`], measured under `normalization`.
        pub(crate) fn from_images<S: Samples>(
            images: Vec<Frame<S>>,
            normalization: Normalization,
        ) -> Self {
            Self::new(StoredSet::from_images(images), normalization)
                .expect("test images can be normalized")
        }

        /// The set [`StackConfig::stack_images`](crate::StackConfig::stack_images) makes of
        /// `frames`, measured under `normalization`.
        pub(crate) fn from_frames(frames: Vec<StackFrame>, normalization: Normalization) -> Self {
            let set = StoredSet::of_images(frames, ProgressMonitor::unattended())
                .expect("test frames agree");
            Self::new(set, normalization).expect("test frames can be normalized")
        }
    }
}

#[cfg(test)]
mod tests;
