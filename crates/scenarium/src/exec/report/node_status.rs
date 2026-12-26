//! [`NodeStatus`]: one node's whole result for one run, and its [`NodeExecStatus`].

use crate::exec::error::RunError;
use crate::identity::PortId;
use crate::identity::program_id::ProgramId;

/// What one node did this run, as published to the host.
#[derive(Debug)]
pub enum NodeExecStatus {
    /// Served from a cache, or left resident by the pre-run cut.
    Cached,
    Executed {
        elapsed_secs: f64,
    },
    /// The input ports the run could not satisfy, in their declared order. Never empty.
    MissingInputs {
        ports: Vec<PortId>,
    },
    /// The lambda ran and failed, or the node never ran at all: an errored dependency, or a cached
    /// output that no longer loads.
    Errored {
        error: RunError,
    },
}

/// One node's whole result for one run. `status` is `None` for a node that holds RAM from an
/// earlier run, neither recomputed nor released by this one.
#[derive(Debug)]
pub struct NodeStatus {
    pub program_id: ProgramId,
    pub status: Option<NodeExecStatus>,
    pub ram_bytes: usize,
}
