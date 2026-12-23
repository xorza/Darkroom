//! [`FitSide`]: one frame of a pair as its fit reads it.

use crate::combine::error::StackError;
use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::error::Cancelled;
use crate::frame::admitted::Admitted;
use crate::frame_store::frame_buffers::FrameBuffers;
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_plane::StoredPlane;
use common::CancelToken;

/// One frame of a pair: its whole planes, wherever they lie, and what its source measured.
#[derive(Debug)]
pub(crate) struct FitSide<'a> {
    /// The frame's place in its set, which an error names.
    pub(crate) idx: usize,
    pub(crate) planes: FrameChunk<'a>,
    pub(crate) admitted: &'a Admitted,
    /// As [`StoredFrame::samples`].
    samples: Option<&'a [StoredPlane]>,
}

impl<'a> FitSide<'a> {
    /// Frame `idx` of `frames`.
    pub(crate) fn of_stored(frames: &'a [StoredFrame], idx: usize) -> Self {
        let frame = &frames[idx];
        Self {
            idx,
            planes: FrameChunk::borrowed(frame, 0..frame.image.desc.pixel_count()),
            admitted: &frame.admitted,
            samples: frame.samples.as_deref(),
        }
    }

    /// Frame `idx` in RAM as its producer leaves it, `buffers`, measured as `admitted`.
    pub(crate) fn of_buffers(
        idx: usize,
        buffers: &'a impl FrameBuffers,
        admitted: &'a Admitted,
    ) -> Self {
        Self {
            idx,
            planes: FrameChunk::of_buffers(buffers),
            admitted,
            samples: None,
        }
    }

    /// The samples of `slot` the frame gathered as it was stored, over every pixel; `None` for a
    /// frame that gathered none.
    pub(crate) fn stored_samples(&self, slot: usize) -> Option<&'a [f32]> {
        let samples = &self.samples?[slot];
        Some(samples.chunk(0..samples.samples()))
    }

    /// The values of `channel` at the ascending `idxs`, into `samples`.
    pub(crate) fn gather(
        &self,
        channel: usize,
        idxs: &[usize],
        samples: &mut Vec<f32>,
        cancel: &CancelToken,
    ) -> Result<(), StackError> {
        debug_assert!(idxs.is_sorted(), "the sample indices ascend");
        let values = self.planes.channels[channel];
        samples.clear();
        samples.reserve_exact(idxs.len());
        for chunk in idxs.chunks(CancelToken::POLL_CHUNK) {
            Cancelled::check(cancel)?;
            samples.extend(chunk.iter().map(|&idx| values[idx]));
        }
        Ok(())
    }
}
