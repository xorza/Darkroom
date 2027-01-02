use std::sync::Arc;

use crate::worker::error::WorkerError;

use crate::data::dynamic_value::DynamicValue;
use crate::exec::cache::disk_store::DiskStore;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::report::run_reporter::RunPhase;
use crate::identity::program_id::ProgramId;
use crate::worker::activity::WorkerActivity;
use crate::worker::run_summary::RunSummary;

#[derive(Debug)]
pub enum WorkerReport {
    Installed {
        compiled: Arc<CompiledGraph>,
        /// What the runtime cache holds once its slots are reconciled onto `compiled`. An install
        /// changes it too, which a host told only by completed runs would not see until another
        /// run.
        cache_ram_bytes: usize,
    },
    /// The answer to [`WorkerMessage::Clear`]: the engine was emptied, so it holds no program and no
    /// cache, and every report after this one is of what was sent after that clear.
    Cleared(u64),
    /// The answer to [`WorkerMessage::EvictCache`].
    Evicted {
        /// The nodes that hold nothing any more: those named and what reads them, less each whose
        /// blob would not go, which a [`WorkerError::Eviction`] names.
        program_ids: Vec<ProgramId>,
        /// What the runtime cache holds after it.
        cache_ram_bytes: usize,
    },
    Error(WorkerError),
    Activity(WorkerActivity),
    Progress {
        program_id: ProgramId,
        phase: RunPhase,
    },
    /// What a node shows, as it hands it over
    /// ([`CtxManager::publish`](crate::CtxManager::publish)).
    Published {
        program_id: ProgramId,
        value: DynamicValue,
    },
    /// A run completed.
    Completed(Box<RunSummary>),
    /// The answer to [`WorkerMessage::Fence`].
    Fence(u64),
    /// The worker's task is over, by [`Worker::exit`](crate::Worker::exit) or by a panic, which the
    /// exit hands back: nothing asked for is answered any more. Only a step a lambda's own thread
    /// still reports can follow it.
    Ended,
}

#[derive(Debug)]
pub enum WorkerMessage {
    Update {
        compiled: Arc<CompiledGraph>,
    },
    /// Drop the program, all it cached and the runs asked for so far, and stop its event loop. Answered
    /// by [`WorkerReport::Cleared`] with its number, by which the host tells a report of the program that
    /// went from one of the next, whose ids can be the same. Of two in one batch, the last alone is
    /// answered.
    Clear(u64),
    /// Drop what the cache holds of these nodes and of all that reads them, in RAM and on disk;
    /// answered by [`WorkerReport::Evicted`].
    EvictCache {
        program_ids: Vec<ProgramId>,
    },
    /// Persist these nodes' resident disk-backed values now rather than waiting for a run. Raised
    /// when a node's cache mode gains its disk bit while a value is in RAM.
    FlushCache {
        program_ids: Vec<ProgramId>,
    },
    /// The same over every installed node: what a store owes values computed while there was
    /// nowhere to persist them, as for an unsaved document just given a root.
    ///
    /// Asked for, not inferred from [`Self::SetDiskStore`]: a store is replaced when a document is
    /// opened, closed or saved elsewhere, and only the host knows which left values owing a blob. A
    /// worker guessing wrote the *outgoing* document's values into the *incoming* root.
    FlushAllCaches,
    /// Attach the store the cache persists to and serves from. Attaching alone
    /// writes nothing; see [`Self::FlushAllCaches`].
    SetDiskStore(DiskStore),
    /// Keep this many bytes of memory free for everything else: during and after each run, the
    /// values kept while memory allows are dropped, the least recently used first, while the memory
    /// the process can still allocate is under it. Zero keeps them all.
    SetRamHeadroom(u64),
    /// The host keeps what these nodes read too, so dropping it frees nothing: short of memory, the
    /// worker passes over the values wired into them. It stands until the next one, and an id the
    /// installed program lacks holds nothing.
    HoldValues {
        program_ids: Vec<ProgramId>,
    },
    RunSinks,
    /// Run these nodes of the installed program and deliver every output, as "run to this node". A
    /// disabled node named here runs for this run. Each is in the program the messages before it
    /// install: a later `Update` in the batch drops those its program lacks, and a later `Clear`
    /// all.
    RunNodes {
        program_ids: Vec<ProgramId>,
    },
    /// Run these nodes as [`Self::RunNodes`] does, to keep a view current. Unlike that one,
    /// [`Worker::cancel_refresh`](crate::Worker::cancel_refresh) takes it back.
    RefreshNodes {
        program_ids: Vec<ProgramId>,
    },
    /// Run the subscribers of these events, as if the event loop fired them.
    #[cfg(test)]
    #[expect(
        clippy::absolute_paths,
        reason = "a test-only variant names its type in place of a cfg'd import"
    )]
    FireEvents {
        #[expect(
            private_interfaces,
            reason = "a test-only variant carries the crate's own event address"
        )]
        events: Vec<crate::exec::program_event::ProgramEvent>,
    },
    StartEventLoop,
    StopEventLoop,
    /// Answer with [`WorkerReport::Fence`] once every message before it is done with: a run asked
    /// for has ended, was cancelled or had nothing to run, which no count of ended runs tells, as
    /// one batch runs what several messages ask for and a cancel takes a run back unreported. Of two
    /// in one batch, the last alone is answered. As Wayland's
    /// [`wl_display.sync`](https://wayland.freedesktop.org/docs/html/apa.html#protocol-spec-wl_display).
    Fence(u64),
    /// Answer once every message before it has committed: a test's round trip.
    #[cfg(test)]
    #[expect(
        clippy::absolute_paths,
        reason = "a test-only variant names its type in place of a cfg'd import"
    )]
    Sync {
        reply: tokio::sync::oneshot::Sender<()>,
    },
}
