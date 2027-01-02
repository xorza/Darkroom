use std::sync::Arc;

use crate::containers::unique;
use crate::exec::cache::disk_store::DiskStore;
use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::program_event::ProgramEvent;
use crate::exec::seeds::RunSeeds;
use crate::identity::program_id::ProgramId;
use crate::worker::activity::RunKind;
use crate::worker::protocol::WorkerMessage;

#[derive(Debug)]
pub(crate) enum LoopCommand {
    Start,
    Stop,
}

/// One wake's messages reduced to what the worker will do, one slot per kind, so a burst of
/// edits installs once. What would not merge comes in batches of its own, as
/// [`Mailbox`](crate::worker::mailbox::Mailbox) says.
///
/// **The graph op, a clear and an install, is the batch's frame of reference.** Reducing to slots
/// loses arrival order, so the apply order is a standing rule, stated by
/// [`WorkerTask::apply_intent`](crate::worker::worker_task::WorkerTask): the clear lands first, the
/// install next, and every later stage is about the program they left.
#[derive(Debug, Default)]
pub(crate) struct BatchIntent {
    /// The program and all it cached go before `install` lands, by the clear of this number.
    pub(crate) cleared: Option<u64>,
    pub(crate) install: Option<Arc<CompiledGraph>>,
    pub(crate) disk_store: Option<DiskStore>,
    pub(crate) ram_headroom: Option<u64>,
    /// The nodes whose inputs the host keeps too; see [`WorkerMessage::HoldValues`].
    pub(crate) hold: Option<Vec<ProgramId>>,
    /// Whether this batch owes every installed node a blob — see
    /// [`WorkerMessage::FlushAllCaches`].
    pub(crate) flush_all_caches: bool,
    pub(crate) loop_request: Option<LoopCommand>,
    /// What this batch's run messages ask for, coalesced, plus the events the running loop fired,
    /// which arrive outside any message.
    pub(crate) seeds: RunSeeds,
    /// The nodes a refresh asks for, apart from `seeds`, as an edit takes a refresh back.
    pub(crate) refresh: Vec<ProgramId>,
    pub(crate) evict_cache: Vec<ProgramId>,
    pub(crate) flush_cache: Vec<ProgramId>,
    /// The last fence, which a cancel leaves in.
    pub(crate) fence: Option<u64>,
    /// What waits for this batch to commit, as a test's `Sync` does.
    #[cfg(test)]
    #[expect(
        clippy::absolute_paths,
        reason = "a test-only field names its type in place of a cfg'd import"
    )]
    pub(crate) syncs: Vec<tokio::sync::oneshot::Sender<()>>,
}

impl BatchIntent {
    /// Merge `msg` into the batch, after the messages merged before it.
    pub(crate) fn push(&mut self, msg: WorkerMessage) {
        match msg {
            // A graph op supersedes the node seeds named before it, which asked about the program
            // it replaces, so one its program lacks is void. The events fired before it wait for
            // the install ([`Self::push_event`]).
            WorkerMessage::Update { compiled } => {
                self.seeds
                    .program_ids
                    .retain(|&program_id| compiled.contains(program_id));
                self.refresh
                    .retain(|&program_id| compiled.contains(program_id));
                self.install = Some(compiled);
            }
            WorkerMessage::Clear(clear) => {
                // A loop belongs to the program it was armed over, and an `Update` merged after
                // this one would read as an edit of that program.
                self.wind_down();
                self.install = None;
                self.hold = None;
                self.cleared = Some(clear);
            }
            WorkerMessage::EvictCache { program_ids } => {
                unique::extend(&mut self.evict_cache, program_ids);
            }
            WorkerMessage::FlushCache { program_ids } => {
                unique::extend(&mut self.flush_cache, program_ids);
            }
            WorkerMessage::FlushAllCaches => self.flush_all_caches = true,
            WorkerMessage::SetDiskStore(cache) => self.disk_store = Some(cache),
            WorkerMessage::SetRamHeadroom(bytes) => self.ram_headroom = Some(bytes),
            WorkerMessage::HoldValues { program_ids } => self.hold = Some(program_ids),
            WorkerMessage::RunSinks => self.seeds.sinks = true,
            WorkerMessage::RunNodes { program_ids } => {
                unique::extend(&mut self.seeds.program_ids, program_ids);
            }
            WorkerMessage::RefreshNodes { program_ids } => {
                unique::extend(&mut self.refresh, program_ids);
            }
            #[cfg(test)]
            WorkerMessage::FireEvents { events } => {
                for event in events {
                    self.push_event(event);
                }
            }
            WorkerMessage::StartEventLoop => self.loop_request = Some(LoopCommand::Start),
            WorkerMessage::StopEventLoop => self.loop_request = Some(LoopCommand::Stop),
            WorkerMessage::Fence(fence) => self.fence = Some(fence),
            #[cfg(test)]
            WorkerMessage::Sync { reply } => self.syncs.push(reply),
        }
    }

    /// Merge an event the running loop fired, once however often it fires.
    ///
    /// **A fired event lives as long as its emitter, not as the loop's tasks**, since nothing
    /// repeats it: a stop, a clear and a cancel void it, and an install keeps it while the loop over
    /// the new program would fire it too
    /// ([`keeps_event`](crate::exec::compile::compiled_graph::CompiledGraph::keeps_event)). Both
    /// reach the batch taken and the mailbox once the loop's tasks are joined, so none fires again,
    /// and every event the planner reads names the installed program. Refused: event tasks that
    /// outlive a rebuild, as the source runs again and may replace the state they wait on.
    pub(crate) fn push_event(&mut self, event: ProgramEvent) {
        unique::extend(&mut self.seeds.events, [event]);
    }

    /// Forget the fired events, as the loop that fired them stops.
    pub(crate) fn void_events(&mut self) {
        self.seeds.events.clear();
    }

    /// Keep of the fired events those `keep` answers for.
    pub(crate) fn retain_events(&mut self, mut keep: impl FnMut(ProgramEvent) -> bool) {
        self.seeds.events.retain(|&event| keep(event));
    }

    /// Forget what it would run and stop its loop, as before a clear or a shutdown. What a person
    /// asked of the program and its cache stays.
    pub(crate) fn wind_down(&mut self) {
        self.void_runs();
        self.loop_request = Some(LoopCommand::Stop);
    }

    /// Whether it holds an eviction or a flush, which is about its own program and store.
    pub(crate) const fn owes_cache_work(&self) -> bool {
        self.flush_all_caches || !self.evict_cache.is_empty() || !self.flush_cache.is_empty()
    }

    /// Forget every run the batch asks for, as a cancel does. Everything else stays: a graph op,
    /// a store, a headroom, cache maintenance and a loop command are not runs.
    pub(crate) fn void_runs(&mut self) {
        self.seeds.clear();
        self.void_refresh();
    }

    /// Forget the refresh alone, as an edit does.
    pub(crate) fn void_refresh(&mut self) {
        self.refresh.clear();
    }

    /// Whether an edit may take the batch's run away: it refreshes, and asks for no other run. A
    /// fired event is another, as nothing would fire it again.
    pub(crate) const fn is_refresh(&self) -> bool {
        !self.refresh.is_empty()
            && self.seeds.is_empty()
            && !matches!(self.loop_request, Some(LoopCommand::Start))
    }

    /// Who asked for its run, read before the refresh joins the seeds.
    pub(crate) const fn run_kind(&self) -> RunKind {
        if self.seeds.sinks || !self.seeds.program_ids.is_empty() {
            RunKind::Asked
        } else {
            RunKind::Unasked
        }
    }

    /// Whether the batch asks the worker for nothing.
    pub(crate) fn is_empty(&self) -> bool {
        let Self {
            cleared,
            install,
            disk_store,
            ram_headroom,
            hold,
            flush_all_caches,
            loop_request,
            seeds,
            refresh,
            evict_cache,
            flush_cache,
            fence,
            #[cfg(test)]
            syncs,
        } = self;
        let empty = cleared.is_none()
            && install.is_none()
            && disk_store.is_none()
            && ram_headroom.is_none()
            && hold.is_none()
            && !flush_all_caches
            && loop_request.is_none()
            && seeds.is_empty()
            && refresh.is_empty()
            && evict_cache.is_empty()
            && flush_cache.is_empty()
            && fence.is_none();
        #[cfg(test)]
        let empty = empty && syncs.is_empty();
        empty
    }

    /// Forget the batch, keeping the buffers.
    pub(crate) fn clear(&mut self) {
        self.cleared = None;
        self.install = None;
        self.disk_store = None;
        self.ram_headroom = None;
        self.hold = None;
        self.flush_all_caches = false;
        self.loop_request = None;
        self.void_runs();
        self.evict_cache.clear();
        self.flush_cache.clear();
        self.fence = None;
        #[cfg(test)]
        self.syncs.clear();
    }
}

#[cfg(test)]
mod tests;
