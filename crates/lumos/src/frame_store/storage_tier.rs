//! [`StorageTier`]: where a run may keep its frames, decided once from its memory plan.

use std::path::Path;

use crate::frame_store::error::FrameStoreError;
use crate::frame_store::run_scratch::RunScratch;
use crate::memory::budget::Budget;
use crate::memory::run_plan::RunPlan;

/// Where a whole run keeps its frames: every one in memory, or each where its place in its set
/// says ([`SetTier`](crate::frame_store::set_tier::SetTier)), in memory or through the frame
/// store's memory maps. Chosen once from the run's [`RunPlan`] and read by every stage that stores
/// a frame or sizes a combine chunk, so none can disagree.
#[derive(Debug)]
pub(crate) enum StorageTier {
    /// Every plane in RAM: the combine walks whole planes and needs no budget. `overcommit_bytes`
    /// is what the run holds past its budget anyway, where every frame is its caller's, and
    /// `planned_peak_bytes` the peak its plan expects; `None` for frames handed over with no plan.
    Resident {
        overcommit_bytes: u64,
        planned_peak_bytes: Option<u64>,
    },
    /// Planes in `scratch`, memory-mapped back, of the frames past those in memory, and read in row
    /// chunks `combine` budgets.
    Spilled {
        scratch: RunScratch,
        combine: CombineBudget,
    },
}

/// What a spilled combine plans its rows against: the run's budget, the bytes the run holds beside
/// the combine for its whole pass, those it holds of each frame in memory, and the most the run's
/// other stages hold past the budget, which the run reports with the combine's own, as it reports
/// the peak its plan expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CombineBudget {
    pub(crate) budget: Budget,
    pub(crate) beside_bytes: usize,
    pub(crate) frame_bytes: usize,
    pub(crate) other_overcommit: u64,
    pub(crate) planned_peak_bytes: Option<u64>,
}

impl CombineBudget {
    /// `budget` alone: nothing beside the combine, no frame in memory, nothing past the budget and
    /// no plan.
    pub(crate) const fn new(budget: Budget) -> Self {
        Self {
            budget,
            beside_bytes: 0,
            frame_bytes: 0,
            other_overcommit: 0,
            planned_peak_bytes: None,
        }
    }
}

impl StorageTier {
    /// Every plane in RAM, for frames handed over with no plan.
    pub(crate) const UNPLANNED: Self = Self::Resident {
        overcommit_bytes: 0,
        planned_peak_bytes: None,
    };

    /// Resident when `plan` keeps every frame in memory; else with a scratch under `cache_dir` for
    /// the rest, its combine budgeted against the plan's budget. The disk is checked by
    /// [`RunStorage::tier`](crate::frame_store::run_storage::RunStorage::tier), which knows
    /// everything else the run writes there.
    ///
    /// # Errors
    ///
    /// The scratch cannot be made.
    pub(crate) fn for_plan(plan: &RunPlan, cache_dir: &Path) -> Result<Self, FrameStoreError> {
        let other_overcommit = plan.other_overcommit;
        if other_overcommit > 0 {
            tracing::warn!(
                overcommit_bytes = other_overcommit,
                "the smallest step of a stage does not fit the memory budget"
            );
        }
        if plan.is_whole() {
            return Ok(Self::Resident {
                overcommit_bytes: other_overcommit,
                planned_peak_bytes: Some(plan.peak_bytes),
            });
        }
        Ok(Self::Spilled {
            scratch: RunScratch::create(cache_dir)?,
            combine: CombineBudget {
                frame_bytes: plan.combined_bytes,
                other_overcommit,
                planned_peak_bytes: Some(plan.peak_bytes),
                ..CombineBudget::new(plan.budget)
            },
        })
    }

    pub(crate) const fn planned_peak_bytes(&self) -> Option<u64> {
        match self {
            Self::Resident {
                planned_peak_bytes, ..
            } => *planned_peak_bytes,
            Self::Spilled { combine, .. } => combine.planned_peak_bytes,
        }
    }

    pub(crate) const fn scratch(&self) -> Option<&RunScratch> {
        match self {
            Self::Resident { .. } => None,
            Self::Spilled { scratch, .. } => Some(scratch),
        }
    }

    pub(crate) const fn spills(&self) -> bool {
        matches!(self, Self::Spilled { .. })
    }

    /// This tier, its combine leaving room for `bytes` the run holds beside it for its whole pass.
    pub(super) const fn holding_beside(mut self, bytes: usize) -> Self {
        if let Self::Spilled { combine, .. } = &mut self {
            combine.beside_bytes = bytes;
        }
        self
    }
}
