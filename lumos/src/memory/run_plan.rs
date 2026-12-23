//! [`RunPlan`]: the tier one run keeps its frames in, and how wide each of its stages runs.

use arrayvec::ArrayVec;

use crate::memory::budget::Budget;
use crate::memory::stage::{Placement, Stage, Units, Width};

/// The most stages a run has.
pub(crate) const MAX_STAGES: usize = 4;

/// The tier one run keeps its frames in, and how wide each of its stages runs under its budget:
/// the one rule every entry decides with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunPlan {
    pub(crate) resident: bool,
    pub(crate) budget: Budget,
    widths: ArrayVec<Width, MAX_STAGES>,
    /// The most bytes a stage that is not the combine holds past the budget: zero for a resident
    /// run, which fits whole. The combine plans its own rows again once it sees the frames.
    pub(crate) other_overcommit: u64,
    /// The bytes the run holds at its largest stage, each at its width.
    pub(crate) peak_bytes: u64,
}

impl RunPlan {
    /// Plan `frame_count` frames through `stages` under `budget`.
    ///
    /// The run stays resident when every stage's narrowest step fits beside the whole set as that
    /// stage keeps it: each frame at the larger of what the stage before kept of it and what this
    /// one keeps, since frames not yet through are as they came. Otherwise every frame lies on disk
    /// between its stages and only the frames in work are in memory. Each stage then runs as wide
    /// as what is left allows.
    pub(crate) fn of(frame_count: usize, stages: &[Stage], budget: Budget) -> Self {
        debug_assert!(frame_count > 0, "a run plans one frame at least");
        let kept_sets: ArrayVec<u64, MAX_STAGES> = stages
            .iter()
            .scan(0, |before, stage| {
                let set =
                    ((*before).max(stage.kept_bytes) as u64).saturating_mul(frame_count as u64);
                *before = stage.kept_bytes;
                Some(set)
            })
            .collect();
        let resident = stages.iter().zip(&kept_sets).all(|(stage, &kept_set)| {
            stage
                .width(budget, frame_count, Placement::Resident { kept_set })
                .overcommit_bytes
                == 0
        });
        let placement = |kept_set| {
            if resident {
                Placement::Resident { kept_set }
            } else {
                Placement::Spilled
            }
        };
        let widths: ArrayVec<Width, MAX_STAGES> = stages
            .iter()
            .zip(&kept_sets)
            .map(|(stage, &kept_set)| stage.width(budget, frame_count, placement(kept_set)))
            .collect();
        let peak_bytes = stages
            .iter()
            .zip(&kept_sets)
            .zip(&widths)
            .map(|((stage, &kept_set), width)| stage.peak_bytes(width.units, placement(kept_set)))
            .max()
            .unwrap_or(0);
        let other_overcommit = stages
            .iter()
            .zip(&widths)
            .filter(|(stage, _)| !matches!(stage.units, Units::Rows(_)))
            .map(|(_, width)| width.overcommit_bytes)
            .max()
            .unwrap_or(0);
        Self {
            resident,
            budget,
            widths,
            other_overcommit,
            peak_bytes,
        }
    }

    pub(crate) fn width(&self, stage: usize) -> usize {
        self.widths[stage].units
    }
}
