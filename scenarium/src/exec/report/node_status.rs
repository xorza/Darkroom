//! [`NodeStatus`]: one node's whole result for one run, and its [`NodeExecStatus`].

use crate::data::ram_usage::RamUsage;
use crate::exec::error::RunError;
use crate::identity::program_id::ProgramId;

/// What one node did this run, as published to the host.
#[derive(Debug)]
pub enum NodeExecStatus {
    /// Served from a cache, or left resident by the pre-run cut.
    Cached,
    Executed {
        elapsed_secs: f64,
    },
    /// The input ports, by index on the node, the run could not satisfy. Never empty.
    MissingInputs {
        ports: Vec<usize>,
    },
    /// The lambda ran and failed, or the node never ran at all — an errored dependency, a func
    /// with no implementation, or a cached output that no longer loads.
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
    pub ram: RamUsage,
}
