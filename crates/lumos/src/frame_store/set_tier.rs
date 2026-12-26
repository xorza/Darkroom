//! [`SetTier`]: where each frame of one set of a run lies, by its place in the set alone, and
//! [`FrameHome`], where one of them does.

use std::ops::Range;

use crate::frame::admitted::Admitted;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::frame_buffers::{FrameBuffers, NewFrame};
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::storage_tier::StorageTier;
use crate::frame_store::stored_frame::{FrameWrite, SetKind, StoredFrame};

/// The end of a set, in the order its stage takes the frames, whose frames lie in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The next stage takes the frames in the same order, so those in memory leave it first.
    First,
    /// The stage before leaves its own set in the same order, so those in memory come to it as
    /// that one is gone: the two sets are never whole beside each other.
    Last,
}

/// Where each frame of a set of `frame_count` lies: at the places `resident` in memory, else in
/// the scratch of its tier. A frame's place alone says it, with no counter and no lock, so a run
/// repeats exactly.
#[derive(Debug, Clone)]
pub(crate) struct SetTier<'a> {
    scratch: Option<&'a RunScratch>,
    frame_count: usize,
    resident: Range<usize>,
}

/// Where one frame lies.
#[derive(Debug, Clone, Copy)]
pub(crate) enum FrameHome<'a> {
    Memory,
    Disk(&'a RunScratch),
}

/// A frame as it was stored, and the buffers it came in when they were written rather than moved
/// in, for their producer to fill again.
#[derive(Debug)]
pub(crate) struct Stored<B> {
    pub(crate) frame: StoredFrame,
    pub(crate) returned: Option<B>,
}

impl StorageTier {
    /// A set of `frame_count` frames in this tier, `resident_frames` of them at `end` in memory:
    /// every one, on a tier that spills none.
    pub(crate) fn set(&self, frame_count: usize, resident_frames: usize, end: End) -> SetTier<'_> {
        let resident = resident_frames.min(frame_count);
        SetTier {
            scratch: self.scratch(),
            frame_count,
            resident: match end {
                End::First => 0..resident,
                End::Last => frame_count - resident..frame_count,
            },
        }
    }
}

impl<'a> SetTier<'a> {
    pub(crate) fn home(&self, place: usize) -> FrameHome<'a> {
        debug_assert!(place < self.frame_count, "a place of the set");
        match self.scratch {
            Some(scratch) if !self.resident.contains(&place) => FrameHome::Disk(scratch),
            _ => FrameHome::Memory,
        }
    }

    /// Where the frame stored after every other lies.
    pub(crate) fn last(&self) -> FrameHome<'a> {
        self.home(self.frame_count - 1)
    }
}

impl FrameHome<'_> {
    /// Keep one frame of a set of `set`, as its admission found it: moved in whole in memory,
    /// written to the scratch and mapped back on the disk, which hands its buffers back.
    pub(crate) fn store<B: FrameBuffers>(
        self,
        buffers: B,
        admitted: Admitted,
        set: SetKind,
    ) -> Result<Stored<B>, FrameStoreError> {
        let pixel_area = buffers.pixel_area();
        let on_grid = |frame| StoredFrame {
            pixel_area,
            ..frame
        };
        match self {
            Self::Memory => {
                let NewFrame { image, quality, .. } = buffers.into_new();
                Ok(Stored {
                    frame: on_grid(StoredFrame::from_memory(image, quality, admitted)),
                    returned: None,
                })
            }
            Self::Disk(scratch) => {
                let frame = FrameWrite {
                    image: buffers.image(),
                    quality: buffers.quality(),
                    set,
                    admitted,
                }
                .write(scratch)?;
                Ok(Stored {
                    frame: on_grid(frame),
                    returned: Some(buffers),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use common::TempDir;

    use crate::frame_store::run_scratch::RunScratch;
    use crate::frame_store::set_tier::{End, FrameHome};
    use crate::frame_store::storage_tier::{CombineBudget, StorageTier};
    use crate::memory::budget::Budget;

    /// Of five frames two lie in memory, the first or the last; of a set of one, which lost the
    /// others, the one does; and a tier that spills nothing keeps every frame there.
    #[test]
    fn a_frames_place_says_where_it_lies() {
        let dir = TempDir::new("set_tier");
        let spilling = StorageTier::Spilled {
            scratch: RunScratch::create(dir.path()).unwrap(),
            combine: CombineBudget::new(Budget::new(1, 1)),
        };
        let homes = |tier: &StorageTier, count: usize, resident: usize, end| -> Vec<bool> {
            let set = tier.set(count, resident, end);
            let in_memory = |home| matches!(home, FrameHome::Memory);
            assert_eq!(in_memory(set.last()), in_memory(set.home(count - 1)));
            (0..count).map(|place| in_memory(set.home(place))).collect()
        };
        assert_eq!(
            homes(&spilling, 5, 2, End::First),
            [true, true, false, false, false]
        );
        assert_eq!(
            homes(&spilling, 5, 2, End::Last),
            [false, false, false, true, true]
        );
        assert_eq!(homes(&spilling, 1, 2, End::Last), [true]);
        assert_eq!(homes(&spilling, 2, 0, End::First), [false; 2]);
        assert_eq!(homes(&StorageTier::UNPLANNED, 3, 0, End::Last), [true; 3]);
    }
}
