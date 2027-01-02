use common::CancelToken;

use crate::data::dynamic_value::DynamicValue;
use crate::identity::program_id::ProgramId;
use crate::runtime::log_entry::{LogEntry, LogLevel};
use crate::runtime::node_sink::{NodeNews, NodeSink};
use crate::runtime::node_step::StepReporter;

#[derive(Debug, Default)]
pub struct CtxManager {
    /// The node being invoked, set by the executor before each lambda call. `None` outside a
    /// run.
    pub(crate) cur_program_id: Option<ProgramId>,
    /// Log lines emitted this run, drained into `ExecOutcome` at its end.
    pub(crate) logs: Vec<LogEntry>,
    /// The run's cooperative cancel token, polled by the executor between nodes; a never-token
    /// outside a cancellable run. See [`Self::cancel_flag`].
    pub(crate) cancel: CancelToken,
    /// Where a node's steps and published values go; `None` where the engine runs without a worker.
    pub(crate) node_sink: Option<NodeSink>,
}

impl CtxManager {
    /// A clonable handle to the run's [`CancelToken`], for a lambda to hand to long-running work
    /// that polls `token.is_cancelled()` to stop early. A never-token outside a cancellable run.
    pub fn cancel_flag(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// The node this lambda is running as, the attribution [`Self::log`] stamps its lines with.
    ///
    /// Infallible because the executor stamps the node before every invoke. [`Self::log`] reads
    /// the field directly because it is also callable outside a run, where a dropped line is
    /// harmless.
    ///
    /// # Panics
    /// Outside a node invoke — on a hand-built manager, or after a run.
    pub const fn cur_program_id(&self) -> ProgramId {
        self.cur_program_id
            .expect("cur_program_id is only readable inside a lambda invoke")
    }

    /// A clonable handle this node reports its steps through, for a lambda to hand to long-running
    /// work.
    ///
    /// # Panics
    /// Outside a node invoke, as [`Self::cur_program_id`].
    pub fn steps(&self) -> StepReporter {
        StepReporter::new(self.cur_program_id(), self.node_sink.clone())
    }

    /// Hand `value` to the host as what the running node shows, in place of the one it showed
    /// ([`WorkerReport::Published`](crate::WorkerReport::Published)); nowhere where the engine runs
    /// without a worker.
    ///
    /// # Panics
    /// Outside a node invoke, as [`Self::cur_program_id`].
    pub fn publish(&self, value: DynamicValue) {
        let program_id = self.cur_program_id();
        if let Some(sink) = &self.node_sink {
            sink.send(program_id, NodeNews::Value(value));
        }
    }

    /// Emit a log line attributed to the node currently executing, mirrored to `tracing` so
    /// headless runs surface it. No-op outside a node invoke.
    pub fn log(&mut self, level: LogLevel, msg: impl Into<String>) {
        let Some(program_id) = self.cur_program_id else {
            return;
        };
        self.log_node(program_id, level, msg);
    }

    /// [`log`](Self::log) for a node the caller names, for what the executor reports about a node
    /// before or instead of running it, where `cur_program_id` is unset.
    pub(crate) fn log_node(
        &mut self,
        program_id: ProgramId,
        level: LogLevel,
        msg: impl Into<String>,
    ) {
        let message = msg.into();
        match level {
            LogLevel::Info => tracing::info!(?program_id, "{message}"),
            LogLevel::Warn => tracing::warn!(?program_id, "{message}"),
            LogLevel::Error => tracing::error!(?program_id, "{message}"),
        }
        self.logs.push(LogEntry {
            program_id,
            level,
            message,
        });
    }

    /// Sugar for [`Self::log`] at the matching level.
    pub fn info(&mut self, msg: impl Into<String>) {
        self.log(LogLevel::Info, msg);
    }
    pub fn warn(&mut self, msg: impl Into<String>) {
        self.log(LogLevel::Warn, msg);
    }
    pub fn error(&mut self, msg: impl Into<String>) {
        self.log(LogLevel::Error, msg);
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use crate::data::dynamic_value::DynamicValue;
    use crate::identity::program_id::ProgramId;
    use crate::runtime::ctx_manager::CtxManager;
    use crate::runtime::node_sink::{NodeNews, NodeSink};
    use crate::runtime::node_step::NodeStep;

    impl CtxManager {
        /// Stand in for the executor's per-invoke attribution, to test a lambda that reads
        /// [`CtxManager::cur_program_id`] without a run.
        pub const fn set_cur_program(&mut self, program_id: ProgramId) {
            self.cur_program_id = Some(program_id);
        }

        /// Stand in for the worker, to test what steps a lambda reports.
        pub fn set_step_sink(
            &mut self,
            sink: impl Fn(ProgramId, NodeStep) + Send + Sync + 'static,
        ) {
            self.node_sink = Some(NodeSink::new(move |program_id, news| {
                if let NodeNews::Step(step) = news {
                    sink(program_id, step);
                }
            }));
        }

        /// Stand in for the worker, to test what values a lambda publishes.
        pub fn set_value_sink(
            &mut self,
            sink: impl Fn(ProgramId, DynamicValue) + Send + Sync + 'static,
        ) {
            self.node_sink = Some(NodeSink::new(move |program_id, news| {
                if let NodeNews::Value(value) = news {
                    sink(program_id, value);
                }
            }));
        }
    }
}
