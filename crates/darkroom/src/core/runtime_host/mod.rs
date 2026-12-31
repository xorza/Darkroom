//! The runtime services behind the editor: the function library and the evaluation worker. `App`
//! owns one and adds the frontend orchestration on top.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{ErrorChain, SystemMemory};
use lens::MlModelPaths;
use scenarium::DiskStore;
use scenarium::{CompiledGraph, Compiler, WorkerExited};
use scenarium::{GraphSet, InstancePath, NodeAddr, ProgramId};

use crate::core::document::Document;
use crate::core::io::cache;
use crate::core::io::preferences::memory_headroom::MemoryHeadroom;
use crate::core::runtime_host::error::NoCompiledWork;
use crate::core::runtime_library::RuntimeLibrary;
use crate::core::view_tap;
use crate::core::view_tap::TappedGraphs;
use crate::core::wake::Wake;
use crate::core::worker_bridge::{RunAsk, WorkerBridge};
use crate::core::worker_outbox::{Drained, WorkerOutbox};

pub(crate) mod error;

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
    disk_root: Option<DiskRoot>,
    /// Whether the last program sent to the worker holds a disk-backed node.
    disk_backed: bool,
    /// The memory the process could allocate at launch, which an automatic headroom is a share of.
    /// Read once, as the headroom measures the free memory a run leaves behind.
    allocatable_at_launch: u64,
    /// Long-lived so the lowering scratch is reused across compiles.
    compiler: Compiler,
    /// The event loop was asked for, and nothing sent since stops it. What was sent, as
    /// `disk_backed` is; the chip shows the worker's word.
    events_asked: bool,
    /// The runs asked of the worker. Only grows, so a reader that noted it knows when one was
    /// asked for after.
    runs_asked: u64,
}

/// A disk-store root, and whether it was prepared with its `.gitignore`: done once per root, and
/// only when a blob can land there. A new root starts unprepared.
#[derive(Debug)]
struct DiskRoot {
    path: PathBuf,
    prepared: bool,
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

/// A compile for a run, and the nodes of it that publish and the editor shows nothing for.
#[derive(Debug)]
struct RunProgram {
    compiled: Arc<CompiledGraph>,
    unshown: Vec<ProgramId>,
    /// The taps on what the viewers show.
    taps: Vec<ProgramId>,
}

/// A compile and the program nodes of one authored node it holds work for, one per instance.
#[derive(Debug)]
struct NodeWork {
    compiled: Arc<CompiledGraph>,
    program_ids: Vec<ProgramId>,
}

impl RuntimeHost {
    /// Assemble the func library, its ML nodes defaulting to `ml_models`, and spin up the
    /// evaluation worker, woken through `wake`, keeping `headroom` free.
    pub(crate) fn new(wake: Wake, ml_models: &MlModelPaths, headroom: MemoryHeadroom) -> Self {
        let outbox = Arc::new(WorkerOutbox::default());
        let library = RuntimeLibrary::new(ml_models, Arc::clone(&outbox));
        let worker = WorkerBridge::new(wake, outbox, QUIT_PATIENCE);
        let mut host = Self {
            library,
            worker,
            disk_root: None,
            disk_backed: false,
            allocatable_at_launch: SystemMemory::available(),
            compiler: Compiler::default(),
            events_asked: false,
            runs_asked: 0,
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
        self.dispatch(|worker| worker.set_ram_headroom(bytes));
    }

    /// Re-seed the ML nodes' model-path defaults from `ml_models`.
    pub(crate) fn set_ml_model_paths(&mut self, ml_models: &MlModelPaths) {
        self.library.set_ml_model_paths(ml_models);
    }

    /// Point the worker's [`DiskStore`] at the current root.
    fn sync_worker_disk_store(&mut self) {
        let root = self.disk_root.as_ref().map(|root| root.path.clone());
        self.dispatch(|worker| worker.set_disk_store(DiskStore::new(root)));
    }

    /// Compile `graphs` against the current library. The document keeps its graphs runnable by
    /// the library, so a compile cannot fail.
    fn compile(&mut self, graphs: &GraphSet) -> Arc<CompiledGraph> {
        Arc::new(self.compiler.compile(graphs, self.library.of_runs()))
    }

    /// Note `compiled` as the program the worker holds next, and make the root ready for what it
    /// writes there.
    fn prepare_install(&mut self, compiled: &CompiledGraph) {
        self.disk_backed = compiled.persists_to_disk();
        self.prepare_root();
    }

    /// Compile `document` for a run, tapped where a viewer shows a node ([`view_tap`]), with each
    /// preview node and tap of the program whose node `shown` denies.
    ///
    /// A preview publishes as it computes, and one the cache serves publishes nothing, so a run
    /// drops what the worker keeps of the unshown ones and they compute again, their producers
    /// served from the cache. The editor's store is thus the one record of what is shown.
    /// Refused: an impure preview, which pulls its whole cone on every edit, against
    /// [`RunMode`](crate::core::io::preferences::run_mode::RunMode); keeping a deleted preview's
    /// value for an undo, which [`Document::shows_value`] refuses.
    fn compile_for_run(
        &mut self,
        document: &Document,
        shown: impl Fn(ProgramId) -> bool,
    ) -> RunProgram {
        let tapped = TappedGraphs::new(document, self.library.of_runs());
        let compiled = self.compile(&tapped.graphs);
        let previews = compiled
            .program_ids_within(InstancePath::MAIN)
            .filter(|&program_id| document.holds_preview_node(program_id) && !shown(program_id));
        let untaken = tapped
            .shown
            .iter()
            .filter(|&&program_id| !shown(program_id));
        let unshown = previews
            .chain(untaken.map(|&program_id| view_tap::tap(program_id)))
            .collect();
        RunProgram {
            compiled,
            unshown,
            taps: tapped.shown.into_iter().map(view_tap::tap).collect(),
        }
    }

    /// The host's half of a document swap: end the outgoing document's run, drop its program and
    /// the runtime cache behind it, and point the disk cache at `path`'s store. Nothing the
    /// outgoing document computed can serve the incoming one, and those values (decoded frames) are
    /// the editor's largest RAM tenant; its blobs stay for when it is reopened.
    pub(crate) fn swap_document(&mut self, path: Option<&Path>) {
        self.worker.cancel_run();
        self.disk_backed = false;
        self.events_asked = false;
        self.dispatch(WorkerBridge::clear);
        self.set_document_cache(path);
    }

    /// Create the disk root with its `.gitignore` before the first blob can land there: once per
    /// root, and only while the program holds a disk-backed node. A failure is logged and
    /// retried; the cache still works but would show in version control.
    fn prepare_root(&mut self) {
        if !self.disk_backed {
            return;
        }
        let Some(root) = self.disk_root.as_mut().filter(|root| !root.prepared) else {
            return;
        };
        match cache::prepare(&root.path) {
            Ok(()) => root.prepared = true,
            Err(error) => tracing::warn!(
                "the cache folder {} has no .gitignore: {}",
                root.path.display(),
                ErrorChain::new(&error)
            ),
        }
    }

    /// Point the disk cache at `document_path`'s project-local store (`<stem>.<extension>-cache/`
    /// beside the file), so disk-backed nodes reload across sessions. `None` is memory-only.
    /// Explicit-path cache nodes always use their own path. [`CacheRootChange`] decides what the
    /// worker is told.
    pub(crate) fn set_document_cache(&mut self, document_path: Option<&Path>) {
        let cur = document_path.map(cache::root);
        let change = CacheRootChange::of(
            self.disk_root.as_ref().map(|root| root.path.as_path()),
            cur.as_deref(),
        );
        if change == CacheRootChange::Unchanged {
            return;
        }
        self.disk_root = cur.map(|path| DiskRoot {
            path,
            prepared: false,
        });
        // Before the store moves: a disk-backed program installed before the change, a run in
        // flight or an event loop, writes into the new root at once, as the flush below does.
        self.prepare_root();
        // The attach must lead the flush: both usually reduce into one batch, but the worker can
        // wake between the sends and split them, and the flush would land before its store.
        self.sync_worker_disk_store();
        if change == CacheRootChange::Gained {
            self.dispatch(WorkerBridge::flush_all_caches);
        }
    }

    /// Compile `document` and send it to the worker for one evaluation, in place of a refresh, as
    /// the sinks include every enabled preview, and what the viewers show runs with them. Results
    /// arrive via [`Self::drain`]. `shown` says which nodes the editor shows a value for, here and
    /// in each run below.
    pub(crate) fn run_once(&mut self, document: &Document, shown: impl Fn(ProgramId) -> bool) {
        self.worker.cancel_refresh();
        let program = self.compile_for_run(document, shown);
        let taps = program.taps.clone();
        self.send_run(program, RunAsk::Sinks { also: taps });
    }

    /// Bring what shows by itself up to `document`, in place of the last refresh: evaluate the
    /// upstream cone of each preview it runs on change and of what the viewers show, those alone
    /// being seeds, and hand a running event loop the program. A run asked for goes on. Nothing is
    /// sent where there is neither, and a document with none of them is not compiled, as an edit asks
    /// this in On Change.
    pub(crate) fn refresh(&mut self, document: &Document, shown: impl Fn(ProgramId) -> bool) {
        self.worker.cancel_refresh();
        let viewed = document.viewed_nodes().next().is_some();
        if !document.has_live_preview() && !viewed && !self.events_asked {
            return;
        }
        let program = self.compile_for_run(document, shown);
        let seeds: Vec<ProgramId> = program
            .compiled
            .program_ids_within(InstancePath::MAIN)
            .filter(|&program_id| document.runs_preview(program_id))
            .chain(program.taps.iter().copied())
            .collect();
        if seeds.is_empty() && !self.events_asked {
            return;
        }
        self.send_run(program, RunAsk::Refresh(seeds));
    }

    /// Bring what a viewer shows of `program_id` alone up to `document`, as a person asked to look at
    /// it. The rest waits for its own run, and a run asked for goes on.
    pub(crate) fn view_node(
        &mut self,
        document: &Document,
        shown: impl Fn(ProgramId) -> bool,
        program_id: ProgramId,
    ) {
        let program = self.compile_for_run(document, shown);
        let tap = view_tap::tap(program_id);
        let publisher = if program.taps.contains(&tap) {
            tap
        } else {
            program_id
        };
        // A node gone since the press, or one that gives no image, has nothing to show.
        if document.holds_preview_node(program_id) || publisher == tap {
            self.send_run(program, RunAsk::Refresh(vec![publisher]));
        }
    }

    /// Compile `document` and evaluate program node `program_id` ("run to this node"). The node
    /// seeds the run explicitly, overriding its `disabled` flag. Nothing reaches the worker when
    /// the program holds no work for the node, which an edit in the same frame removed. Results
    /// arrive via [`Self::drain`].
    pub(crate) fn run_node(
        &mut self,
        document: &Document,
        shown: impl Fn(ProgramId) -> bool,
        program_id: ProgramId,
    ) -> Result<(), NoCompiledWork> {
        let program = self.compile_for_run(document, shown);
        if !program.compiled.contains(program_id) {
            return Err(NoCompiledWork);
        }
        // A viewer on the node shows what this run gives.
        let tap = view_tap::tap(program_id);
        let tapped = program.taps.contains(&tap).then_some(tap);
        let seeds = [program_id].into_iter().chain(tapped).collect();
        self.send_run(program, RunAsk::Nodes(seeds));
        Ok(())
    }

    /// Compile the current graph and atomically install it with a runtime-cache eviction for
    /// every program node of the authored node `addr` (one per instance) and their compiled
    /// downstream cone.
    ///
    /// The worker reports what it let go, and its event loop stops. Nothing reaches it when the
    /// program holds no work for `addr`, as for [`Self::run_node`].
    pub(crate) fn evict_cache(
        &mut self,
        graphs: &GraphSet,
        addr: NodeAddr,
    ) -> Result<(), NoCompiledWork> {
        let NodeWork {
            compiled,
            program_ids,
        } = self.compiled_for_node(graphs, addr)?;
        self.prepare_install(&compiled);
        self.events_asked = false;
        self.dispatch(|worker| worker.install_and_evict_cache(compiled, program_ids));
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
        graphs: &GraphSet,
        addr: NodeAddr,
    ) -> Result<(), NoCompiledWork> {
        let NodeWork {
            compiled,
            program_ids,
        } = self.compiled_for_node(graphs, addr)?;
        self.prepare_install(&compiled);
        self.dispatch(|worker| worker.install_and_flush_cache(compiled, program_ids));
        Ok(())
    }

    /// Compile `graphs`, and name each program node of the authored node `addr` it holds work
    /// for, refusing when it holds none. For an instance that is each program node inside it, as
    /// its cache mode reaches the values that leave it and a clear reaches what it holds.
    fn compiled_for_node(
        &mut self,
        graphs: &GraphSet,
        addr: NodeAddr,
    ) -> Result<NodeWork, NoCompiledWork> {
        let compiled = self.compile(graphs);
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
            Ok(NodeWork {
                compiled,
                program_ids,
            })
        }
    }

    /// Request cancellation of the in-flight run: the running node finishes and nothing further is
    /// scheduled.
    pub(crate) fn cancel_run(&self) {
        self.worker.cancel_run();
    }

    /// Start the event loop on `document`. The worker's `Update` tears down any prior loop first.
    pub(crate) fn start_event_loop(
        &mut self,
        document: &Document,
        shown: impl Fn(ProgramId) -> bool,
    ) {
        let program = self.compile_for_run(document, shown);
        self.events_asked = true;
        self.send_run(program, RunAsk::EventLoop);
    }

    pub(crate) fn stop_event_loop(&mut self) {
        self.events_asked = false;
        self.dispatch(WorkerBridge::stop_event_loop);
    }

    /// How many runs were asked for; [`WorkerReport::Fence`](scenarium::WorkerReport::Fence)
    /// answers with this count once the last of them is over.
    pub(crate) const fn runs_asked(&self) -> u64 {
        self.runs_asked
    }

    /// Send `program` and the run `ask`, numbered by the count that answers it.
    fn send_run(&mut self, program: RunProgram, ask: RunAsk) {
        let RunProgram {
            compiled,
            unshown,
            taps: _,
        } = program;
        self.prepare_install(&compiled);
        self.runs_asked += 1;
        let fence = self.runs_asked;
        self.dispatch(|worker| worker.run(compiled, unshown, ask, fence));
    }

    /// Send a batch of worker commands. A send only fails once the worker task is gone, and the
    /// host owns that task for the session, so a failure means the worker panicked: it fails
    /// loudly, with that panic, rather than leave the editor alive and inert.
    fn dispatch(&mut self, commands: impl FnOnce(&WorkerBridge) -> Result<(), WorkerExited>) {
        if commands(&self.worker).is_err() {
            self.worker.resume_end();
        }
    }

    /// Take all the worker said since the last drain into the empty `into`; see
    /// [`WorkerBridge::drain`].
    pub(crate) fn drain(&mut self, into: &mut Drained) {
        self.worker.drain(into);
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::Arc;

    use scenarium::CompiledGraph;

    use crate::core::runtime_host::{RunProgram, RuntimeHost};
    use crate::core::worker_bridge::RunAsk;

    impl RuntimeHost {
        /// Run `ask` of `compiled`, a program of a test's own funcs.
        pub(crate) fn run_program(&mut self, compiled: Arc<CompiledGraph>, ask: RunAsk) {
            let program = RunProgram {
                compiled,
                unshown: Vec::new(),
                taps: Vec::new(),
            };
            self.send_run(program, ask);
        }
    }
}

#[cfg(test)]
mod tests;
