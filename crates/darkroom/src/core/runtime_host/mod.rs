//! The runtime services behind the editor: the function library and the evaluation worker. `App`
//! owns one and adds the frontend orchestration on top.

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::SystemMemory;
use lens::MlModelPaths;
use scenarium::{
    CompiledGraph, Compiler, DiskStore, Func, GraphSet, InstancePath, Node, NodeAddr, ProgramId,
    WorkerError, WorkerMessage, WorkerReport,
};

use crate::core::document::Document;
use crate::core::io::cache;
use crate::core::io::preferences::memory_headroom::MemoryHeadroom;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::preview_func;
use crate::core::runtime_host::error::NoCompiledWork;
use crate::core::runtime_host::run_ask::RunAsk;
use crate::core::runtime_host::value_news::ValueNews;
use crate::core::runtime_library::RuntimeLibrary;
use crate::core::status_log::StatusLog;
use crate::core::view_tap;
use crate::core::wake::Wake;
use crate::core::worker_bridge::WorkerBridge;
use crate::core::worker_outbox::{Drained, WorkerOutbox};
use crate::core::worker_record::WorkerRecord;

pub(crate) mod error;
pub(crate) mod run_ask;
pub(crate) mod value_news;

/// How long quitting waits for the running node once it is cancelled. A lambda polls its cancel
/// token between chunks, so a cancelled node returns within one. An op over one frame takes no
/// token and runs to its end, about half a second at 60 MP on a fast laptop. Ten seconds is past
/// either and short of a person force-quitting.
const QUIT_PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub(crate) struct RuntimeHost {
    pub(crate) library: RuntimeLibrary,
    worker: WorkerBridge,
    /// The active disk-store root (`None` = memory-only), so a repeated
    /// [`set_document_cache`](Self::set_document_cache) can tell whether it changed.
    disk_root: Option<PathBuf>,
    /// The memory the process could allocate at launch, which an automatic headroom is a share of.
    /// Read once, as the headroom measures the free memory a run leaves behind.
    allocatable_at_launch: u64,
    /// Long-lived so the lowering scratch is reused across compiles.
    compiler: Compiler,
    /// What a view tap runs. In no library, so no list shows it.
    view_func: Func,
    /// The event loop was asked for, and nothing sent since stops it. This is what was sent; the
    /// chip shows the worker's word.
    events_asked: bool,
    /// What shows by itself is behind the document: one opened, or an edit changed what a run reads.
    /// Paid by the next batch that brings it up, a run asked for among them. A refresh sent behind
    /// such a run would replace its times, its logs and its failure with its own. In Manual it stays
    /// owed until a run of the graph that is not cancelled, or until Run on Change is turned on.
    refresh_owed: bool,
    /// The runs asked of the worker. Only grows, so a reader that noted it knows when one was
    /// asked for after.
    runs_asked: u64,
    /// The clears asked of the worker, each numbered by it.
    clears_asked: u64,
    record: WorkerRecord,
    /// What the last sync drained, empty between two.
    drained: Drained,
}

/// What a [`RuntimeHost::set_document_cache`] call did to the disk-store root, and so what the
/// worker is told. Only the host knows whether the document kept its identity across a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CacheRootChange {
    /// The same root. A plain re-save lands here; rebuilding would cost a header read per
    /// resident disk-backed node.
    Unchanged,
    /// A different root, or none: a document opened, closed, or saved elsewhere. The worker takes
    /// the new store and writes nothing into it; each location refills lazily, per [`cache::root`].
    Repointed,
    /// A document with nowhere to persist gained a root: its first save. **The one transition
    /// that owes a flush**: values kept in RAM were computed memory-only, and a RAM hit never
    /// stores, so without one they would silently recompute on reopen.
    Gained,
}

impl CacheRootChange {
    fn of(prev: Option<&Path>, cur: Option<&Path>) -> Self {
        match (prev, cur) {
            _ if prev == cur => Self::Unchanged,
            (None, Some(_)) => Self::Gained,
            _ => Self::Repointed,
        }
    }
}

/// What a document compiles to for the worker.
#[derive(Debug)]
struct Program {
    compiled: Arc<CompiledGraph>,
    /// The taps on what the viewers show.
    taps: Vec<ProgramId>,
}

impl RuntimeHost {
    /// Assemble the func library, its ML nodes defaulting to `ml_models`, and spin up the
    /// evaluation worker, woken through `wake`, keeping `headroom` free.
    pub(crate) fn new(wake: Wake, ml_models: &MlModelPaths, headroom: MemoryHeadroom) -> Self {
        let outbox = Arc::new(WorkerOutbox::default());
        let library = RuntimeLibrary::new(ml_models, Arc::clone(&outbox));
        let view_func = view_tap::func(Arc::clone(&outbox));
        let worker = WorkerBridge::new(wake, outbox, QUIT_PATIENCE);
        let mut host = Self {
            library,
            worker,
            disk_root: None,
            allocatable_at_launch: SystemMemory::available(),
            compiler: Compiler::default(),
            view_func,
            events_asked: false,
            // For the document the launch opens.
            refresh_owed: true,
            runs_asked: 0,
            clears_asked: 0,
            record: WorkerRecord::default(),
            drained: Drained::default(),
        };
        // Memory-only until a document has a path; `set_document_cache` repoints the root.
        host.sync_worker_disk_store();
        host.set_memory_headroom(headroom);
        host
    }

    /// Keep `headroom` of memory free, past which the worker drops the least recently used node
    /// outputs.
    pub(crate) fn set_memory_headroom(&mut self, headroom: MemoryHeadroom) {
        let bytes = headroom.bytes(self.allocatable_at_launch);
        self.worker.post([WorkerMessage::SetRamHeadroom(bytes)]);
    }

    /// Re-seed the ML nodes' model-path defaults from `ml_models`.
    pub(crate) fn set_ml_model_paths(&mut self, ml_models: &MlModelPaths) {
        self.library.set_ml_model_paths(ml_models);
    }

    /// Point the worker's [`DiskStore`] at the current root.
    fn sync_worker_disk_store(&mut self) {
        let store = DiskStore::new(self.disk_root.clone());
        self.worker.post([WorkerMessage::SetDiskStore(store)]);
    }

    /// Compile `document`, tapped where a viewer shows a node ([`view_tap`]): the one compile of every
    /// command, as what a run published is dropped once a program without its publisher lands. The
    /// document keeps its graphs runnable by the library, so a compile cannot fail.
    fn compile(&mut self, document: &Document) -> Program {
        let library = self.library.cur();
        let taps = view_tap::taps(document, library, &self.view_func);
        Program {
            compiled: Arc::new(self.compiler.compile(&document.graphs, library, &taps)),
            taps: taps.iter().map(|tap| tap.id).collect(),
        }
    }

    /// The host's half of a document swap, which owes a refresh: end the outgoing document's run, drop
    /// its program and the runtime cache behind it, and point the disk cache at `path`'s store. Nothing the
    /// outgoing document computed can serve the incoming one, and those values (decoded frames) are
    /// the editor's largest RAM tenant; its blobs stay for when it is reopened.
    pub(crate) fn swap_document(&mut self, path: Option<&Path>) {
        self.worker.cancel_run();
        self.events_asked = false;
        self.refresh_owed = true;
        self.clears_asked += 1;
        self.record.await_clear(self.clears_asked);
        self.worker.post([WorkerMessage::Clear(self.clears_asked)]);
        self.set_document_cache(path);
    }

    /// Point the disk cache at `document_path`'s project-local store (`<stem>.<extension>-cache/`
    /// beside the file), so disk-backed nodes reload across sessions. `None` is memory-only.
    /// Explicit-path cache nodes always use their own path. [`CacheRootChange`] decides what the
    /// worker is told.
    pub(crate) fn set_document_cache(&mut self, document_path: Option<&Path>) {
        let cur = document_path.map(cache::root);
        let change = CacheRootChange::of(self.disk_root.as_deref(), cur.as_deref());
        if change == CacheRootChange::Unchanged {
            return;
        }
        self.disk_root = cur;
        // The attach must lead the flush: both usually reduce into one batch, but the worker can
        // wake between the sends and split them, and the flush would land before its store.
        self.sync_worker_disk_store();
        if change == CacheRootChange::Gained {
            self.worker.post([WorkerMessage::FlushAllCaches]);
        }
    }

    /// Owe a refresh, for an edit that changed what a run reads.
    pub(crate) const fn owe_refresh(&mut self) {
        self.refresh_owed = true;
    }

    /// Pay the refresh owed, where no run asked for did, as Run on Change does once the last edit of
    /// a frame landed: it takes the place of the last refresh, a run asked for goes on. Nothing is
    /// sent where nothing shows by itself, and such a document is not compiled. `shown` says which
    /// nodes the editor shows a value for, here and in [`Self::ask`].
    pub(crate) fn refresh(&mut self, document: &Document, shown: impl Fn(ProgramId) -> bool) {
        if !mem::take(&mut self.refresh_owed) {
            return;
        }
        self.worker.cancel_refresh();
        let viewed = document.workspace().viewed_nodes().next().is_some();
        if !has_live_preview(&document.graphs) && !viewed && !self.events_asked {
            return;
        }
        let program = self.compile(document);
        let refresh = refresh_seeds(document, &program);
        if refresh.is_empty() && !self.events_asked {
            return;
        }
        let unshown = unshown(document, &program, shown);
        self.send_run(
            program.compiled,
            unshown,
            [WorkerMessage::RefreshNodes {
                program_ids: refresh,
            }],
        );
    }

    /// Compile `document` and send it to the worker with the run `ask`, and in On Change with the
    /// refresh owed, as one batch: the worker runs a batch once, and calls it asked for. A run of the
    /// graph pays the refresh in either mode, as the sinks include every enabled preview.
    ///
    /// A node seeds its run explicitly, overriding its `disabled` flag. Nothing reaches the worker
    /// when the program holds no work for the node, which an edit in the same frame removed; the
    /// refresh stays owed then.
    pub(crate) fn ask(
        &mut self,
        document: &Document,
        shown: impl Fn(ProgramId) -> bool,
        mode: RunMode,
        ask: RunAsk,
    ) -> Result<(), NoCompiledWork> {
        if let (RunAsk::View(_), RunMode::OnChange) = (ask, mode) {
            self.refresh_owed = true;
            return Ok(());
        }
        let program = self.compile(document);
        let mut messages = match ask {
            RunAsk::Sinks => vec![WorkerMessage::RunSinks],
            RunAsk::View(program_id) => {
                let tap = view_tap::tap(program_id);
                let publisher = if program.taps.contains(&tap) {
                    tap
                } else if document.holds_preview_node(program_id) {
                    program_id
                } else {
                    // A node gone since the press, or one that gives no image, has nothing to show.
                    return Ok(());
                };
                vec![WorkerMessage::RefreshNodes {
                    program_ids: vec![publisher],
                }]
            }
            RunAsk::Node(program_id) => {
                if !program.compiled.contains(program_id) {
                    return Err(NoCompiledWork);
                }
                // A viewer on the node shows what this run gives.
                let tap = view_tap::tap(program_id);
                let tapped = program.taps.contains(&tap).then_some(tap);
                vec![WorkerMessage::RunNodes {
                    program_ids: [program_id].into_iter().chain(tapped).collect(),
                }]
            }
            RunAsk::EventLoop => {
                self.events_asked = true;
                vec![WorkerMessage::StartEventLoop]
            }
        };
        match (ask, mode) {
            (RunAsk::Sinks, _) => {
                self.worker.cancel_refresh();
                self.refresh_owed = false;
            }
            (_, RunMode::OnChange) if self.refresh_owed => {
                self.worker.cancel_refresh();
                self.refresh_owed = false;
                messages.push(WorkerMessage::RefreshNodes {
                    program_ids: refresh_seeds(document, &program),
                });
            }
            (RunAsk::View(_) | RunAsk::Node(_) | RunAsk::EventLoop, _) => {}
        }
        let unshown = unshown(document, &program, shown);
        self.send_run(program.compiled, unshown, messages);
        Ok(())
    }

    /// Compile the current graph and atomically install it with a runtime-cache eviction for
    /// every program node of the authored node `addr` (one per instance) and their compiled
    /// downstream cone. The event loop stops, or it would fill what is removed again.
    ///
    /// The worker reports what it let go. Nothing reaches it when the
    /// program holds no work for `addr`, as for a [`RunAsk::Node`].
    pub(crate) fn evict_cache(
        &mut self,
        document: &Document,
        addr: NodeAddr,
    ) -> Result<(), NoCompiledWork> {
        let compiled = self.compile(document).compiled;
        let program_ids = program_nodes(&document.graphs, &compiled, addr)?;
        self.events_asked = false;
        self.worker.post([
            WorkerMessage::Update { compiled },
            WorkerMessage::EvictCache { program_ids },
            WorkerMessage::StopEventLoop,
        ]);
        Ok(())
    }

    /// Compile the current graph and atomically install it with a request to persist the resident
    /// value of every program node of the authored node `addr`, which a node needs the moment its
    /// cache mode gains the disk bit, since a run that reuses the RAM value never publishes a
    /// blob. The install travels with it because the worker reads the cache mode off the
    /// installed program, still the pre-edit one here. Nothing reaches the worker when the
    /// program holds no work for `addr`.
    pub(crate) fn flush_cache(
        &mut self,
        document: &Document,
        addr: NodeAddr,
    ) -> Result<(), NoCompiledWork> {
        let compiled = self.compile(document).compiled;
        let program_ids = program_nodes(&document.graphs, &compiled, addr)?;
        self.worker.post([
            WorkerMessage::Update { compiled },
            WorkerMessage::FlushCache { program_ids },
        ]);
        Ok(())
    }

    /// Request cancellation of the in-flight run: the running node finishes and nothing further is
    /// scheduled. In Manual the refresh is owed again, as the run may have been the one that paid it;
    /// one already current is served from the cache. In On Change it is not, or the work a person
    /// stopped would start again at once.
    pub(crate) fn cancel_run(&mut self, mode: RunMode) {
        if mode == RunMode::Manual && !self.runs_are_over() {
            self.refresh_owed = true;
        }
        self.worker.cancel_run();
    }

    pub(crate) fn stop_event_loop(&mut self) {
        self.events_asked = false;
        self.worker.post([WorkerMessage::StopEventLoop]);
    }

    /// How many runs were asked for; [`WorkerReport::Fence`]
    /// answers with this count once the last of them is over.
    pub(crate) const fn runs_asked(&self) -> u64 {
        self.runs_asked
    }

    /// Install `compiled`, drop what the cache holds of `unshown`, so the run computes them again, and
    /// send `runs`, answered by [`WorkerReport::Fence`] with the
    /// count of runs once they are over.
    ///
    /// One worker commit, so a live event loop is rebuilt once, by the run asked for. Refused: a post
    /// for each, which the worker can take apart, so it rebuilds the loop and ends a run at the
    /// install alone.
    fn send_run(
        &mut self,
        compiled: Arc<CompiledGraph>,
        unshown: Vec<ProgramId>,
        runs: impl IntoIterator<Item = WorkerMessage>,
    ) {
        self.runs_asked += 1;
        let install = [
            WorkerMessage::Update { compiled },
            WorkerMessage::EvictCache {
                program_ids: unshown,
            },
        ];
        let fence = [WorkerMessage::Fence(self.runs_asked)];
        self.worker
            .post(install.into_iter().chain(runs).chain(fence));
    }

    /// Take in all the worker said since the last sync, and answer what it means for the pictures.
    pub(crate) fn sync(&mut self, status: &mut StatusLog) -> ValueNews {
        self.worker.drain(&mut self.drained);
        self.take_in(status)
    }

    /// Record what was drained, and answer what it means for the pictures. A tap is taken out here, as
    /// no one but the host knows of one.
    ///
    /// The reports lead, in order, so a value is read against the program installed with it.
    fn take_in(&mut self, status: &mut StatusLog) -> ValueNews {
        let Self {
            record, drained, ..
        } = self;
        let mut news = ValueNews::default();
        for mut report in drained.reports.drain(..) {
            match &mut report {
                WorkerReport::Progress { program_id, .. } if is_tap(record, *program_id) => {
                    continue;
                }
                WorkerReport::Completed(summary) => {
                    summary.nodes.retain(|row| !is_tap(record, row.program_id));
                    summary
                        .logs
                        .retain(|entry| !is_tap(record, entry.program_id));
                }
                // A picture cannot be derived again without a run once its value is evicted; one
                // outside the cone is still cached and stays on screen.
                WorkerReport::Evicted { program_ids, .. } => {
                    let shown = program_ids.iter().filter_map(|&id| shown_node(record, id));
                    news.evicted.extend(shown);
                }
                WorkerReport::Error(WorkerError::Exec { .. }) => news.cleared = true,
                _ => {}
            }
            record.apply(report, status);
        }
        record.settle();
        let published = drained.published.drain();
        news.published = published
            .filter_map(|(id, value)| Some((shown_node(record, id)?, value)))
            .collect();
        news
    }

    /// What the worker said, as of the last [`Self::sync`].
    pub(crate) const fn record(&self) -> &WorkerRecord {
        &self.record
    }

    /// Whether each run asked for so far has ended, was cancelled or had nothing to run.
    pub(crate) const fn runs_are_over(&self) -> bool {
        self.record.runs_over() == self.runs_asked
    }
}

/// Whether `program_id` is a view tap of the program `record` is of, which no person sees and no
/// figure counts.
fn is_tap(record: &WorkerRecord, program_id: ProgramId) -> bool {
    let func = record.compiled().and_then(|it| it.func_id(program_id));
    func.is_some_and(view_tap::is_func)
}

/// The node the value of program node `program_id` is shown for: a tap's is its node's. `None` for one
/// the program `record` is of lacks, as a picture is of the current program alone.
fn shown_node(record: &WorkerRecord, program_id: ProgramId) -> Option<ProgramId> {
    if is_tap(record, program_id) {
        return Some(view_tap::tap(program_id));
    }
    let compiled = record.compiled()?;
    compiled.contains(program_id).then_some(program_id)
}

/// The preview nodes and taps of `program`, compiled of `document`, whose node `shown` denies.
///
/// A preview publishes as it computes, and one the cache serves publishes nothing, so a run drops
/// what the worker keeps of the unshown ones and they compute again, their producers served from
/// the cache. The editor's store is thus the one record of what is shown. Refused: an impure
/// preview, which pulls its whole cone on every edit, against [`RunMode`]; keeping a deleted
/// preview's value for an undo, which [`Document::shows_value`] refuses.
fn unshown(
    document: &Document,
    program: &Program,
    shown: impl Fn(ProgramId) -> bool,
) -> Vec<ProgramId> {
    let previews = program
        .compiled
        .program_ids_within(InstancePath::MAIN)
        .filter(|&program_id| document.holds_preview_node(program_id) && !shown(program_id));
    let taps = program.taps.iter().copied();
    previews
        .chain(taps.filter(|&tap| !shown(view_tap::tap(tap))))
        .collect()
}

/// Each program node of the authored node `addr` that `compiled`, compiled of `graphs`, holds work
/// for, refusing when it holds none. For an instance that is each program node inside it, as its
/// cache mode reaches the values that leave it and a clear reaches what it holds.
fn program_nodes(
    graphs: &GraphSet,
    compiled: &CompiledGraph,
    addr: NodeAddr,
) -> Result<Vec<ProgramId>, NoCompiledWork> {
    let instance = graphs
        .graph(addr.graph)
        .find(addr.node_id)
        .is_some_and(|node| node.compound().is_some());
    let mut program_ids: Vec<ProgramId> = Vec::new();
    for path in graphs.instances(addr.graph) {
        if instance {
            program_ids.extend(compiled.program_ids_within(path.child(addr.node_id)));
        } else if compiled.contains(ProgramId::of(path, addr.node_id)) {
            program_ids.push(ProgramId::of(path, addr.node_id));
        }
    }
    if program_ids.is_empty() {
        Err(NoCompiledWork)
    } else {
        Ok(program_ids)
    }
}

/// Whether Run on Change runs `program_id`: a preview node of `graphs` that is on.
fn runs_preview(graphs: &GraphSet, program_id: ProgramId) -> bool {
    graphs
        .graph_at(program_id.path())
        .and_then(|graph| graphs.graph(graph).find(program_id.node_id()))
        .is_some_and(is_live_preview)
}

/// Whether any graph of `graphs` holds a preview node that is on, placed or not: with none,
/// [`runs_preview`] is false for every program node.
fn has_live_preview(graphs: &GraphSet) -> bool {
    graphs
        .graphs()
        .any(|(_, graph)| graph.iter().any(|found| is_live_preview(&found)))
}

fn is_live_preview(node: &Node) -> bool {
    !node.disabled && node.func_id().is_some_and(preview_func::is_func)
}

/// What a refresh of `program`, compiled of `document`, runs: each preview that runs by itself and
/// what the viewers show, with their upstream cones, those alone being seeds.
fn refresh_seeds(document: &Document, program: &Program) -> Vec<ProgramId> {
    program
        .compiled
        .program_ids_within(InstancePath::MAIN)
        .filter(|&program_id| runs_preview(&document.graphs, program_id))
        .chain(program.taps.iter().copied())
        .collect()
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::Arc;

    use scenarium::{CompiledGraph, WorkerMessage};

    use crate::core::runtime_host::RuntimeHost;
    use crate::core::worker_record::WorkerRecord;

    impl RuntimeHost {
        /// The record, for a test that takes in a run as the worker reports one.
        pub(crate) const fn record_mut(&mut self) -> &mut WorkerRecord {
            &mut self.record
        }

        /// Run `run` of `compiled`, a program of a test's own funcs.
        pub(crate) fn run_program(&mut self, compiled: Arc<CompiledGraph>, run: WorkerMessage) {
            self.send_run(compiled, Vec::new(), [run]);
        }
    }
}

#[cfg(test)]
mod tests;
