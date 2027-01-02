//! [`NodeSink`]: the one way out for what a running node tells the host.

use std::fmt;
use std::sync::Arc;

use crate::data::dynamic_value::DynamicValue;
use crate::identity::program_id::ProgramId;
use crate::runtime::node_step::NodeStep;

/// What a node says while it runs.
#[derive(Debug)]
pub(crate) enum NodeNews {
    /// How far it is, from any thread.
    Step(NodeStep),
    /// A value for the host to show.
    Value(DynamicValue),
}

/// Where the news of every node goes, called on the thread that has it.
#[derive(Clone)]
pub(crate) struct NodeSink(Arc<dyn Fn(ProgramId, NodeNews) + Send + Sync>);

impl NodeSink {
    pub(crate) fn new(sink: impl Fn(ProgramId, NodeNews) + Send + Sync + 'static) -> Self {
        Self(Arc::new(sink))
    }

    pub(crate) fn send(&self, program_id: ProgramId, news: NodeNews) {
        (self.0)(program_id, news);
    }
}

impl fmt::Debug for NodeSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NodeSink")
    }
}
