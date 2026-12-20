//! [`ExecOutcome`]: what a completed run hands back.

use crate::data::ram_usage::RamUsage;
use crate::exec::report::armed_event::ArmedEvent;
use crate::exec::report::node_status::NodeStatus;
use crate::runtime::log_entry::LogEntry;

#[derive(Debug, Default)]
pub(crate) struct ExecOutcome {
    /// One row per node with something to report, in `CompiledGraph` order.
    pub(crate) nodes: Vec<NodeStatus>,
    /// How many nodes invoked their lambda, successes and failures alike.
    pub(crate) executed_node_count: usize,
    pub(crate) armed_events: Vec<ArmedEvent>,
    pub(crate) logs: Vec<LogEntry>,
    pub(crate) cancelled: bool,
    pub(crate) cache_ram: RamUsage,
}

impl ExecOutcome {
    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
        self.executed_node_count = 0;
        self.armed_events.clear();
        self.logs.clear();
        self.cancelled = false;
        self.cache_ram = RamUsage::default();
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use crate::exec::error::RunError;
    use crate::exec::report::exec_outcome::ExecOutcome;
    use crate::exec::report::node_status::NodeExecStatus;
    use crate::identity::program_id::ProgramId;

    impl ExecOutcome {
        pub(crate) fn status(&self, program_id: ProgramId) -> Option<&NodeExecStatus> {
            self.nodes
                .iter()
                .find(|node| node.program_id == program_id)?
                .status
                .as_ref()
        }

        pub(crate) fn ran(&self, program_id: ProgramId) -> bool {
            matches!(
                self.status(program_id),
                Some(NodeExecStatus::Executed { .. })
            )
        }

        pub(crate) fn cached(&self, program_id: ProgramId) -> bool {
            matches!(self.status(program_id), Some(NodeExecStatus::Cached))
        }

        pub(crate) fn error(&self, program_id: ProgramId) -> Option<&RunError> {
            match self.status(program_id)? {
                NodeExecStatus::Errored { error, .. } => Some(error),
                _ => None,
            }
        }
    }
}
