//! [`RunPlan`]: how many frames of each of its sets one run keeps in memory, and how wide each of
//! its stages runs.

use std::ops::Range;

use arrayvec::ArrayVec;

use crate::memory::budget::Budget;
use crate::memory::memory_stage::{FrameSet, MemoryStage, Placement, Units, Width};

/// The most stages a run has.
pub(crate) const MAX_STAGES: usize = 4;

/// How many frames of each of its sets one run keeps in memory, and how wide each of its stages
/// runs under its budget: the one rule every entry decides with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunPlan {
    pub(crate) budget: Budget,
    frame_count: usize,
    stages: ArrayVec<StagePlan, MAX_STAGES>,
    /// The bytes of a frame in memory as the combine reads it.
    pub(crate) combined_bytes: usize,
    /// The most bytes a stage that is not the combine holds past the budget. The combine plans its
    /// own rows again once it sees the frames.
    pub(crate) other_overcommit: u64,
    /// The bytes the run holds at its largest stage, each at its width.
    pub(crate) peak_bytes: u64,
}

/// One stage as a [`RunPlan`] runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StagePlan {
    pub(crate) width: Width,
    /// How many frames of the set it stores, or reads, lie in memory.
    pub(crate) resident_frames: usize,
    set: FrameSet,
}

impl RunPlan {
    /// Plan `frame_count` frames through `stages` under `budget`, `before_bytes` of them in memory
    /// until the first stage takes them, as an earlier plan left them.
    ///
    /// A set stays whole where the narrowest step of its stage, of those that read it and of the
    /// next one that stores its own fits beside it. Otherwise its stage runs as wide as what waits
    /// for it leaves room for, and what that width leaves of the budget holds as many frames of
    /// the set as every later one of those steps fits beside. Those are the first of a set the
    /// next stage takes in order and the last of one a stage makes of such a set, so what waits
    /// falls as what stays rises, and the two are never more than the larger of them.
    pub(crate) fn of(
        frame_count: usize,
        before_bytes: u64,
        stages: &[MemoryStage],
        budget: Budget,
    ) -> Self {
        debug_assert!(frame_count > 0, "a run plans one frame at least");
        debug_assert_eq!(stages[0].set, FrameSet::Stored, "no set before the first");
        let sets = Sets {
            frame_count,
            stages,
            budget,
        };
        let bytes =
            |frames: usize, frame_bytes: usize| (frame_bytes as u64).saturating_mul(frames as u64);
        let (mut before, mut resident) = (before_bytes, 0);
        let mut plan = Self {
            budget,
            frame_count,
            stages: ArrayVec::new(),
            combined_bytes: 0,
            other_overcommit: 0,
            peak_bytes: 0,
        };
        for (idx, stage) in stages.iter().enumerate() {
            let mut stage = *stage;
            let frame_bytes = sets.frame_bytes(idx);
            let (width, placement, set_bytes) = match stage.set {
                FrameSet::Stored
                    if sets.fits_whole(idx)
                        && stage.peak_bytes(stage.narrowest(), Placement::Whole, before)
                            <= budget.usable() =>
                {
                    resident = frame_count;
                    let set_bytes = before.max(bytes(frame_count, frame_bytes));
                    let width = stage.width(budget, frame_count, Placement::Whole, set_bytes);
                    (width, Placement::Whole, set_bytes)
                }
                FrameSet::Stored => {
                    let width = stage.width(budget, frame_count, Placement::Part, before);
                    resident = stage
                        .frames_beside(budget, width.units, Placement::Part, frame_bytes)
                        .min(sets.later_steps_allow(idx, Placement::Part));
                    let set_bytes = before.max(bytes(resident, frame_bytes));
                    (width, Placement::Part, set_bytes)
                }
                FrameSet::Read => {
                    let placement = if resident == frame_count {
                        Placement::Whole
                    } else {
                        Placement::Part
                    };
                    if matches!(stage.units, Units::Rows(_)) {
                        plan.combined_bytes = frame_bytes;
                        stage = mapped_rows(stage, frame_count - resident, frame_count);
                    }
                    let set_bytes = bytes(resident, frame_bytes);
                    let width = stage.width(budget, frame_count, placement, set_bytes);
                    (width, placement, set_bytes)
                }
            };
            plan.peak_bytes =
                plan.peak_bytes
                    .max(stage.peak_bytes(width.units, placement, set_bytes));
            if !matches!(stage.units, Units::Rows(_)) {
                plan.other_overcommit = plan.other_overcommit.max(width.overcommit_bytes);
            }
            plan.stages.push(StagePlan {
                width,
                resident_frames: resident,
                set: stage.set,
            });
            before = bytes(resident, stage.kept_bytes);
        }
        plan
    }

    pub(crate) fn stage(&self, stage: usize) -> StagePlan {
        self.stages[stage]
    }

    /// Whether every frame of every set lies in memory.
    pub(crate) fn is_whole(&self) -> bool {
        self.spilled_frames() == 0
    }

    /// The most frames that lie on the disk in one set or another.
    pub(crate) fn spilled_frames(&self) -> usize {
        self.stages
            .iter()
            .filter(|stage| stage.set == FrameSet::Stored)
            .map(|stage| self.frame_count - stage.resident_frames)
            .sum::<usize>()
            .min(self.frame_count)
    }
}

/// `stage`, a combine of `frame_count` frames, each row of its chunks priced for the `mapped` of
/// them it copies.
const fn mapped_rows(stage: MemoryStage, mapped: usize, frame_count: usize) -> MemoryStage {
    MemoryStage {
        in_flight_bytes: stage
            .in_flight_bytes
            .saturating_mul(mapped)
            .div_ceil(frame_count),
        ..stage
    }
}

/// The sets a run of `stages` keeps, and what each stage's narrowest step leaves of the budget for
/// them.
#[derive(Debug)]
struct Sets<'a> {
    frame_count: usize,
    stages: &'a [MemoryStage],
    budget: Budget,
}

impl Sets<'_> {
    /// The bytes of each frame of the set stage `idx` stores or reads, as long as that stage runs:
    /// one that reads a set leaves what it keeps once it is through.
    fn frame_bytes(&self, idx: usize) -> usize {
        let stage = &self.stages[idx];
        match stage.set {
            FrameSet::Stored => stage.kept_bytes,
            FrameSet::Read => stage.kept_bytes.max(self.stages[idx - 1].kept_bytes),
        }
    }

    /// The stages that read the set stage `idx` stores.
    fn readers(&self, idx: usize) -> Range<usize> {
        let end = (idx + 1..self.stages.len())
            .find(|&later| self.stages[later].set == FrameSet::Stored)
            .unwrap_or(self.stages.len());
        idx + 1..end
    }

    /// How many frames of `frame_bytes` lie beside the narrowest step of stage `idx`, of the run's
    /// at most.
    fn beside(&self, idx: usize, placement: Placement, frame_bytes: usize) -> usize {
        let stage = &self.stages[idx];
        stage
            .frames_beside(self.budget, stage.narrowest(), placement, frame_bytes)
            .min(self.frame_count)
    }

    /// How many frames of the set stage `idx` stores fit beside the narrowest step of every later
    /// stage they wait through: its readers', their set placed as `placement` says, and the one
    /// that takes them to its own.
    fn later_steps_allow(&self, idx: usize, placement: Placement) -> usize {
        let readers = self.readers(idx);
        let next = readers.end;
        let read = readers.map(|reader| self.beside(reader, placement, self.frame_bytes(reader)));
        let taken = (next < self.stages.len()).then(|| {
            let placement = if self.fits_whole(next) {
                Placement::Whole
            } else {
                Placement::Part
            };
            self.beside(next, placement, self.stages[next - 1].kept_bytes)
        });
        read.chain(taken).min().unwrap_or(self.frame_count)
    }

    /// Whether the set stage `idx` stores fits whole beside its narrowest step and every later one
    /// it waits through.
    fn fits_whole(&self, idx: usize) -> bool {
        self.beside(idx, Placement::Whole, self.frame_bytes(idx)) == self.frame_count
            && self.later_steps_allow(idx, Placement::Whole) == self.frame_count
    }
}
