//! [`CombinePass`]: one combine over the chunks of a set, and the output it writes.

use std::ops::Range;

use common::par;
use imaginarium::PlanarImage;

use crate::combine::frame_read::frame_gate::FrameGate;
use crate::combine::measured_set::band_medians::BandMedians;
use crate::combine::measured_set::chunk_gather::ChunkGather;
use crate::combine::measured_set::chunk_reducer::ChunkReducer;
use crate::combine::measured_set::combine_scratch::CombineScratch;
use crate::combine::measured_set::output_planes::{OutputPlanes, QualityRows};
use crate::combine::measured_set::row_tallies::RowTallies;
use crate::combine::measured_set::trail_masks::TrailMasks;
use crate::combine::measured_set::{CombineRequest, MeasuredSet};
use crate::combine::reducer::lane_reducer::LaneReducer;
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::image::flat_gain::{GainGrid, GainRows};
use crate::recycled::Recycled;
use crate::scratch_pool::ScratchPool;
use crate::stack_product::quality_planes::QualityPlanes;

/// The rows of a chunk at most where trails grow: a trail's chunks alone are combined again, so they
/// are kept small.
const TRAIL_CHUNK_ROWS: usize = 256;

#[derive(Debug)]
pub(super) struct CombinePass<'a> {
    set: &'a MeasuredSet,
    request: CombineRequest<'a>,
    reducer: LaneReducer,
    /// One pool for the whole combine: a walk runs the row loop once a chunk and channel, so the
    /// scratch outlives any single loop.
    scratch: ScratchPool<CombineScratch>,
    /// For a clip that knows the image's structure.
    medians: Option<BandMedians>,
    chunks: Vec<Range<usize>>,
    /// What each chunk counted when it was last reduced.
    tallies: Vec<RowTallies>,
    pub(super) pixels: PlanarImage,
    pub(super) planes: OutputPlanes,
}

/// What a walk does about trails.
#[derive(Debug)]
pub(super) enum TrailStep<'a> {
    None,
    /// Mark the samples the rejection cuts above its band.
    Mark(&'a mut TrailMasks),
    /// Combine the chunks with a marked sample again, without those.
    LeaveOut(&'a TrailMasks),
}

impl<'a> CombinePass<'a> {
    /// `request` over `set` in chunks of `chunk_rows` rows.
    pub(super) fn new(
        set: &'a MeasuredSet,
        request: CombineRequest<'a>,
        chunk_rows: usize,
    ) -> Self {
        let CombineRequest {
            combine,
            planes,
            min_survivors,
            ..
        } = request;
        let desc = set.set.desc();
        let frame_count = set.set.frames().len();
        let chunk_rows = if combine.trails().is_some() {
            chunk_rows.min(TRAIL_CHUNK_ROWS)
        } else {
            chunk_rows
        };
        let chunks: Vec<Range<usize>> = (0..desc.height())
            .step_by(chunk_rows)
            .map(|start| start..(start + chunk_rows).min(desc.height()))
            .collect();
        Self {
            set,
            request,
            reducer: LaneReducer::new(
                combine,
                SampleQuality::of(planes),
                min_survivors,
                frame_count,
            ),
            scratch: ScratchPool::new(frame_count),
            medians: set
                .reads_structure(combine)
                .then(|| BandMedians::new(chunk_rows, desc.width(), par::threads())),
            tallies: vec![RowTallies::default(); chunks.len()],
            chunks,
            pixels: PlanarImage::new_zeroed(desc),
            planes: OutputPlanes::new(
                QualityPlanes {
                    coverage: set.covers_partly(planes),
                    ..planes
                },
                set.flag_plane(),
                desc,
            ),
        }
    }

    /// Reduce each chunk, or those `trails` leaves samples out of, into the output.
    ///
    /// [`FrameGate`] alone decides whether a frame is gathered at a pixel. A sample carries its
    /// frame's weight into the reduction, and its confidence, positive wherever gathered, divides
    /// its noise model. A frame without frame quality contributes everywhere at unit confidence; a
    /// pixel no frame supports gets `0`.
    pub(super) fn walk(&mut self, mut trails: TrailStep<'_>) {
        let Self {
            set: measured,
            request,
            reducer,
            scratch,
            medians,
            chunks,
            tallies,
            pixels,
            planes,
        } = self;
        let set = &measured.set;
        let frames = set.frames();
        let size = set.desc().size();
        let slots = measured.slots;
        // Every frame has the stack's size, so their gains share one grid.
        let gain_grid = GainGrid::of(size);
        // A pixel reads the medians of the rows beside its own.
        let rows_beside = usize::from(medians.is_some());
        let walked: Vec<usize> = (0..chunks.len())
            .filter(|&idx| match &trails {
                TrailStep::None | TrailStep::Mark(_) => true,
                TrailStep::LeaveOut(trails) => {
                    trails.touches(set.read_rows(&chunks[idx], rows_beside))
                }
            })
            .collect();
        for &idx in &walked {
            tallies[idx] = RowTallies::default();
        }
        let walked_rows: Vec<Range<usize>> =
            walked.iter().map(|&idx| chunks[idx].clone()).collect();
        // What each chunk borrows its planes through, kept empty between chunks so the combine
        // allocates each once.
        let mut kept_gates: Recycled<FrameGate<'static>> = Recycled::default();
        let mut kept_flags: Recycled<Option<&'static [u8]>> = Recycled::default();
        let mut kept_gains: Recycled<Option<GainRows<'static>>> = Recycled::default();
        let mut kept_rows: Recycled<QualityRows<'static>> = Recycled::default();
        set.process_chunks(pixels, &walked_rows, rows_beside, |values, chunk| {
            debug_assert_eq!(chunk.frames.len(), frames.len());
            let (width, channel, chunk_rows) = (chunk.width, chunk.channel, chunk.rows.clone());
            let mut gates: Vec<FrameGate<'_>> = kept_gates.take();
            gates.extend(chunk.chunks.iter().map(FrameGate::of_chunk));
            let mut flags: Vec<Option<&[u8]>> = kept_flags.take();
            flags.extend(chunk.chunks.iter().map(|chunk| chunk.flags));
            let mut gains: Vec<Option<GainRows<'_>>> = kept_gains.take();
            gains.extend(frames.iter().map(|frame| {
                frame
                    .image
                    .flat_gain
                    .as_ref()
                    .filter(|_| request.noise.is_some())
                    .map(|gain| {
                        debug_assert_eq!(gain.grid(), gain_grid);
                        debug_assert_eq!(gain.channels(), slots.count());
                        gain.rows(chunk.read_rows.clone())
                    })
            }));
            let mut rows: Vec<QualityRows<'_>> = kept_rows.take();
            rows.extend(values.chunks_mut(width).map(QualityRows::of_values));
            planes.attach(&mut rows, channel, chunk_rows.start);
            let left_out = match &mut trails {
                TrailStep::None => None,
                TrailStep::Mark(trails) => {
                    for (row, trails) in rows.iter_mut().zip(trails.rows_mut(chunk_rows.clone())) {
                        row.trails = Some(trails);
                    }
                    None
                }
                TrailStep::LeaveOut(trails) => Some(&**trails),
            };
            let chunk = ChunkReducer {
                gather: ChunkGather {
                    chunk,
                    request: *request,
                    gates: &gates,
                    flags: &flags,
                    gains: &gains,
                    gain_grid,
                    norms: measured.norms.as_deref(),
                    trails: left_out,
                    slots,
                    size,
                },
                reducer,
                scratch,
                cancel: set.cancel(),
            };
            let counted = match medians {
                Some(medians) => chunk.reduce_by_bands(&mut rows, medians),
                None => chunk.reduce(&mut rows),
            };
            let idx = chunks.partition_point(|rows| rows.end <= chunk_rows.start);
            tallies[idx] = tallies[idx].merged(counted);
            kept_rows.put(rows);
            kept_gains.put(gains);
            kept_flags.put(flags);
            kept_gates.put(gates);
        });
    }

    /// What the whole combine counted.
    pub(super) fn tallies(&self) -> RowTallies {
        self.tallies
            .iter()
            .copied()
            .fold(RowTallies::default(), RowTallies::merged)
    }
}
