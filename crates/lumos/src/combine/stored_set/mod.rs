//! [`StoredSet`]: the frames of one combine, stored in one tier, and the walk of their pixels in
//! memory-bounded row chunks.
//!
//! An in-memory stack is a single chunk, borrowed from its planes; one with frames on the disk is
//! as many as the budget dictates, those frames' part of each copied out of their maps by reader
//! threads while the chunk before it is reduced.

pub(crate) mod frame_step;
mod loader;

use std::mem;
use std::ops::Range;

use common::{CancelToken, thread};
use imaginarium::{PlanarDesc, PlanarImage};

use crate::combine::error::StackError;
use crate::combine::frame_read::frame_chunk::{ChunkCopy, FrameChunk};
use crate::combine::planned_combine;
use crate::combine::stack_frame::StackFrame;
use crate::error::Cancelled;
use crate::frame_store::storage_tier::StorageTier;
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_layout::StoredLayout;
use crate::image::error::FrameDescMismatch;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::sample_domain::SampleDomain;
use crate::ingest::frame_check::FrameCheck;
use crate::ingest::set_facts::SetFacts;
use crate::memory::memory_stage::{MemoryStage, Placement, Width};
use crate::progress::progress_monitor::ProgressMonitor;
use crate::progress::stacking_progress::StackingStage;
use crate::recycled::Recycled;

/// Where a set's frames come from, as the run's log names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameOrigin {
    /// Decoded from files into the run's tier, through the decode cache when the run keeps one.
    Files,
    /// Handed over decoded by the caller, resident from the start.
    Held,
    /// Stored by an earlier stage of the run, as a registered set.
    Stored,
}

/// The frames of one combine, one at least, checked to agree on their shape and their sources'
/// facts, and the tier they live in. Calibration masters and registered light stacks share it; they
/// differ only in whether their frames carry quality planes, which an unwarped frame does too when
/// its source declared pixels with no measurement.
///
/// Dropping the set frees the disk space its spilled planes hold.
#[derive(Debug)]
pub(crate) struct StoredSet {
    origin: FrameOrigin,
    frames: Vec<StoredFrame>,
    /// The frame whose metadata the product takes and every other is normalized against: a
    /// registered set's reference, which each frame overlaps, or the first of another set.
    reference: usize,
    tier: StorageTier,
    /// Where the combine reports, and the cancel token polled during validation and normalization
    /// and by [`Self::process_chunks`] during the combine.
    monitor: ProgressMonitor,
}

/// Per-chunk context handed to the [`StoredSet::process_chunks`] closure: each frame's samples of
/// the chunk in the channel being combined, its whole [`FrameChunk`], and the geometry to map a
/// within-chunk pixel to a global frame index.
#[derive(Debug)]
pub(super) struct ChunkCtx<'a> {
    /// One channel slice per frame for this chunk; `frames.len()` is the frame count.
    pub(super) frames: &'a [&'a [f32]],
    /// Each frame's chunk, its quality planes and flags with it.
    pub(super) chunks: &'a [FrameChunk<'a>],
    /// Row width in pixels.
    pub(super) width: usize,
    pub(super) channel: usize,
    /// The output rows the chunk reduces.
    pub(super) rows: Range<usize>,
    /// The rows its planes hold: those, and the ones read beside them.
    pub(super) read_rows: Range<usize>,
}

impl ChunkCtx<'_> {
    /// Where row `y` of the output begins in the chunk's planes.
    pub(super) const fn row_start(&self, y: usize) -> usize {
        (y - self.read_rows.start) * self.width
    }
}

impl StoredSet {
    /// `frames`, which an earlier stage of the run stored in `tier`, `reference` the index among
    /// them of the one whose metadata the product takes.
    ///
    /// The pipeline produced these frames: their geometry, samples and quality pair are its own
    /// contracts, checked in debug builds only — on the spill tier a release check would fault
    /// every plane in from disk once before the combine reads it again. What the frames' sources
    /// stated (domain, row order, pattern) is the input's, and is checked always.
    pub(crate) fn of_stage(
        frames: Vec<StoredFrame>,
        reference: usize,
        tier: StorageTier,
        monitor: ProgressMonitor,
    ) -> Result<Self, StackError> {
        Cancelled::check(&monitor.cancel)?;
        let set = Self::checked(FrameOrigin::Stored, frames, reference, tier, monitor)?;
        for (idx, frame) in set.frames.iter().enumerate() {
            debug_assert!(
                FrameCheck {
                    idx,
                    cancel: &CancelToken::never(),
                }
                .stored(frame, set.desc())
                .is_ok(),
                "stored frame {idx} breaks the pipeline's own frame contract"
            );
        }
        Ok(set)
    }

    /// `frames`, which the caller holds, moved into the resident tier, the first the reference:
    /// their geometry checked, then their facts, then every sample.
    pub(super) fn of_images(
        frames: Vec<StackFrame>,
        monitor: ProgressMonitor,
    ) -> Result<Self, StackError> {
        Cancelled::check(&monitor.cancel)?;
        let desc = frames[0].image.desc();
        // Width and height before the shared check, which a stored plane can only compare by
        // sample count: a 4×2 frame in a 2×4 set has the right count and the wrong shape.
        for (idx, frame) in frames.iter().enumerate() {
            FrameDescMismatch::check(idx, desc, frame.image.desc())?;
            for (kind, plane) in frame.quality.present() {
                let actual = plane.size();
                if actual != desc.size() {
                    return Err(StackError::PlaneSizeMismatch {
                        idx,
                        plane: kind,
                        expected: desc.size(),
                        actual,
                    });
                }
            }
        }
        let frames = frames
            .into_iter()
            .map(|frame| StoredFrame {
                pixel_area: frame.pixel_area,
                ..StoredFrame::from_memory(frame.image, frame.quality, frame.admitted)
            })
            .collect();
        let set = Self::checked(
            FrameOrigin::Held,
            frames,
            0,
            StorageTier::UNPLANNED,
            monitor,
        )?;
        for (idx, frame) in set.frames.iter().enumerate() {
            FrameCheck {
                idx,
                cancel: &set.monitor.cancel,
            }
            .stored(frame, desc)?;
        }
        Ok(set)
    }

    /// The set every constructor ends in, once the frames' sources agree on their facts.
    ///
    /// # Panics
    ///
    /// When there is no frame, or no frame `reference`: each entry refuses an empty set.
    fn checked(
        origin: FrameOrigin,
        frames: Vec<StoredFrame>,
        reference: usize,
        tier: StorageTier,
        monitor: ProgressMonitor,
    ) -> Result<Self, StackError> {
        assert!(reference < frames.len(), "a set holds its reference");
        SetFacts::check_set(frames.iter().map(|frame| &frame.admitted.facts))?;
        Ok(Self {
            origin,
            frames,
            reference,
            tier,
            monitor,
        })
    }

    pub(super) const fn origin(&self) -> FrameOrigin {
        self.origin
    }

    pub(crate) fn frames(&self) -> &[StoredFrame] {
        &self.frames
    }

    /// The descriptor every frame has.
    pub(super) fn desc(&self) -> PlanarDesc {
        self.frames[0].image.desc
    }

    pub(super) const fn reference(&self) -> usize {
        self.reference
    }

    /// The reference frame's metadata.
    pub(super) fn metadata(&self) -> &ImageMetadata {
        &self.frames[self.reference].image.metadata
    }

    /// The domain the stack is computed and stated in: the reference's, else the first a frame
    /// declares.
    pub(super) fn domain(&self) -> Option<&SampleDomain> {
        let stated = self.frames[self.reference].admitted.facts.domain.as_ref();
        stated.or_else(|| {
            let mut frames = self.frames.iter();
            frames.find_map(|frame| frame.admitted.facts.domain.as_ref())
        })
    }

    pub(super) const fn tier(&self) -> &StorageTier {
        &self.tier
    }

    /// The frames the combine reads from the disk. A frame a tier that spills nothing maps from the
    /// decode cache is not one: it reads as one in memory does.
    pub(super) fn spilled_frames(&self) -> usize {
        if self.tier.spills() {
            self.frames.iter().filter(|frame| frame.is_mapped()).count()
        } else {
            0
        }
    }

    pub(super) const fn cancel(&self) -> &CancelToken {
        &self.monitor.cancel
    }

    /// The rows the combine `stage` reads at once, and the bytes the run holds past the budget: the
    /// whole image for a resident stack; on the disk tier the rows the budget leaves room for
    /// beside the frames in memory and what `stage` and the combine hold, each row priced by its
    /// [`CombineCost`](crate::combine::planned_combine::CombineCost), less the frames in memory,
    /// which it reads where they lie. The overcommit is the
    /// larger of the combine's and the other stages'. A pass the floor puts past the budget says
    /// so in the log.
    pub(super) fn chunk_rows(&self, stage: MemoryStage) -> Width {
        let desc = self.desc();
        let combine = match &self.tier {
            &StorageTier::Resident {
                overcommit_bytes, ..
            } => {
                return Width {
                    units: desc.height(),
                    overcommit_bytes,
                };
            }
            StorageTier::Spilled { combine, .. } => combine,
        };
        let (mut resident_frames, mut resident_pixel_bytes) = (0, 0);
        for frame in self.frames.iter().filter(|frame| !frame.is_mapped()) {
            resident_frames += 1;
            resident_pixel_bytes += StoredLayout::of(frame).pixel_bytes();
        }
        let copied = MemoryStage {
            in_flight_bytes: stage.in_flight_bytes
                - planned_combine::copied_row_bytes(resident_pixel_bytes, desc.width()),
            ..stage
        };
        let beside_bytes = combine.beside_bytes + resident_frames * combine.frame_bytes;
        let width = copied.width(combine.budget, 1, Placement::Part, beside_bytes as u64);
        if width.overcommit_bytes > 0 {
            tracing::warn!(
                rows = width.units,
                overcommit_bytes = width.overcommit_bytes,
                "the smallest combine chunk does not fit the memory budget"
            );
        }
        Width {
            overcommit_bytes: width.overcommit_bytes.max(combine.other_overcommit),
            ..width
        }
    }

    /// The rows of the frames `rows` of the output read: `rows_beside` further either way where the
    /// image has them.
    pub(super) fn read_rows(&self, rows: &Range<usize>, rows_beside: usize) -> Range<usize> {
        rows.start.saturating_sub(rows_beside)..(rows.end + rows_beside).min(self.desc().height())
    }

    /// Walks `output` over `chunks`, runs of its rows (see [`Self::chunk_rows`]), and every channel
    /// within a chunk, handing `(output_slice, ChunkCtx)` to `process`, the frames read as
    /// [`Self::read_rows`] says.
    ///
    /// Chunk-outer, so a frame's quality planes and flags, which every channel reads, are taken
    /// once per chunk. On the disk tier the chunks of the frames on the disk are copied out of the
    /// maps ([`ChunkCopy`]) on reader threads while the chunk before is reduced, so the bytes they
    /// bring in sit in the two buffers the budget counts.
    pub(super) fn process_chunks<Process>(
        &self,
        output: &mut PlanarImage,
        chunks: &[Range<usize>],
        rows_beside: usize,
        mut process: Process,
    ) where
        Process: FnMut(&mut [f32], ChunkCtx<'_>),
    {
        let frames = self.frames();
        let desc = self.desc();
        let width = desc.width();
        let read = |chunk: usize| {
            let rows = self.read_rows(&chunks[chunk], rows_beside);
            rows.start * width..rows.end * width
        };
        let channel_count = output.channel_count();
        // What a chunk borrows its planes through, kept empty between chunks so the combine
        // allocates each once.
        let mut kept_samples: Recycled<&'static [f32]> = Recycled::default();
        let mut kept_views: Recycled<FrameChunk<'static>> = Recycled::default();
        // Hand chunk `chunk`, read as `views`, to `process` channel by channel, reporting each;
        // `false` once the run is cancelled, the in-flight channel completed and the partial output
        // left for the caller to discard.
        let mut reduce = |views: &[FrameChunk<'_>], chunk: usize| {
            let rows = &chunks[chunk];
            let mut samples: Vec<&[f32]> = kept_samples.take();
            let mut completed = true;
            for channel in 0..channel_count {
                samples.clear();
                samples.extend(views.iter().map(|view| view.channels[channel]));
                process(
                    &mut output.channel_mut(channel)[rows.start * width..rows.end * width],
                    ChunkCtx {
                        frames: &samples,
                        chunks: views,
                        width,
                        channel,
                        rows: rows.clone(),
                        read_rows: self.read_rows(rows, rows_beside),
                    },
                );
                self.monitor.progress.report(
                    chunk * channel_count + channel + 1,
                    chunks.len() * channel_count,
                    StackingStage::Combining,
                );
                if self.monitor.cancel.is_cancelled() {
                    completed = false;
                    break;
                }
            }
            kept_samples.put(samples);
            completed
        };
        if !self.tier.spills() {
            for chunk in 0..chunks.len() {
                let mut views: Vec<FrameChunk<'_>> = kept_views.take();
                views.extend(
                    frames
                        .iter()
                        .map(|frame| FrameChunk::borrowed(frame, read(chunk))),
                );
                let completed = reduce(&views, chunk);
                kept_views.put(views);
                if !completed {
                    break;
                }
            }
            return;
        }
        let Some(chunk_pixels) = (0..chunks.len()).map(|chunk| read(chunk).len()).max() else {
            return;
        };
        let mut cur = ChunkCopy::new(frames, chunk_pixels);
        let mut next = ChunkCopy::new(frames, chunk_pixels);
        let cancel = &self.monitor.cancel;
        if cur.fill(frames, read(0), cancel).is_err() {
            return;
        }
        for chunk in 0..chunks.len() {
            let completed = thread::scope(|scope| {
                let reading = (chunk + 1 < chunks.len()).then(|| {
                    scope.spawn("lumos-prefetch", || {
                        next.fill(frames, read(chunk + 1), cancel)
                    })
                });
                let mut views: Vec<FrameChunk<'_>> = kept_views.take();
                cur.views_into(frames, &mut views);
                let completed = reduce(&views, chunk);
                kept_views.put(views);
                let read = reading.is_none_or(|reading| {
                    let read = reading.join().expect("the chunk reader does not panic");
                    read.is_ok()
                });
                completed && read
            });
            if !completed {
                break;
            }
            mem::swap(&mut cur, &mut next);
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::combine::stored_set::StoredSet;
    use crate::frame::admitted::Admitted;
    use crate::frame::frame_quality::FrameQuality;
    use crate::frame_store::storage_tier::StorageTier;
    use crate::frame_store::stored_frame::StoredFrame;
    use crate::image::frame::{Frame, Samples};
    use crate::progress::progress_monitor::ProgressMonitor;

    impl StoredSet {
        /// A resident set of decoded images, as [`Self::load`] stores them without the file
        /// round-trip: nothing here was warped, so a frame carries quality only when its source
        /// declared pixels with no measurement.
        pub(crate) fn from_images<S: Samples>(images: Vec<Frame<S>>) -> Self {
            let frames = images
                .into_iter()
                .map(|image| {
                    let admitted = Admitted::measure(&image);
                    let quality = FrameQuality::for_unwarped(image.flag_counts());
                    StoredFrame::from_memory(image, quality, admitted)
                })
                .collect();
            Self::of_stage(
                frames,
                0,
                StorageTier::UNPLANNED,
                ProgressMonitor::unattended(),
            )
            .expect("test images agree")
        }

        pub(crate) fn frames_mut(&mut self) -> &mut [StoredFrame] {
            &mut self.frames
        }
    }
}

#[cfg(test)]
mod tests;
