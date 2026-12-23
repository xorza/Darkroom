//! [`MeasuredSet`]: a stored set with the norms its combine applies, and the pass that gathers and
//! reduces every pixel of it.

mod chunk_gather;
mod chunk_reducer;
pub(super) mod combine_scratch;
pub(super) mod frame_weights;
pub(super) mod median_rows;
pub(super) mod normalized_stats;
mod output_planes;
pub(super) mod quantization;
mod row_tallies;
pub(super) mod sample_noise;

use common::{Buffer2, par};
use imaginarium::{ChannelLayout, PlanarImage};

use crate::combine::error::StackError;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::chunk_gather::ChunkGather;
use crate::combine::measured_set::chunk_reducer::ChunkReducer;
use crate::combine::measured_set::combine_scratch::CombineScratch;
use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::median_rows::MedianRows;
use crate::combine::measured_set::normalized_stats::NormalizedStats;
use crate::combine::measured_set::output_planes::{OutputPlanes, QualityRows};
use crate::combine::measured_set::row_tallies::RowTallies;
use crate::combine::measured_set::sample_noise::SampleNoise;
use crate::combine::normalization::Normalization;
use crate::combine::normalization::norm_fit::NormFit;
use crate::combine::planned_combine::CombineCost;
use crate::combine::reducer::lane_reducer::LaneReducer;
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stored_set::StoredSet;
use crate::frame::capture_conditions::CaptureConditions;
use crate::frame::frame_norm::{FrameNorm, GainSource};
use crate::frame::frame_stats::FrameStats;
use crate::frame_store::stored_layout::StoredLayout;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flat_gain::{GainGrid, GainRows};
use crate::image::linear_image::LinearImage;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::quality_map::QualityMap;
use crate::memory::stage::Stage;
use crate::recycled::Recycled;
use crate::scratch_pool::ScratchPool;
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
    /// `SATURATED` where a kept sample was.
    flags: Option<Buffer2<u8>>,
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

    /// Assemble the combined image, geometric coverage, and per-channel survivor quality.
    pub(super) fn finish_product(
        &self,
        combined: CombineOutput,
        quantization_sigma: Option<f32>,
    ) -> StackProduct {
        let CombineOutput {
            pixels,
            coverage,
            weight,
            inverse_variance: inverse_variance_pixels,
            dispersion: dispersion_pixels,
            flags,
            report,
        } = combined;
        let frames = self.set.frames();
        let metadata = self.set.metadata();
        // Every frame carries the first one's pattern: `SetFacts` held them to it.
        let cfa_type = frames[0].admitted.facts.cfa_type;
        // Every saturated sample of the stack is flagged only when every frame's was.
        let saturation_flagged = frames
            .iter()
            .all(|frame| frame.admitted.facts.saturation_flagged);
        let conditions =
            CaptureConditions::shared(frames.iter().map(|frame| frame.admitted.facts.conditions));
        let dark_comparison = frames
            .iter()
            .filter_map(|frame| frame.admitted.facts.dark_comparison)
            .reduce(DarkComparison::union);
        let image = LinearImage::new(
            pixels,
            flags.and_then(PixelFlags::from_bytes),
            // The reference frame's metadata with the combine's own quantization σ, saturation
            // record, capture conditions and dark comparison, and no mosaic noise: what the
            // reference's decoder and demosaic recorded describes one frame, not the stack. A
            // master carries no flat gain.
            ImageMetadata {
                header: ObservationHeader {
                    exposure_time: conditions.exposure_time,
                    ccd_temp: conditions.ccd_temp,
                    camera_temp: conditions.camera_temp,
                    gain: conditions.setting.gain,
                    iso: conditions.setting.iso,
                    offset: conditions.setting.offset,
                    xbinning: conditions.setting.xbinning,
                    ybinning: conditions.setting.ybinning,
                    ..metadata.header.clone()
                },
                derived: metadata
                    .derived
                    .clone()
                    .rebuild()
                    .quantization_sigma(quantization_sigma)
                    .mosaic_noise(None)
                    .saturation_flagged(saturation_flagged)
                    .dark_comparison(dark_comparison)
                    .build(),
            },
        );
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

    /// The combine: for each output pixel, gather the frames that cover it, reduce them as the
    /// request's [`Combine`] says, and write the value plus whichever [`QualityPlanes`] were
    /// requested.
    ///
    /// [`FrameGate`] alone decides whether a frame is gathered at a pixel. A sample carries its
    /// frame's weight into the reduction, and its confidence, positive wherever gathered, divides
    /// its noise model. A frame without frame quality contributes everywhere at unit confidence; a
    /// pixel no frame supports gets `0`.
    pub(super) fn process_chunked(&self, request: CombineRequest<'_>) -> CombineOutput {
        let CombineRequest {
            combine,
            weights,
            planes,
            noise,
            min_survivors,
        } = request;
        let slots = self.slots;
        debug_assert!(noise.is_none_or(|noise| noise.slots() == slots));
        let set = &self.set;
        let frames = set.frames();
        let desc = set.desc();
        let reducer = LaneReducer::new(
            combine,
            SampleQuality::of(planes),
            min_survivors,
            frames.len(),
        );
        // A mosaic's neighbours are of other colors, whose levels say nothing of its structure.
        let structure = combine.reads_structure() && slots.mosaic().is_none();
        let chunking = set.chunk_rows(self.combine_stage(planes, structure));
        // Every frame has the stack's size, so their gains share one grid.
        let gain_grid = GainGrid::of(desc.size());
        let mut output = OutputPlanes::new(
            planes,
            self.coverage_layout(planes),
            self.flag_plane(),
            desc,
        );
        let mut tallies = RowTallies::default();
        // One pool for the whole combine: `process_chunks` runs the row loop once per chunk per
        // channel, so the scratch must outlive any single loop.
        let scratch_pool = ScratchPool::<CombineScratch>::new(frames.len());
        let mut medians = structure.then(|| MedianRows::new(chunking.units, desc, par::threads()));
        // What each chunk borrows its planes through, kept empty between chunks so the combine
        // allocates each once.
        let mut kept_gates: Recycled<FrameGate<'static>> = Recycled::default();
        let mut kept_flags: Recycled<Option<&'static [u8]>> = Recycled::default();
        let mut kept_gains: Recycled<Option<GainRows<'static>>> = Recycled::default();
        let mut kept_rows: Recycled<QualityRows<'static>> = Recycled::default();
        // A band's last row reads the medians of the row below it.
        let rows_below = usize::from(structure);
        let pixels = set.process_chunks(chunking.units, rows_below, |values, chunk| {
            debug_assert_eq!(chunk.frames.len(), frames.len());
            let (width, channel, first_row) = (chunk.width, chunk.channel, chunk.first_row);
            let mut gates: Vec<FrameGate<'_>> = kept_gates.take();
            gates.extend(
                chunk
                    .chunks
                    .iter()
                    .map(|chunk| FrameGate::of_chunk(chunk, channel)),
            );
            let mut flags: Vec<Option<&[u8]>> = kept_flags.take();
            flags.extend(chunk.chunks.iter().map(|chunk| chunk.flags));
            let read_rows = first_row..first_row + chunk.read_rows();
            let mut gains: Vec<Option<GainRows<'_>>> = kept_gains.take();
            gains.extend(frames.iter().map(|frame| {
                frame
                    .image
                    .flat_gain
                    .as_ref()
                    .filter(|_| noise.is_some())
                    .map(|gain| {
                        debug_assert_eq!(gain.grid(), gain_grid);
                        debug_assert_eq!(gain.channels(), slots.count());
                        gain.rows(read_rows.clone())
                    })
            }));
            let mut rows: Vec<QualityRows<'_>> = kept_rows.take();
            rows.extend(values.chunks_mut(width).map(QualityRows::of_values));
            output.attach(&mut rows, channel, first_row);
            let chunk = ChunkReducer {
                gather: ChunkGather {
                    chunk,
                    request,
                    gates: &gates,
                    flags: &flags,
                    gains: &gains,
                    gain_grid,
                    norms: self.norms.as_deref(),
                    slots,
                    size: desc.size(),
                },
                reducer: &reducer,
                scratch: &scratch_pool,
                cancel: set.cancel(),
            };
            let chunk_tallies = match &mut medians {
                Some(medians) => chunk.reduce_by_bands(&mut rows, medians),
                None => chunk.reduce(&mut rows),
            };
            tallies = tallies.merged(chunk_tallies);
            kept_rows.put(rows);
            kept_gains.put(gains);
            kept_flags.put(flags);
            kept_gates.put(gates);
        });
        let OutputPlanes {
            coverage,
            weight,
            inverse_variance,
            dispersion,
            flags,
        } = output;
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
            report: RunReport {
                combine: CombineReport {
                    excluded_samples: tallies.excluded,
                    kept_flagged_samples: tallies.kept,
                    rejected_low: tallies.rejected.low as u64,
                    rejected_high: tallies.rejected.high as u64,
                    small_n_fallback_pixels: tallies.small_n_fallback_pixels,
                    pixel_gain_frames: self.frames_scaled_by(GainSource::Pixels),
                    assumed_gain_frames: self.frames_scaled_by(GainSource::Assumed),
                    variance_bg_only: planes.inverse_variance
                        && noise.is_some_and(|noise| noise.first_without_gain().is_some()),
                },
                memory: MemoryReport {
                    spilled_frames: if set.tier().spills() {
                        frames.len() as u64
                    } else {
                        0
                    },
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

    /// The coverage planes the combine writes: none unless one was asked for and some frame carries
    /// quality planes (without which every pixel is wholly covered, which one number says as well
    /// as a plane of `1.0`); one per channel when a frame is gathered by each channel's own rule;
    /// one otherwise.
    fn coverage_layout(&self, planes: QualityPlanes) -> Option<ChannelLayout> {
        let frames = self.set.frames();
        if !planes.coverage || frames.iter().all(|frame| frame.quality.is_none()) {
            None
        } else if frames.iter().any(|frame| frame.quality.per_channel()) {
            Some(self.set.desc().layout())
        } else {
            Some(ChannelLayout::Mono)
        }
    }

    /// Whether the combine writes a flag plane: when a frame carries flags, whose saturation the
    /// stack keeps, or carries frame quality, which can leave a pixel no frame reached.
    fn flag_plane(&self) -> bool {
        self.set
            .frames()
            .iter()
            .any(|frame| frame.flags().is_some() || !frame.quality.is_none())
    }

    /// The combine as a stage of rows: the [`CombineCost`] of the frames' layouts, the coverage
    /// planes when any are gathered, the flag plane when the combine writes one, and what a clip
    /// that knows `structure` reads around each pixel.
    fn combine_stage(&self, planes: QualityPlanes, structure: bool) -> Stage {
        let frames = self.set.frames();
        CombineCost {
            desc: self.set.desc(),
            quality: planes,
            coverage_planes: self.coverage_layout(planes).map_or(0, ChannelLayout::count),
            flag_planes: usize::from(self.flag_plane()),
            frame_pixel_bytes: frames
                .iter()
                .map(|frame| StoredLayout::of(frame).pixel_bytes())
                .sum(),
            frame_count: frames.len(),
            structure,
            // The pool the combine leases from holds one scratch for each worker of the pool it
            // runs on.
            workers: par::threads(),
        }
        .stage(0)
    }
}

#[cfg(test)]
pub(crate) mod internals {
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
