use crate::exec::program_event::ProgramEvent;
use crate::identity::program_id::ProgramId;

/// The roots the planner walks back from. The four are independent and combine.
///
/// The worker's own: a host asks for sinks or nodes through
/// [`WorkerMessage`](crate::WorkerMessage), and the worker adds the events and sources.
#[derive(Debug, Default, Clone)]
pub(crate) struct RunSeeds {
    /// Include all sink nodes, the ordinary "produce the outputs" run.
    pub(crate) sinks: bool,
    /// Include every node owning a subscribed event, so it initializes its shared state and arms
    /// the events that drive the event loop.
    pub(crate) event_sources: bool,
    /// Run the subscribers of these fired events, each declared by the installed program.
    pub(crate) events: Vec<ProgramEvent>,
    /// Run these compiled nodes and deliver every output, the "run to this node" trigger. A seeded
    /// disabled node is enabled for this run; an identity absent from the program fails with
    /// [`ExecError::NodeSeedNotFound`](crate::exec::error::ExecError::NodeSeedNotFound).
    pub(crate) program_ids: Vec<ProgramId>,
}

impl RunSeeds {
    /// Whether these seeds would start no run: every trigger off and both lists empty.
    pub(crate) const fn is_empty(&self) -> bool {
        !self.sinks && !self.event_sources && self.events.is_empty() && self.program_ids.is_empty()
    }

    /// Forgets everything but the lists' capacity.
    pub(crate) fn clear(&mut self) {
        self.sinks = false;
        self.event_sources = false;
        self.events.clear();
        self.program_ids.clear();
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use crate::exec::program_event::ProgramEvent;
    use crate::exec::seeds::RunSeeds;
    use crate::identity::program_id::ProgramId;

    impl RunSeeds {
        pub(crate) fn sinks() -> Self {
            Self {
                sinks: true,
                ..Self::default()
            }
        }

        pub(crate) fn nodes(program_ids: Vec<ProgramId>) -> Self {
            Self {
                program_ids,
                ..Self::default()
            }
        }

        pub(crate) fn events(events: Vec<ProgramEvent>) -> Self {
            Self {
                events,
                ..Self::default()
            }
        }
    }
}
