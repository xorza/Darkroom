//! What a completed run leaves behind, as the worker publishes it.

use std::sync::Arc;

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

/// Publishes each completed run into one retained allocation. A host that dropped the last summary
/// gets the same buffers back; one still holding it, as when frames fall behind an event loop,
/// costs the run a new summary.
#[derive(Default, Debug)]
pub(crate) struct RunSummaryPublisher {
    summary: Arc<RunSummary>,
}

impl RunSummaryPublisher {
    /// Move `outcome`'s rows and logs into the summary, leaving the outcome's buffers empty for
    /// the next run.
    pub(crate) fn publish(
        &mut self,
        kind: RunKind,
        activity: WorkerActivity,
        outcome: &mut ExecOutcome,
    ) -> Arc<RunSummary> {
        // A summary still queued at the host cannot be written into, and `Arc::make_mut` would
        // deep-clone the vectors cleared below, so publish into a fresh one instead.
        if Arc::get_mut(&mut self.summary).is_none() {
            self.summary = Arc::default();
        }
        let summary = Arc::get_mut(&mut self.summary)
            .expect("the summary allocation is uniquely held after the swap above");
        summary.kind = kind;
        summary.activity = activity;
        summary.executed_node_count = outcome.executed_node_count;
        summary.cancelled = outcome.cancelled;
        summary.nodes.clear();
        summary.nodes.append(&mut outcome.nodes);
        summary.logs.clear();
        summary.logs.append(&mut outcome.logs);
        summary.cache_ram_bytes = outcome.cache_ram_bytes;
        Arc::clone(&self.summary)
    }
}

#[cfg(test)]
mod tests;
