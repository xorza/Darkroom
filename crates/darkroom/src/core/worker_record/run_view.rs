//! [`RunView`]: what the last run said of one node, whatever kind of node it is.

use crate::core::worker_record::{ExecStatus, InstanceRunState, NodeLog, NodeRunState};

/// How one node went in the last run.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RunView<'a> {
    /// The run said nothing of it.
    None,
    /// A node with a body, as its program node.
    Node(&'a NodeRunState),
    /// An instance, as the nodes inside it.
    Instance(&'a InstanceRunState),
}

impl<'a> RunView<'a> {
    pub(crate) const fn status(self) -> &'a ExecStatus {
        match self {
            Self::None => &ExecStatus::None,
            Self::Node(node) => node.status(),
            Self::Instance(instance) => instance.status(),
        }
    }

    pub(crate) const fn ram_bytes(self) -> usize {
        match self {
            Self::Node(node) => node.ram_bytes(),
            Self::None | Self::Instance(_) => 0,
        }
    }

    pub(crate) const fn logs(self) -> &'a [NodeLog] {
        match self {
            Self::Node(node) => node.logs(),
            Self::None | Self::Instance(_) => &[],
        }
    }
}
