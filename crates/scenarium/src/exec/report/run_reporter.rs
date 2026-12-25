//! [`RunReporter`]: where a run's live feedback goes, and the [`RunPhase`] it reports.

use std::fmt::Debug;
use std::time::Instant;

use crate::identity::program_id::ProgramId;
use crate::runtime::node_step::NodeStep;

/// Where one node's lambda is: started at `at`, at a step of its own, or finished after
/// `elapsed_secs` with or without its outputs. A cancelled lambda reports no finish, and the work it
/// left behind may report a step after the node, the run or the program ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RunPhase {
    Started { at: Instant },
    Working(NodeStep),
    Succeeded { elapsed_secs: f64 },
    Failed { elapsed_secs: f64 },
}

/// Where a run's live feedback goes: node progress before and after each lambda. The run loop
/// calls it directly on its own thread, in event order, so a report is published as it occurs. A
/// lambda's steps come from threads of its own, through the
/// [`StepReporter`](crate::runtime::node_step::StepReporter).
pub(crate) trait RunReporter: Send + Debug {
    fn progress(&mut self, program_id: ProgramId, phase: RunPhase);
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::exec::report::run_reporter::{RunPhase, RunReporter};
    use crate::identity::program_id::ProgramId;

    /// Discards a run's live feedback; test-only, as production always has a host listening.
    #[derive(Debug, Default)]
    pub(crate) struct DiscardedReports;

    impl RunReporter for DiscardedReports {
        fn progress(&mut self, _node_id: ProgramId, _phase: RunPhase) {}
    }

    /// Records everything a run reports, in order.
    #[derive(Debug, Default)]
    pub(crate) struct CollectingReporter {
        pub(crate) progress: Vec<(ProgramId, RunPhase)>,
    }

    impl RunReporter for CollectingReporter {
        fn progress(&mut self, program_id: ProgramId, phase: RunPhase) {
            self.progress.push((program_id, phase));
        }
    }
}
