//! [`MemoryStage`]: one stage of a run, in what it holds, and how wide a budget lets it run.

use crate::memory::budget::Budget;

/// The fewest rows a combine reads at once, so a tight budget still makes progress.
pub(super) const MIN_CHUNK_ROWS: usize = 64;

/// One stage of a run, in what it holds: what it keeps of each frame once done with it, beyond
/// what the caller held; what it holds beside the frames for its whole length; and what one unit
/// of its work adds while in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MemoryStage {
    pub(crate) kept_bytes: usize,
    pub(crate) held_bytes: usize,
    pub(crate) in_flight_bytes: usize,
    pub(crate) units: Units,
    pub(crate) set: FrameSet,
}

/// Which frames a stage leaves behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameSet {
    /// A set of its own, one frame for each it takes from the set before.
    Stored,
    /// The set before, where it lies.
    Read,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Units {
    /// Frames, as many at once as the budget and the workers allow. A frame in work of a set that
    /// is not whole in memory holds itself too, which no kept set holds for it.
    Frames,
    /// Frames, one at a time.
    Serial,
    /// No work of its own beside what it holds: a pass over the frames as they lie.
    Whole,
    /// The output's `rows`, [`MIN_CHUNK_ROWS`] at once at least unless there are fewer. Of a set
    /// whole in memory the frames are read where they lie, all rows at once; else a row holds
    /// `in_flight` of the frames' planes.
    Rows(usize),
}

/// Whether the set a stage stores or reads is whole in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    Whole,
    Part,
}

/// How wide a stage runs: its units at once, and the bytes its narrowest step holds past the
/// budget anyway, so the run makes progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Width {
    pub(crate) units: usize,
    pub(crate) overcommit_bytes: u64,
}

impl MemoryStage {
    const fn unit_bytes(&self, placement: Placement) -> u64 {
        (match (self.units, placement) {
            (Units::Whole, _) | (Units::Rows(_), Placement::Whole) => 0,
            (Units::Frames | Units::Serial, Placement::Part) => {
                self.in_flight_bytes.saturating_add(self.kept_bytes)
            }
            (Units::Frames | Units::Serial | Units::Rows(_), _) => self.in_flight_bytes,
        }) as u64
    }

    /// The units of its narrowest step.
    pub(super) fn narrowest(&self) -> usize {
        match self.units {
            Units::Frames | Units::Serial | Units::Whole => 1,
            Units::Rows(rows) => MIN_CHUNK_ROWS.min(rows),
        }
    }

    /// The bytes this stage holds with `units` in flight beside `set_bytes` of frames, its set
    /// placed as `placement` says.
    pub(crate) const fn peak_bytes(
        &self,
        units: usize,
        placement: Placement,
        set_bytes: u64,
    ) -> u64 {
        set_bytes
            .saturating_add(self.held_bytes as u64)
            .saturating_add(self.unit_bytes(placement).saturating_mul(units as u64))
    }

    /// The most frames of `frame_bytes` each that `budget` holds beside this stage with `units` in
    /// flight; any number of frames that take nothing.
    pub(super) fn frames_beside(
        &self,
        budget: Budget,
        units: usize,
        placement: Placement,
        frame_bytes: usize,
    ) -> usize {
        budget
            .usable()
            .saturating_sub(self.peak_bytes(units, placement, 0))
            .checked_div(frame_bytes as u64)
            .map_or(usize::MAX, |frames| {
                usize::try_from(frames).unwrap_or(usize::MAX)
            })
    }

    /// The width under `budget` of this stage over `frames` frames beside `set_bytes` of them, its
    /// set placed as `placement` says.
    pub(crate) fn width(
        &self,
        budget: Budget,
        frames: usize,
        placement: Placement,
        set_bytes: u64,
    ) -> Width {
        let floor = self.narrowest();
        let most = match self.units {
            Units::Frames => budget.workers().min(frames).max(1),
            Units::Serial | Units::Whole => 1,
            Units::Rows(rows) => rows,
        };
        let free = budget
            .usable()
            .saturating_sub(self.peak_bytes(0, placement, set_bytes));
        let units = match free.checked_div(self.unit_bytes(placement)) {
            Some(fit) => usize::try_from(fit)
                .unwrap_or(usize::MAX)
                .clamp(floor, most),
            None => most,
        };
        Width {
            units,
            overcommit_bytes: self
                .peak_bytes(floor, placement, set_bytes)
                .saturating_sub(budget.usable()),
        }
    }
}
