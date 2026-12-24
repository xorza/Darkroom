//! [`ChunkReducer`]: one chunk of one channel, gathered and reduced a row a task.

use common::{CancelToken, par};
use rayon::iter;
use rayon::prelude::*;

use crate::combine::frame_read::pixel_group::PixelGroup;
use crate::combine::measured_set::chunk_gather::{ChunkGather, Gathered};
use crate::combine::measured_set::combine_scratch::CombineScratch;
use crate::combine::measured_set::median_rows::{MedianRow, MedianRows, Waiting};
use crate::combine::measured_set::output_planes::QualityRows;
use crate::combine::measured_set::row_tallies::RowTallies;
use crate::combine::reducer::lane_reducer::{FirstPass, LaneReducer};
use crate::combine::rejection::batch::{ClipStart, Screened};
use crate::combine::sample_lanes::LANES;
use crate::combine::stored_set::ChunkCtx;
use crate::image::flags::quality_flags::QualityFlags;
use crate::scratch_pool::ScratchPool;

#[derive(Debug)]
pub(super) struct ChunkReducer<'a> {
    pub(super) gather: ChunkGather<'a>,
    pub(super) reducer: &'a LaneReducer,
    pub(super) scratch: &'a ScratchPool<CombineScratch>,
    /// Polled at each row, as a resident stack is one chunk.
    pub(super) cancel: &'a CancelToken,
}

impl ChunkReducer<'_> {
    /// Gather each pixel of `rows`, the chunk's, from the frames that cover it, reduce it by its own
    /// samples and write it.
    pub(super) fn reduce(&self, rows: &mut [QualityRows<'_>]) -> RowTallies {
        let start = self.gather.chunk.rows.start;
        Self::merged(par::iter_mut(rows).enumerate().map(|(row_idx, row)| {
            self.unless_cancelled(|scratch| self.reduce_row(start + row_idx, row, scratch))
        }))
    }

    /// As [`Self::reduce`] for a sigma clip whose bands widen by what the image itself changes
    /// around a pixel, which `medians` holds: a band of rows at a time, first every pixel by its own
    /// samples, then those the clip would cut of, with their neighbours' medians known.
    ///
    /// A pixel the first pass cuts nothing of has its result there, as a wider band cuts no more.
    pub(super) fn reduce_by_bands(
        &self,
        rows: &mut [QualityRows<'_>],
        medians: &mut MedianRows,
    ) -> RowTallies {
        let ChunkCtx {
            width,
            rows: reduced,
            read_rows,
            ..
        } = &self.gather.chunk;
        let mut tallies = RowTallies::default();
        let mut start = reduced.start;
        medians.begin_chunk();
        for band in rows.chunks_mut(medians.band_rows) {
            let count = band.len();
            medians.begin(count);
            // The row above a later band is the last of the band before.
            let above = usize::from(start == reduced.start && read_rows.start < start);
            let below = usize::from(start + count < read_rows.end);
            let [median_rows, unit_rows] = medians.rows_mut();
            let first = (1 - above) * width;
            let screened = iter::repeat_n((), above)
                .map(|()| None)
                .chain(par::iter_mut(band).map(Some))
                .chain(iter::repeat_n((), below).map(|()| None))
                .zip(par::chunks_mut(&mut median_rows[first..], *width))
                .zip(par::chunks_mut(&mut unit_rows[first..], *width))
                .enumerate()
                .map(|(row_idx, ((row, medians), units))| {
                    let medians = MedianRow { medians, units };
                    self.unless_cancelled(|scratch| {
                        self.screen_row(start - above + row_idx, row, medians, scratch)
                    })
                });
            tallies = tallies.merged(Self::merged(screened));
            let waiting = &*medians;
            let settled = par::iter_mut(band).enumerate().map(|(row_idx, row)| {
                self.unless_cancelled(|scratch| {
                    self.settle_row(start + row_idx, row, waiting.waiting(row_idx), scratch)
                })
            });
            tallies = tallies.merged(Self::merged(settled));
            medians.end(count);
            start += count;
        }
        tallies
    }

    fn merged(rows: impl ParallelIterator<Item = RowTallies>) -> RowTallies {
        rows.reduce(RowTallies::default, RowTallies::merged)
    }

    /// `reduce` with a scratch; nothing once the run is cancelled, whose caller discards the
    /// partial output.
    fn unless_cancelled(
        &self,
        reduce: impl FnOnce(&mut CombineScratch) -> RowTallies,
    ) -> RowTallies {
        if self.cancel.is_cancelled() {
            RowTallies::default()
        } else {
            reduce(&mut self.scratch.acquire())
        }
    }

    fn reduce_row(
        &self,
        y: usize,
        row: &mut QualityRows<'_>,
        scratch: &mut CombineScratch,
    ) -> RowTallies {
        self.each_group(y, scratch, |group, gathered, scratch, tallies| {
            let samples = &scratch.gather.samples;
            let FirstPass {
                samples: mut reduced,
                screened,
            } = self
                .reducer
                .first(samples, gathered.bounded, &mut scratch.reducer);
            if let Some(Screened {
                medians,
                units,
                cuts,
            }) = screened
                && cuts != [false; LANES]
            {
                let start = ClipStart {
                    medians,
                    units,
                    waits: cuts,
                    ranges: [0.0; LANES],
                };
                let settled =
                    self.reducer
                        .settle(samples, &start, gathered.bounded, &mut scratch.reducer);
                for lane in (0..LANES).filter(|&lane| cuts[lane]) {
                    reduced[lane] = settled[lane];
                }
            }
            self.write_gathered(row, group, gathered);
            for (lane, x) in group.pixels() {
                row.write(x, reduced[lane], self.holds_bound(scratch, gathered, lane));
                tallies.count(&reduced[lane]);
            }
            row.mark_cuts(group, &scratch.reducer.cut_high);
        })
    }

    /// As [`Self::reduce_row`], but a pixel the clip would cut of waits in `medians` for its
    /// neighbours, for [`Self::settle_row`] to reduce. With no `row` to write, the medians alone.
    fn screen_row(
        &self,
        y: usize,
        mut row: Option<&mut QualityRows<'_>>,
        mut medians: MedianRow<'_>,
        scratch: &mut CombineScratch,
    ) -> RowTallies {
        let tallies = self.each_group(y, scratch, |group, gathered, scratch, tallies| {
            let FirstPass { samples, screened } = self.reducer.first(
                &scratch.gather.samples,
                gathered.bounded,
                &mut scratch.reducer,
            );
            let screened = screened.expect("a sigma clip screens its pixels");
            for (lane, x) in group.pixels() {
                let unit = screened.cuts[lane].then_some(screened.units[lane]);
                medians.write(x, screened.medians[lane], unit);
            }
            let Some(row) = row.as_deref_mut() else {
                return;
            };
            self.write_gathered(row, group, gathered);
            for (lane, x) in group.pixels().filter(|&(lane, _)| !screened.cuts[lane]) {
                row.write(x, samples[lane], self.holds_bound(scratch, gathered, lane));
                tallies.count(&samples[lane]);
            }
        });
        // A row beside the band is another's to count.
        if row.is_some() {
            tallies
        } else {
            RowTallies::default()
        }
    }

    /// Reduce the pixels of row `y` that `waiting` names into `row`.
    fn settle_row(
        &self,
        y: usize,
        row: &mut QualityRows<'_>,
        waiting: impl Iterator<Item = Waiting>,
        scratch: &mut CombineScratch,
    ) -> RowTallies {
        let mut tallies = RowTallies::default();
        let mut waiting = waiting.peekable();
        if waiting.peek().is_none() {
            return tallies;
        }
        self.gather.begin_row(y, &mut scratch.gather);
        while waiting.peek().is_some() {
            let mut xs = [0; LANES];
            let mut start = ClipStart {
                medians: [0.0; LANES],
                units: [0.0; LANES],
                waits: [false; LANES],
                ranges: [0.0; LANES],
            };
            let mut count = 0;
            for pixel in waiting.by_ref().take(LANES) {
                xs[count] = pixel.x;
                start.medians[count] = pixel.median;
                start.units[count] = pixel.unit;
                start.waits[count] = true;
                start.ranges[count] = pixel.range;
                count += 1;
            }
            let group = PixelGroup::new(self.gather.chunk.row_start(y), &xs[..count]);
            // The screen counted these pixels' flags.
            let mut counted = RowTallies::default();
            let gathered = self
                .gather
                .gather(y, &group, &mut scratch.gather, &mut counted);
            let settled = self.reducer.settle(
                &scratch.gather.samples,
                &start,
                gathered.bounded,
                &mut scratch.reducer,
            );
            for (lane, x) in group.pixels() {
                row.write(x, settled[lane], self.holds_bound(scratch, &gathered, lane));
                tallies.count(&settled[lane]);
            }
            row.mark_cuts(&group, &scratch.reducer.cut_high);
        }
        tallies
    }

    /// Gather row `y` a group at a time, and hand each to `reduce`.
    fn each_group(
        &self,
        y: usize,
        scratch: &mut CombineScratch,
        mut reduce: impl FnMut(&PixelGroup, &Gathered, &mut CombineScratch, &mut RowTallies),
    ) -> RowTallies {
        let mut tallies = RowTallies::default();
        let width = self.gather.chunk.width;
        self.gather.begin_row(y, &mut scratch.gather);
        for group in PixelGroup::along(self.gather.chunk.row_start(y), width) {
            let gathered = self
                .gather
                .gather(y, &group, &mut scratch.gather, &mut tallies);
            reduce(&group, &gathered, scratch, &mut tallies);
        }
        tallies
    }

    /// Whether what pixel `lane` of `gathered` was reduced to is made of a saturated sample.
    fn holds_bound(&self, scratch: &CombineScratch, gathered: &Gathered, lane: usize) -> bool {
        let CombineScratch { gather, reducer } = scratch;
        gathered.bounded[lane]
            && if self.reducer.takes_median(gather.samples.counts[lane]) {
                gather.median_holds_bound(lane)
            } else {
                gather.mean_holds_bound(&reducer.cut_high, lane)
            }
    }

    /// Write what the gather alone says of `group`: its coverage, and `NO_DATA` where no frame
    /// covers a pixel.
    fn write_gathered(&self, row: &mut QualityRows<'_>, group: &PixelGroup, gathered: &Gathered) {
        if let Some(coverage) = row.coverage.as_deref_mut() {
            let inverse_frame_count = 1.0 / self.gather.chunk.frames.len() as f32;
            for (lane, x) in group.pixels() {
                coverage[x] = gathered.covered[lane] as f32 * inverse_frame_count;
            }
        }
        if let Some(flags) = row.flags.as_deref_mut() {
            for (lane, x) in group.pixels() {
                let pixel_flags = if gathered.covered[lane] == 0 {
                    QualityFlags::NO_DATA
                } else {
                    QualityFlags::default()
                };
                // A pixel is flagged when any of its channels is.
                let earlier = if self.gather.chunk.channel == 0 {
                    0
                } else {
                    flags[x]
                };
                flags[x] = earlier | pixel_flags.byte();
            }
        }
    }
}
