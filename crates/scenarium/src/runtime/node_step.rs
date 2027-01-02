//! [`NodeStep`]: how far a running node is, and [`StepReporter`], the handle it says so through.

use crate::identity::program_id::ProgramId;
use crate::runtime::node_sink::{NodeNews, NodeSink};

/// How far the running node is, in steps of its own; `done <= total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeStep {
    /// What the steps are of, as the editor shows it: "Registering".
    pub label: &'static str,
    pub done: usize,
    pub total: usize,
}

/// Reports the steps of one node, from any thread; nowhere where the engine runs without a worker.
///
/// It holds the node it was made for, so a report from work that outlives its node cannot name
/// another.
#[derive(Clone, Debug)]
pub struct StepReporter {
    program_id: ProgramId,
    sink: Option<NodeSink>,
}

impl StepReporter {
    pub(crate) const fn new(program_id: ProgramId, sink: Option<NodeSink>) -> Self {
        Self { program_id, sink }
    }

    /// # Panics
    /// On a step past its total.
    pub fn report(&self, step: NodeStep) {
        assert!(step.done <= step.total, "{step:?} is past its total");
        if let Some(sink) = &self.sink {
            sink.send(self.program_id, NodeNews::Step(step));
        }
    }
}
