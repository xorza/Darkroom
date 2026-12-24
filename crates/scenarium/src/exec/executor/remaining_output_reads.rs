//! [`RemainingOutputReads`]: how many planned reads each output of a run is still owed.

use crate::containers::col::Col;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::idx::{NodeIdx, OutputIdx};
use crate::exec::schedule::RunSchedule;

#[derive(Default, Debug)]
pub(super) struct RemainingOutputReads {
    pub(super) counts: Col<OutputIdx, u32>,
}

impl RemainingOutputReads {
    pub(super) fn seed(&mut self, schedule: &RunSchedule) {
        self.counts.clone_from(&schedule.outputs.readers);
    }

    pub(super) fn is_last(&self, output_idx: OutputIdx) -> bool {
        self.counts[output_idx] == 1
    }

    pub(super) fn consume(&mut self, output_idx: OutputIdx) -> bool {
        let remaining = &mut self.counts[output_idx];
        debug_assert!(
            *remaining > 0,
            "read an output more often than the resolved run counted"
        );
        *remaining = remaining.wrapping_sub(1);
        *remaining == 0
    }

    pub(super) fn node_drained(&self, program: &CompiledGraph, node_idx: NodeIdx) -> bool {
        self.counts[program[node_idx].outputs]
            .iter()
            .all(|remaining| *remaining == 0)
    }
}
