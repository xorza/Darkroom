//! [`NodeStep`]: how far a running node is, and [`StepReporter`], the handle it says so through.

use std::fmt;
use std::sync::Arc;

use crate::identity::program_id::ProgramId;

/// How far the running node is, in steps of its own; `done <= total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeStep {
    /// What the steps are of, as the editor shows it: "Registering".
    pub label: &'static str,
    pub done: usize,
    pub total: usize,
}

/// Where the steps of every node go, from the thread that reports them.
#[derive(Clone)]
pub(crate) struct StepSink(Arc<dyn Fn(ProgramId, NodeStep) + Send + Sync>);

impl StepSink {
    pub(crate) fn new(sink: impl Fn(ProgramId, NodeStep) + Send + Sync + 'static) -> Self {
        Self(Arc::new(sink))
    }
}

impl fmt::Debug for StepSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StepSink")
    }
}

/// Reports the steps of one node, from any thread; nowhere where the engine runs without a worker.
///
/// It holds the node it was made for, so a report from work that outlives its node cannot name
/// another.
#[derive(Clone, Debug)]
pub struct StepReporter {
    program_id: ProgramId,
    sink: Option<StepSink>,
}

impl StepReporter {
    pub(crate) const fn new(program_id: ProgramId, sink: Option<StepSink>) -> Self {
        Self { program_id, sink }
    }

    /// # Panics
    /// On a step past its total.
    pub fn report(&self, step: NodeStep) {
        assert!(step.done <= step.total, "{step:?} is past its total");
        if let Some(StepSink(sink)) = &self.sink {
            sink(self.program_id, step);
        }
    }
}
