//! What a completed run leaves behind, as the worker publishes it.

use std::mem;

use crate::exec::report::exec_outcome::ExecOutcome;
use crate::exec::report::node_status::NodeStatus;
use crate::runtime::log_entry::LogEntry;
use crate::worker::activity::{RunKind, WorkerActivity};

/// One completed run: who asked for it, the worker's final activity, the run's verdicts, one row per node with
/// something to report, its lambdas' logs, and what the cache holds afterwards.
#[derive(Default, Debug)]
pub struct RunSummary {
    /// Who asked for the run. The activity before it says so too, but a host that merges reports
    /// keeps the last activity alone.
    pub kind: RunKind,
    pub activity: WorkerActivity,
    pub executed_node_count: usize,
    pub cancelled: bool,
    /// One row per node, in compiled order, so a node appears at most once.
    pub nodes: Vec<NodeStatus>,
    pub logs: Vec<LogEntry>,
    pub cache_ram_bytes: usize,
}

impl RunSummary {
    /// The run of `outcome`, whose rows and logs move out of it.
    pub(crate) fn of(kind: RunKind, activity: WorkerActivity, outcome: &mut ExecOutcome) -> Self {
        Self {
            kind,
            activity,
            executed_node_count: outcome.executed_node_count,
            cancelled: outcome.cancelled,
            nodes: mem::take(&mut outcome.nodes),
            logs: mem::take(&mut outcome.logs),
            cache_ram_bytes: outcome.cache_ram_bytes,
        }
    }
}

#[cfg(test)]
mod tests;
