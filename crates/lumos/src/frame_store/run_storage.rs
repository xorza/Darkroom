//! [`RunStorage`]: where one run reads its frames from and writes them to.

use std::path::Path;

use crate::frame_store::decode_cache::DecodeCache;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::storage_tier::StorageTier;
use crate::memory::run_plan::RunPlan;

/// Where one run reads its frames from and writes them to: the decode cache, when the run keeps
/// one and decodes files, and the scratch its tier spills to. Both live under the run's cache
/// directory, so one disk holds everything the run writes, and one check covers it. A view: the
/// decode cache is its file set's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RunStorage<'a> {
    cache_dir: &'a Path,
    kept: Option<&'a DecodeCache>,
}

/// The bytes a run writes to its disk: `kept_bytes`, the frames the decode cache does not hold
/// yet; `spilled_frame_bytes`, each frame that does not lie in memory all through; and
/// `spilled_beside_bytes`, once, when the tier spills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunWrites {
    pub(crate) kept_bytes: u64,
    pub(crate) spilled_frame_bytes: u64,
    pub(crate) spilled_beside_bytes: u64,
}

impl<'a> RunStorage<'a> {
    /// The storage under `cache_dir` of a run that reads its frames through `kept`, when it keeps
    /// a decode cache: one whose frames the caller holds decodes nothing, and keeps none.
    pub(crate) const fn new(cache_dir: &'a Path, kept: Option<&'a DecodeCache>) -> Self {
        Self { cache_dir, kept }
    }

    pub(crate) const fn kept(self) -> Option<&'a DecodeCache> {
        self.kept
    }

    /// The tier `plan` keeps the run's frames in, once the disk is known to hold what the run
    /// writes there.
    ///
    /// # Errors
    ///
    /// The scratch cannot be made, or [`FrameStoreError::InsufficientSpace`].
    pub(super) fn tier(
        self,
        plan: &RunPlan,
        writes: RunWrites,
    ) -> Result<StorageTier, FrameStoreError> {
        let tier = StorageTier::for_plan(plan, self.cache_dir)?;
        match (tier.scratch(), self.kept) {
            (Some(scratch), _) => scratch.ensure_space(
                writes
                    .spilled_frame_bytes
                    .saturating_mul(plan.spilled_frames() as u64)
                    .saturating_add(writes.spilled_beside_bytes)
                    .saturating_add(writes.kept_bytes),
            ),
            (None, Some(kept)) => kept.ensure_space(writes.kept_bytes),
            (None, None) => {
                debug_assert_eq!(writes.kept_bytes, 0, "a run without a cache keeps nothing");
                Ok(())
            }
        }?;
        Ok(tier)
    }
}

#[cfg(test)]
mod tests {
    use common::{FileSystem, TempDir};

    use crate::frame_store::decode_cache::DecodeCache;
    use crate::frame_store::error::FrameStoreError;
    use crate::frame_store::run_storage::{RunStorage, RunWrites};
    use crate::memory::budget::Budget;
    use crate::memory::memory_stage::{FrameSet, MemoryStage, Units};
    use crate::memory::run_plan::RunPlan;

    /// What a run writes is checked against its disk as one: the decode cache's writes alone on a
    /// resident tier, which spills nothing, and both on a spilled one. With `free` bytes free,
    /// `share` = 0.6 · `free` kept and as much spilled each fit, and together, 1.2 · `free`, do
    /// not: the run is refused with the sum. A frame of 48 bytes fits a budget of 2³⁰ and not one
    /// of 10. Of four such frames a budget of 150 keeps two, as one in work takes 48 of it, so two
    /// are written, and what is written beside the frames is written once.
    #[test]
    fn the_disk_holds_everything_the_run_writes_or_the_run_is_refused() {
        let dir = TempDir::new("run_storage_disk");
        let cache = DecodeCache::open(dir.path()).unwrap();
        let storage = RunStorage::new(dir.path(), Some(&cache));
        let free = FileSystem::free_space(dir.path()).expect("the test's disk is read");
        let share = free / 10 * 6;
        let frame = [MemoryStage {
            kept_bytes: 48,
            held_bytes: 0,
            in_flight_bytes: 0,
            units: Units::Frames,
            set: FrameSet::Stored,
        }];
        let resident = RunPlan::of(1, 0, &frame, Budget::new(1 << 30, 1));
        let spilled = RunPlan::of(1, 0, &frame, Budget::new(10, 1));
        let tier = |plan, kept, spilled| {
            storage.tier(
                plan,
                RunWrites {
                    kept_bytes: kept,
                    spilled_frame_bytes: spilled,
                    spilled_beside_bytes: 0,
                },
            )
        };

        assert!(!tier(&resident, share, share).unwrap().spills());
        assert!(tier(&spilled, share, 0).unwrap().spills());
        assert!(tier(&spilled, 0, share).unwrap().spills());
        for (plan, kept, spilled) in [(&resident, 2 * share, 0), (&spilled, share, share)] {
            assert!(matches!(
                tier(plan, kept, spilled),
                Err(FrameStoreError::InsufficientSpace { needed, .. }) if needed == 2 * share
            ));
        }

        let part = RunPlan::of(4, 0, &frame, Budget::new(150, 1));
        let beside = |spilled_beside_bytes| {
            storage.tier(
                &part,
                RunWrites {
                    kept_bytes: 0,
                    spilled_frame_bytes: free / 10 * 4,
                    spilled_beside_bytes,
                },
            )
        };
        assert!(beside(0).unwrap().spills());
        assert!(matches!(
            beside(share),
            Err(FrameStoreError::InsufficientSpace { needed, .. })
                if needed == 2 * (free / 10 * 4) + share
        ));
    }
}
