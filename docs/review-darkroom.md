# Review: `crates/darkroom` and `crates/darkroom-app`

Both crates at `59133dd1c`: 52,000 lines of production code and 27,000 of tests. The review read
every module; a disposable copy then ran the probes that could settle a finding. An item marked
**[ran]** was seen to fail, or was timed, in a run. Every other one was traced through the code and
not run. One item is marked **[unsettled]**.

- [Part 1: Proposal](#part-1-proposal): the causes, the target, the decisions
- [Part 2: Plan](#part-2-plan): the batches

Paths are under `crates/darkroom/src/` unless they start with `crates/`, `palantir/`, `packaging/`
or `docs/`. `app/` in an item is `gui/app/`, and `graph_ui/` is `gui/pane/graph_ui/`.

# Part 1: Proposal

The shape is right and stays: `platform → core → gui → driver` holds with no exception, state has
single owners, threads are few and named, and a settled frame allocates nothing. The defects sit at
seams, where a value crosses from one owner, pass or process to another. The target moves no layer.
It adds a few types and removes about as many.

## Root causes

Ordered by what they cost a person who uses the editor.

1. **State read in an earlier pass is taken for the document of this one.** The edit gate calls a
   node or a tie that went away stale and drops the edit, but a port, an event or a wire that went
   away is "malformed", which panics in every build. An undo, a followed library or a missing func
   gets there with ordinary input. (Batch 1)
2. **Text and numbers from outside are trusted past the border.** A clip's order and references, a
   tool call's floats, an archive's names, sizes and entries are each stated in a doc comment and
   checked by no one. Two clips and one tool call end the session. (Batches 2, 4, 5)
3. **A document or a session ends by several routes, each doing its own part of the work.** The
   window's X, a quit, a replace and a Save As differ in whether they end the recovery copy, stop
   the pack and carry the pending question. (Batch 3)
4. **"The active graph" is a plain field with many writers.** Nothing ties it to the open tabs, so
   commands, status bar and inspector can act on a graph no one sees. (Batch 6)
5. **"The library's definition" is one file's copy.** A share is recorded against whichever file was
   written, an open library file is compared with itself, and two equal files read as one. (Batch 8)
6. **One figure answers two questions.** The content revision serves the recovery and the digests, a
   status family both a scan and a publish, one decimal count both 0.3 and 0.0004, the texture's size
   the source's size. (Batches 1, 7, 10, 11)
7. **"Each path the document holds" leaves out the interface defaults**, and three functions decide
   alone whether an input reads or writes its file. (Batch 5)
8. **What the worker did reaches the editor by guess or by two routes.** An eviction is predicted by
   the editor, preview values travel beside the reports, and one run is sent as several posts.
   (Batch 9)
9. **A fact of the graph is asked of an input.** Read-only is known to a constant editor and not to
   the title, menus, ghosts or the viewer beside it. (Batch 10)
10. **The two canvas heuristics depart from their sources.** The strand order updates every band from
    the old state where the method sweeps, and the band's direction is computed by two rules.
    (Batch 12)

## Target: data structures

Only what the target adds or changes. A type with no declaration here stays as it is.

### `core/document/`

```rust
// mod.rs
pub(crate) struct Document {
    /// A graph an open tab shows. Private: `activate` and `settle_active` alone write it.
    active: GraphId,
    // the other fields stay
}
pub(crate) const fn active(&self) -> GraphId;
pub(crate) fn activate(&mut self, graph: GraphId);              // nothing where no tab holds `graph`
fn settle_active(&mut self);                                    // else a visible graph tab's, else Main
pub(crate) fn reconcile(&mut self, library: &Library, manifest: &Manifest) -> Reconciled;
pub(crate) fn viewed(&self, program_id: ProgramId) -> bool;     // a viewer shows it, its tab the group's visible one
pub(crate) fn has_live_preview(&self) -> bool;                  // any enabled preview node in the set
pub(crate) fn for_each_path(&self, visit: impl FnMut(PathHolder, &str));
pub(crate) fn map_paths(&mut self, map: impl FnMut(&str) -> Option<String>);

// path_holder.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathHolder {
    Input(NodeAddr),
    InterfaceDefault { compound: CompoundId, port: PortId },
}

// path_use.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathUse { Reads, Writes, Folder }
pub(crate) fn of_type(data_type: DataType) -> Option<PathUse>;
pub(crate) fn of_input(scope: Scope<'_>, graph: &Graph, port: InputPort) -> Option<PathUse>;

// reconciled.rs, with DocumentRepair, ViewRepair and ForeignPath moved in
#[derive(Debug, Default)]
pub(crate) struct Reconciled {
    pub(crate) repairs: Vec<DocumentRepair>,        // gains LayoutReset { error: DockError<TabRef> }, loses Eq
    pub(crate) foreign_paths: Vec<ForeignPath>,
    pub(crate) unknown_types: Vec<UnknownType>,
}

// read_document.rs, in place of layout_file.rs's `deserialize`; `Document` loses its `Deserialize`
/// A document as a file gave it, before `reconcile`.
#[derive(Debug, Deserialize)]
#[serde(from = "SavedDocument")]
pub(crate) struct ReadDocument { pub(crate) document: Document, refused_layout: Option<DockError<TabRef>> }
/// `Document`'s fields, `layout` as the `DockLayout<TabRef>` the file holds.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDocument { layout: DockLayout<TabRef>, .. }
pub(crate) fn reconcile(&mut self, library: &Library, manifest: &Manifest) -> Reconciled;   // then `document` is taken

// sync_state.rs
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DefinitionDigest {
    pub(crate) whole: CompoundDigest,
    /// The own digest of the definition and of each one it places, by the id this side holds it under.
    pub(crate) own: BTreeMap<CompoundId, CompoundDigest>,
}
pub(crate) struct UntouchedDigests { whole: Vec<CompoundId>, own: Vec<OwnUntouched> }
struct OwnUntouched { holder: CompoundId, definition: CompoundId }

// wire_key.rs
pub(crate) fn of_wiring(wiring: &Wiring) -> impl Iterator<Item = WireKey> + '_;
pub(crate) fn of_ghosts(ghosts: &GhostWiring) -> impl Iterator<Item = WireKey> + '_;
```

- `Document`: the edited value. `active` names a graph with an open tab; `apply_view`,
  `prune_views` and `reconcile` end in `settle_active`, and `validate` checks it.
- `PathHolder`: who holds a path. The two walks visit constants, ghost constants and interface
  defaults, and no other code walks paths.
- `PathUse`: the one answer to what an input does with its path. It resolves through the scope, so a
  func, an instance and a boundary node answer alike.
- `Reconciled`: what the document repaired. It knows of no file.
- `DefinitionDigest`: a share stands on its own, and asks nothing of the shares of the compounds it
  places. `own` always holds the definition's own id; `of(graphs, id)` is the only constructor.

### `core/edit/`, `core/clip/`, `core/open_document/`

```rust
// edit/document_request.rs: `InGesture` goes; `MoveSelection` and `SetTieAngle` lose their field
Graph { graph: GraphId, intent: GraphIntent, gesture: Option<GestureId> },

// edit/edit_facts.rs
pub(crate) struct EditFacts {
    /// What a compound's digest or its last share reads changed. A move, a tie, a stacking and a
    /// selection change none of it.
    pub(crate) definition: bool,
    // the other fields stay
}

// edit/undo_history/mod.rs
pub(crate) struct UndoHistory { entries: VecDeque<Vec<u8>>, packed_bytes: usize, cursor: usize, open: Option<OpenGesture> }
pub(crate) fn withdraw(&mut self, gesture: GestureId, document: &mut Document, on_step: &mut dyn FnMut(&UndoStep));

// edit/step/undo_step.rs
pub(crate) fn land(self, document: &mut Document, steps: &mut Vec<UndoStep>);   // nothing for a no-op

// edit/step/set_node.rs: `ties` is what a Replace's wires keep, the default for another insertion
pub(crate) fn insertion_in_place(entry: &NodeEntry, record: DetachedNode, ties: SetTies) -> Self;

// edit/fragment.rs
pub(crate) struct Remapped { pub(crate) fragment: Fragment, pub(crate) nodes: HashMap<NodeId, NodeId> }
pub(crate) fn remap(self, fresh: impl FnMut() -> u128) -> Remapped;
pub(crate) fn is_whole(&self) -> bool;                          // each route's ties are among its ties

// clip/mod.rs: `None` for a fragment that is not whole, a relative path, a repeated or nil id
pub(crate) fn parse(text: &str) -> Option<Self>;

// open_document/mod.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditSource { Pane, App }
pub(crate) fn commit(&mut self, requests: impl IntoIterator<Item = DocumentRequest>, library: &Library, source: EditSource) -> EditFacts;
pub(crate) const fn definition_revision(&self) -> u64;
pub(crate) fn canonical_path(&self) -> Option<&Path>;
pub(crate) fn from_loaded(path: PathBuf, loaded: document::Loaded, library: &Library) -> Loaded;   // batch 14
/// The open document's file; `OpenDocument::on_disk` holds it.
struct OpenFile {
    at: OnDisk,                                                 // what a recovery copy holds
    canonical: PathBuf,                                         // `at.path` with its links resolved
}

// open_document/load_report.rs
#[derive(Debug, Default)]
pub(crate) struct LoadReport { pub(crate) reconciled: Reconciled, pub(crate) refused_entries: Vec<RefusedEntry> }
```

- `MalformedIntent` keeps what no document could take: a nil id, a position that is not finite, a
  foreign seed, a self-subscription, an empty tie. `WireAbsent`, `RouteIdxOutOfRange` and
  `TieAlreadyOnRoute` go.
- `Fragment::nodes` runs back to front, so its order is the stacking and the clip format stays.
- `EditSource::Pane` makes the edited graph the active one; `App` (a landed job, a pick, a publish, a
  follower) leaves it. `drain_requests` passes the first; `Session::apply_edits`, through `commit`, the second.
- `definition_revision` keys the pane header's standing and the palette's rows; `content_revision`
  keeps one reader, the recovery.
- `UndoHistory`: `packed_bytes` is the sum of the entries, held to 16 MiB by `pop_front`.

### `core/shared_library/`, `core/status_log/`, `core/io/`

```rust
// shared_library/mod.rs
pub(crate) struct LibraryEntry {
    pub(crate) id: CompoundId, pub(crate) name: String, pub(crate) digest: CompoundDigest,
    files: Vec<usize>,                                          // each file that holds it, never empty
}
#[derive(Clone, Copy, Debug)]
pub(crate) enum Listing<'a> { Absent, OpenFile, One(&'a LibraryEntry), Several }
struct LibraryFile { path: PathBuf, canonical: PathBuf, document: Document, manifest: Manifest }
pub(crate) fn listing(&self, id: CompoundId, open: Option<&Path>) -> Listing<'_>;   // `open` canonical
pub(crate) fn is_shared_through(&self, id: CompoundId, path: &Path) -> bool;
// shared_library/publish.rs
PublishError::HeldTwice { paths: Vec<PathBuf> }
// shared_library/scanner.rs
pub(crate) fn is_scanning(&self) -> bool;

// status_log/mod.rs
pub(crate) enum StatusFamily { Run, Cache, Document, Preferences, Edit, View, LibraryScan, Publish, Job }
pub(crate) struct StatusLog { standing: Vec<StatusEntry> }      // one a family at most, the latest last

// io/document/file_job.rs
pub(crate) enum JobKind { Pack, Export, Open }                  // Open: batch 14
pub(crate) enum JobResult {
    Packed(Result<Copies, PackError>),
    Exported(Result<SaveReport, DocumentSaveError>),
    Opened { path: PathBuf, loaded: Result<document::Loaded, DocumentLoadError> },
    Cancelled,
}
pub(crate) fn cancel_pack(&self) -> bool;                       // whether one ran; `cancel(kind)` from batch 14
pub(crate) fn start_open(&mut self, path: PathBuf, decoded: Decoded);

// io/document/mod.rs: `Loaded` and `FileOwned` hold a `ReadDocument`, as `RecoveryFile` does; batch 14
pub(crate) fn decode(path: &Path) -> Result<Decoded, DocumentLoadError>;
pub(crate) struct Decoded { file: FileOwned, archive: Option<ZipArchive<File>>, stamp: Option<FileStamp> }
pub(crate) fn needs_unpack(&self, path: &Path) -> bool;         // a bundled file it names is not in the folder
pub(crate) fn into_loaded(self, path: &Path, progress: &JobProgress) -> Result<Loaded, DocumentLoadError>;

// io/document/resources/
RefusedEntry::NoSpace { path: PathBuf, size: u64, free: u64 }
pub(crate) enum Repointed {                                     // pack: one `Interface` a compound
    Input { graph: GraphId, port: InputPort, value: ConstValue },
    Interface { compound: CompoundId, to: Interface },
}
// io/preferences/
pub(crate) fn merged(on_disk: &Preferences, base: &Preferences, session: &Preferences) -> Preferences;
pub(crate) fn save(&self, base: &Preferences, session: &Preferences) -> Result<Saved, PreferencesSaveError>;
PreferencesSaveError::{ Locked { path: PathBuf }, Reread(#[from] PreferencesLoadError) }           // beside its other cases
```

- `Listing` splits what `entry`'s `None` stood for. Update, Publish and Follow are offered for `One`
  alone; `OpenFile` reads "this is the library's file", `Several` "in several versions in the library".
- `StatusLog`: a success clears its own family alone, and what stood before shows again.

### `core/worker_outbox/`, `core/worker_bridge/`, `crates/scenarium`

```rust
// core/worker_outbox/mod.rs, in place of ReportMailbox and PreviewSink
pub(crate) struct WorkerOutbox { pending: Mutex<Pending> }
struct Pending { reports: VecDeque<WorkerReport>, published: HashMap<ProgramId, DynamicValue>, superseded_runs: u64 }
#[derive(Debug, Default)]
pub(crate) struct Drained { pub(crate) reports: VecDeque<WorkerReport>, pub(crate) published: HashMap<ProgramId, DynamicValue> }
pub(crate) fn post(&self, report: WorkerReport);
pub(crate) fn publish(&self, program_id: ProgramId, value: DynamicValue);
pub(crate) fn drain(&self, into: &mut Drained) -> u64;          // the superseded runs

// core/worker_bridge/mod.rs, in place of install_for_run, run_sinks, run_nodes, refresh_nodes, start_event_loop
pub(crate) enum RunAsk { Sinks, Nodes(Vec<ProgramId>), Refresh(Vec<ProgramId>), EventLoop }
pub(crate) fn run(&self, compiled: Arc<CompiledGraph>, unshown: Vec<ProgramId>, ask: RunAsk) -> Result<(), WorkerExited>;

// scenarium/src/worker/protocol.rs
WorkerReport::Evicted { program_ids: Vec<ProgramId>, cache_ram_bytes: usize }
WorkerReport::Ended
// scenarium/src/exec/cache/runtime_cache
pub(crate) struct CacheEviction { pub(crate) evicted: Vec<ProgramId>, pub(crate) failures: Vec<CacheNodeFailure> }
// scenarium, accessors
pub fn is_empty(&self) -> bool;                                 // CompiledGraph
pub fn defaults(&self) -> impl Iterator<Item = (PortId, &ConstValue)>;              // Interface
pub fn interface_defaults_mut(&mut self) -> impl Iterator<Item = &mut ConstValue>;  // GraphSet
```

- `WorkerOutbox`: all the worker says, in one order under one lock. `Cleared` empties `published` and
  `Evicted` drops its nodes. Its bound is `ReportMailbox`'s, plus one value a preview; `Evicted`
  answers a command, so it is structural there, and no later report merges across it.
- `Evicted` is measured after the eviction and names what went, a node whose blob could not be removed
  not among them.

### `gui/`

```rust
// app/mod.rs
pub(crate) struct App {
    recovery: Option<Recovery>,                                 // taken when the session ends
    recover: Option<RecoverPrompt>,                             // outlives the open document
    // the other fields stay
}
enum CloseAnswer { Close, Keep }
enum Transition { Done, Dropped }
PendingTransition::Adopt(Box<open_document::Loaded>)                          // batch 14: an open whose job landed
fn answer_close(&mut self) -> CloseAnswer;
fn end_recovery(&mut self);
fn perform(&mut self, transition: PendingTransition) -> Transition;

// app/conflict_dialog.rs
pub(super) struct ConflictPrompt { path: PathBuf, then: Option<Waiting> }
/// What the save that met the conflict was for.
struct Waiting { transition: PendingTransition, dont_ask_again: bool }

// app/document_dialog.rs: `Recover` goes from `DocumentDialog`
pub(super) enum DialogStep { Up(DocumentDialog), Answered(DialogAnswer) }
pub(super) enum DialogAnswer {
    Dismissed,
    Discard { transition: PendingTransition, outcome: DiscardOutcome },
    Overwrite(ConflictPrompt), SaveAs(ConflictPrompt), Export(ExportDialog), Replace(ReplacePlan),
}
pub(super) fn record(self, ui: &mut Ui, theme: &Theme, file_name: Option<&str>) -> DialogStep;
// app/confirm_dialog.rs
pub(super) struct DialogButton<T> { part: &'static str, label: &'static str, answer: T }
pub(super) fn scroll_list(ui: &mut Ui, name: &'static str, rows: impl FnOnce(&mut Ui));
// app/session/mod.rs
pub(crate) fn open_pass(&mut self, ui: &mut Ui, stage: Stage<'_, AppCtx<'_>>);          // input, else settle

// graph_ctx/node_ctx.rs
pub(crate) enum PortLabel<'a> { Named(&'a str), Numbered(PortId) }
pub(crate) fn shown_input(self, port: PortId) -> PortLabel<'a>;     // and shown_output, shown_event
pub(crate) fn read_only(self) -> bool;

// format/shown_value.rs, format/type_label.rs
pub(crate) fn float_decimals(value: f64) -> usize;
pub(crate) struct ShownValue<'a>(pub(crate) &'a ConstValue);        // by the value's own kind
pub(crate) struct TypeLabel<'a> { .. }                              // moved from port_row

// pane/graph_ui/pane_header/library_actions.rs
#[derive(Clone, Copy, PartialEq, Eq)]
struct ReadAt { definitions: u64, scan: u64 }
#[derive(Default)]
pub(super) struct LibraryActions { standing: Option<Standing>, publish_ask: Option<PublishAsk> }
struct Standing { at: ReadAt, state: Option<SyncState> }
struct PublishAsk { at: ReadAt, overwritten: Vec<String> }

// pane/graph_ui/gesture/
pub(crate) struct CameraGesture { held: Option<Held> }
enum Held { Pan(Vec2), Scrub { anchor: Viewport } }
const fn pointer_held(&self) -> bool;                               // Gestures
struct Search { text: String, folded: String, rows: PaletteRows, focused: usize, at: ReadAt }
struct Listed { row: PaletteRow, landing: Option<Landing>, rank: Rank }
PaletteRow::Compound { id: CompoundId, used: bool }

// pane/graph_ui/scene/tie_layout/
fn strand_dir(runs: impl Iterator<Item = Vec2>) -> Option<Vec2>;    // the mean axis; `None` where they cancel
// pane/graph_ui/draw/wire/mod.rs
struct WireEnds<F, H> { .. }                                        // hover: H, H: FnOnce() -> Hover

// state/preview_store/mod.rs
/// What the full textures may hold together, those on screen aside.
const FULL_BYTES_MAX: usize = 512 << 20;
pub(crate) struct DrawablePreview { last_viewed: u64, .. }          // the store's count of syncs then

// pane/image_viewer/mod.rs
struct PanDrag { button: PointerButton, anchor: Vec2 }
struct PreviewDisplay { node: NodeAddr, stretch: DisplayStretch, read_only: bool }
```

- `App.recovery` is `None` from the moment the session ends, so no later line can write a copy.
- `DialogStep` leaves one place that puts a dialog back.
- `ReadAt` replaces a rule of call order: an answer in progress counts while its `at` is the frame's.
  `Search` holds its own, from the same two counters.
- `TintScale` gains `ghost: f32`; `GHOST_INK` and `GHOST_TRIGGER_INK` go.

### `palantir`

```rust
// primitives/input/interaction/drag.rs
Drag::Cut                                                       // one-frame edge: ended with no release
// ui/mod.rs
/// Upload `image` in bands of at most 8 MiB a frame; the handle is resident once the last one lands.
pub fn stream_image(&self, image: Image) -> Result<ImageHandle, ImageSizeError>;
// host/harness/mod.rs
pub fn request_close(&mut self) -> &mut Self;                   // the next frame reads `close_requested`
// driver/agent_window.rs
fn settle_within(&mut self, limit: Duration) -> Result<u32, PlayError>;     // `StillBusy` at `limit`
```

- `stream_image` keeps the image until its last band lands and starts again on a new device, so an
  upload always ends. One upload runs at a time and the rest wait, freed with their handles.
- `FullImage` gains `Uploading(ImageHandle)` between `Converting` and `Resident`.

### `driver/` and `crates/darkroom-app/src/mcp/`

```rust
// driver/mod.rs
pub fn act(&mut self, actions: &[Action], given_up: &dyn Fn() -> bool) -> Result<ActReport, ActFailure>;
// driver/locator.rs
pub enum Side { In, Out, Event, Trigger }
fn find_ports(..) -> Result<Vec<PortRef>, LocateMiss>;
// driver/state.rs, driver/shot.rs
pub struct GraphDetails { pub event_wires: Vec<String>, .. }
pub struct NodeDetails { pub events: Vec<String>, pub disabled: bool, .. }
pub struct LegendNode { pub graph: String, .. }

// mcp/params.rs
#[derive(Clone, Copy, Debug)]
struct Finite(f32);                                                 // Deserialize refuses the rest
struct ShotParams { max_side: Option<NonZeroU32>, .. }
const DRAG_STEPS_MAX: u32 = 600;
enum ParamError { BadChord(..), BadPinch(..), TooManySteps { steps: NonZeroU32 } }
// mcp/session_thread.rs, on the `Clone` handle
pub(super) fn close(&self) -> Result<(), SessionGone>;              // Tasks, with run_and_wait
// mcp/server_end.rs
enum ServerEnd { WindowClosed, .. }
```

## Target: ownership

What changes is marked. `shared` lines are judged below.

```
main                                                       ownership
├─ darkroom::run ─ WinitHost ─ App                         [main thread]
├─ mcp::serve_window
│  ├─ run_driven ─ WinitHost ─ App                         [main thread]
│  ├─ owns Tasks (a clone), by channel (bound 1)           was Arc<SessionThread>
│  ├─ owns Sender<ServerEnd>, Receiver<()> `served`        new
│  └─ thread mcp-server ─ owns SessionThread, ServerEnds, Connection
└─ mcp::serve_headless ─ owns SessionThread, ServerEnds, Connection

SessionThread
├─ owns Tasks ─ channel SyncSender<Posted> (bound 16) → mcp-session
└─ thread mcp-session (joined) ─ owns Session ─ owns Driver
Connection::serve
├─ channel ServerEnd (bound 4) ← reader, writer, session, window
├─ shared Arc<Unanswered>
├─ thread mcp-writer ─ waited for, at most 1 s             was joined with no bound
└─ thread mcp-reader (detached) ─ owns Tasks (a clone)

Driver
├─ owns Backend ─ Offscreen { App, Harness } | Window { WindowLink, Remote<App> }
├─ owns TempDir, LogRing, RunWatch
└─ owns VecDeque<PathBuf> of the last 64 shots             was unbounded

App
├─ owns Session
│  ├─ owns OpenDocument
│  │  ├─ owns Document
│  │  │  ├─ owns GraphSet, main_view, BTreeMap<CompoundId, CompoundSide>
│  │  │  ├─ owns DockState<TabRef>
│  │  │  └─ handle active: GraphId → a graph an open tab shows
│  │  ├─ owns UndoHistory ─ VecDeque<Vec<u8>> (16 MiB), Option<OpenGesture>
│  │  └─ owns content_revision, definition_revision
│  ├─ owns MainWindow
│  │  ├─ owns BTreeMap<GraphId, GraphUi>
│  │  │  ├─ owns CanvasGeometry, TieLayout, NodeUi
│  │  │  ├─ owns Gestures ─ CameraGesture (pan and zoom scrub), Search
│  │  │  └─ owns PaneHeader ─ LibraryActions
│  │  └─ owns HashMap<ViewTarget, ImageViewer>
│  └─ owns Option<DocumentDialog>
├─ owns Option<RecoverPrompt>                              new
├─ owns RuntimeHost
│  ├─ owns RuntimeLibrary ─ shared Arc<WorkerOutbox> ↔ the preview lambda
│  └─ owns WorkerBridge ─ shared Arc<WorkerOutbox> ↔ the worker's callback
├─ owns RunState
│  ├─ owns Drained, shared Arc<CompiledGraph>
│  └─ owns PreviewStore ─ full textures of at most 512 MiB, or those on screen
├─ owns FileJobs ─ Option<FileJob> ─ thread resource-job (joined)
├─ owns LibraryScanner ─ SharedLibrary ─ thread library-scan
├─ owns Option<Recovery> ─ thread recovery-write (joined)
├─ owns StatusLog ─ Vec<StatusEntry>, one a family
└─ owns Requests, Preferences ×2, PreferencesStore, Dialogs, Themes
AppCtx, DocCtx, GraphCtx, NodeCtx, DrawCtx: borrows of the above for one stage of one pass
```

### Every shared handle of the two crates

| Handle | Held by | Verdict |
|---|---|---|
| `core/wake.rs` `Wake = Arc<dyn Fn()>` | worker callback, scan, jobs, converter | kept: threads whose lives overlap, none last by rule |
| `core/runtime_library.rs` `Arc<PreviewSink>` and its `Mutex` | registry, preview lambda | replaced: `Arc<WorkerOutbox>`, which a lambda must own |
| `core/worker_bridge` `Arc<ReportMailbox>` and its `Mutex` | bridge, worker callback | replaced: the same `Arc<WorkerOutbox>`; a merge needs the queue in place, which a channel does not give |
| `Arc<CompiledGraph>` in `RuntimeHost`, `RunState` | worker, editor | kept: immutable, large, read at once |
| `Arc<RunSummary>` in `WorkerReport` | worker, editor | kept: the worker reuses its buffers once the editor drops it |
| `file_job.rs` `Arc<JobProgress>`, two atomics, cancel token | job thread, frame | kept: progress one way, cancel the other |
| `scanner.rs` `Arc<AtomicBool>` | watch callback, scanner | kept: the system's watcher owns its callback |
| `graph_intent` `Rc<[DragStart]>` | the held drag, each frame's intent | kept: immutable, saves a copy a frame, never serialized |
| `quit_flag.rs` `Arc<AtomicBool>` | app, driver | kept: read after the app is gone |
| `dialogs/mod.rs` `Arc<AtomicBool>` | dialogs, driver | kept: read while the main thread is blocked |
| `job_queue.rs` `Arc<Shared>`, `Mutex`, `Condvar` | store, converter | kept: a waiting job is replaced in place |
| `preview_store/error.rs` `Arc<DisplayStretchError>` | the store, one draw | replaced: a borrow from the store |
| `DynamicValue`'s `Arc`, in the previews | cache, store, converter | kept: hundreds of MB, immutable |
| palantir's `ImageHandle` | store, viewer, paint list | kept: palantir's design, the paint outlives the call |
| `macos/open_files.rs` thread-local `RefCell` | the Objective-C method | kept: a callback with no user data |
| `mcp/mod.rs` `Arc<SessionThread>` | main, server thread | replaced: a `Tasks` clone |
| `mcp/connection.rs` `Arc<Unanswered>`, two `Mutex`, `Condvar` | serve, reader, each permit | kept: a permit travels with its answer over three threads |
| `mcp/session_thread.rs` thread-local `Cell`, `Once` | the panic hook | kept: the hook is the process's |

## Target: calls

```
App::record                                                one pass
├─ sweep
│  ├─ RunState::sync(RunFeed, &Ui, &Document)
│  │  ├─ RuntimeHost::drain(&mut Drained) -> u64           panics on Ended, as the worker died
│  │  ├─ apply_report: Evicted → apply_eviction(&[ProgramId], usize)
│  │  └─ PreviewStore::land, reconcile(&Document)          [I/O: GPU]; frees past FULL_BYTES_MAX
│  ├─ land_job
│  │  ├─ Packed → pack::repointed -> Vec<Repointed> → Session::apply_edits  (EditSource::App)
│  │  └─ Opened → OpenDocument::from_loaded → guard_discard(Adopt)
│  └─ LibraryScanner::poll → follow_library → Session::apply_edits             (EditSource::App)
├─ first pass: read_input
│  ├─ answer_close() -> CloseAnswer; Keep → ui.keep_open()
│  │  └─ guard: prompt | quit → save_preferences [I/O], end_recovery, QuitFlag::raise
│  └─ Session::open_pass → chords, MainWindow::input → drain                   (EditSource::Pane)
├─ run_commands
├─ record_dialog → DocumentDialog::record -> DialogStep
│  └─ Discard → perform(transition) -> Transition; the guard goes off only on Done
├─ Session::record → MainWindow::record → panes → drain                        (EditSource::Pane)
├─ spend_relayout, spend_run → RuntimeHost::run_previews
└─ sync_preferences [I/O], then close_window or Recovery::tick [thread]

OpenDocument::commit(requests, &Library, EditSource) -> EditFacts
├─ Graph → GraphIntent::commit(&mut Document, GraphId, &Library, &mut Vec<UndoStep>) -> Result<(), IntentError>
│  └─ stale: a node, port, event, wire or tie the document lost → no step
├─ Cancel → UndoHistory::withdraw, then `otherwise` always, as a plain edit
├─ Compound, Plan → UndoStep::land
└─ UndoHistory::push → land: content_revision, definition_revision, validate (debug)

save_document(path)                                        [I/O: durable]
├─ OpenDocument::save_to -> Result<SaveReport, DocumentSaveError>
├─ the path moved → FileJobs::cancel_pack() -> bool, with a status line
└─ ChangedOnDisk → ConflictPrompt { path, then }; Overwrite, Save As → save_document, then perform(then)

RuntimeHost::{run_once, run_previews, run_node, start_event_loop}
├─ run_previews: Document::has_live_preview() first
├─ Compiler::compile -> Arc<CompiledGraph>                 no I/O
└─ send_run(compiled, unshown, RunAsk)
   ├─ prepare_root [I/O: once a root]
   ├─ WorkerBridge::run → one Mailbox::post
   └─ runs_asked rises for a program that holds a node
RuntimeHost::{evict_cache, flush_cache} -> Result<(), NoCompiledWork>

App::publish(CompoundId)
├─ SharedLibrary::listing(id, open) -> Listing; One alone goes on, with one file
├─ publish::publish -> Result<Published, PublishError>     [I/O]
├─ CompoundIntent::Synced for each `is_shared_through` the file
└─ LibraryScanner::rescan → Wake

Clip::parse(&str) -> Option<Clip> → Clip::paste
└─ Entered::parse (orders by GraphSet::placed_first) → bring_into → Fragment::remap -> Remapped → Plan::commit

GraphUi::input
├─ CameraGesture::input(outer, zoom control) -> Viewport
├─ Gestures::input: a latch only while !pointer_held()
└─ finish_geometry: a framing is answered once the pane and its nodes are measured
GraphUi::record
├─ TieLayout::rebuild: strand_dir; order from the wires' ends, then sweeps in place
├─ WirePass: probe, cull, then hover and paint
├─ TiePass: cross_band, then the cull
└─ PaneHeader::show → LibraryActions::sync(ReadAt)

mcp-reader: Tool::job → params (Finite, ParamError) → Tasks::post
mcp-session: Driver::act(actions, given_up) → each action → Backend::play
serve_window: run_driven returns → Tasks::close → ServerEnd::WindowClosed → `served`, at most 1 s
```

## Target: module layout

```
crates/darkroom/src/core/
├─ document/     + free_name.rs (from edit/), path_holder.rs, path_use.rs, read_document.rs, reconciled.rs
│                − load_report.rs, pane_kind.rs
├─ open_document/ + load_report.rs
├─ recovery/     from io/recovery/
├─ preview_func/ from preview_sink/, the func and its ids alone
└─ worker_outbox/ from worker_bridge/report_mailbox.rs
crates/darkroom/src/gui/
├─ command/      + clip_commands.rs (from frame/), pane_kind.rs (from core/document/)
├─ format/       + type_label.rs (from node_ui/port_row/)
└─ pane/graph_ui/pane_header/ { mod.rs, crumbs.rs, library_actions.rs, tests.rs } from pane_header.rs
```

The order inside `core`, each tier importing only those before it, held by a test:

```
status_log, wake, worker_outbox
preview_func, worker_bridge
document, runtime_library
edit, io
clip, open_document, runtime_host, shared_library
recovery
```

## Decisions

Each goes into the document named once its batch lands: `crates/darkroom/AGENTS.md` where no other is
named.

- **What the document lost is stale, not malformed.** An intent that names a node, port, event, wire
  or tie that is gone makes no step; malformed is what no document could take. A handle to what was
  released answers with an error the caller handles, as gpui's `WeakEntity::update`
  ([docs](https://docs.rs/gpui/latest/gpui/struct.WeakEntity.html)), and ProseMirror states that a
  position "may become invalid" as the document changes
  ([guide](https://prosemirror.net/docs/guide/)). Refused: each gesture filtering what it kept, which
  the next gesture forgets; a stale type taken for stale too, as a drag asks the gate each frame.
  Module doc of `edit/validate.rs`.
- **Esc puts a drag back where it began, whatever landed in between.** The open entry is withdrawn,
  then the start is applied as a plain edit, a no-op when the entry was whole. Refused: holding a
  landed job or library update until the drag ends, which leaves a driver that holds a button waiting
  on work that cannot land. An edit from elsewhere still splits the undo entry, as it came between.
- **A clip is checked where it is parsed**, and `Clip::parse` is the one way in: the order of its
  compounds is derived, its references are held. Refused: relying on the trial commit, which runs
  after the code that trusts them. Module doc of `core/clip`.
- **A session ends by `quit` alone**, which takes the recovery out of the app. Refused: a flag beside
  a recovery that can still write.
- **An answer about the open document dies with it; the question about a crash does not**, so it is a
  field of `App`.
- **The active graph is one an open tab shows**, and only a pane's request moves it. Refused: any
  edit, as a pack or a library update edits graphs nobody looks at.
- **A share holds the digest of each definition under it**, so no other share has to exist for it to
  be read. Refused: a share recorded on each placed compound, which each way to share must remember
  and which misses a copy that came in under another id. Module doc of `sync_state`.
- **A share is with the copy the library lists.** A compound another file lists keeps its own share
  when a compound around it is published. Refused: recording every nested one, by which the author's
  own change read as an update.
- **An update takes out the inner copies it leaves unused**, in its own undo entry, where nobody
  edited, marked or opened them: the update brought them, and one undo brings them back. Blender
  leaves data with no user out of a save
  ([#61209](https://projects.blender.org/blender/blender/issues/61209)). Refused: keeping
  them, one more for each change of the library; taking out each unused compound, as a person deletes
  an instance and means to place it again.
- **The document that is open is not its own library.** Refused: comparing it with its last scan.
- **A definition two files hold is not published**: the error names both. Refused: writing the first,
  after which the library lists none; writing both, which can fail between them.
- **A status stands until its own source clears it**, the latest on show, as each of VS Code's
  diagnostic collections is cleared alone
  ([API](https://code.visualstudio.com/api/references/vscode-api)). Refused: one slot, where an
  unrelated success erased a failed save.
- **The worker's word is one ordered stream**, and it reports an eviction it made. Refused: a store of
  values beside the reports, which a `Cleared` did not empty; the editor predicting an eviction.
- **A float shows the fewest decimals, three at least, that hold it within 0.5 %**, as Blender raises
  a field's precision so that 0.00001 does not read 0.00
  ([`calc_float_precision`](https://raw.githubusercontent.com/blender/blender/main/source/blender/editors/interface/interface_utils.cc)).
  Refused: a fixed count, by which 0.0004 read 0.000 and a scrub stored 0; significant digits alone,
  which drop the zeros that line a column up; an exponent form past palantir's 15 decimals, so a value
  under 5e-16 still reads as zero, which no input here is set to.
- **The viewer measures in the source's pixels**, so 100 % means the image's own scale on every
  device. Refused: the texture's, which a device's limit changes.
- **A strand's order comes from its wire's ends, then sweeps that read what they wrote.** The layered
  method too orders a rank against one already reordered, forward and then back (Gansner et al., "A
  Technique for Drawing Directed Graphs", section 3,
  [paper](https://www.graphviz.org/documentation/TSE93.pdf)). Ties have no ranks, as two wires may pass
  two ties in opposite orders, so a sweep goes by the bands' order and reads both neighbors. In a
  simulation of 3,000 random layouts it was beaten in 9 % of them, the present rule in 11 %, one
  neighbor a sweep in 18 %, the ends alone in 36 %; of parallel and fanned wires through three ties
  it crosses none. Refused: those three; the median, better by that paper on large ranks and one more
  rule for a band of a few strands. Extends "A route is stored, a strand's slot is derived".
- **An interface input's path default is a path the document holds**, saved, packed, listed and
  stripped as a constant's is; a digital asset's file parameter takes one in Houdini too
  ([forum](https://www.sidefx.com/forum/topic/60869)). A collapse still sets none, as the port was
  not authored for others. Refused: no default on a path port, by which each instance needs its path
  set by hand.
- **An archive unpacks off the frame**, as a job beside the document it will replace, where something is
  left to unpack; Kdenlive too extracts an archived project in a step of its own
  ([manual](https://docs.kdenlive.org/en/project_and_asset_management/file_management/archiving.html)).
  Refused: one frame as long as the disk takes; a job for each open, which makes a plain file's open
  two steps for nothing.
- **A gesture that was cut off commits nothing it had only drawn**: palantir tells a release from a
  press that lost its window, as the web tells `pointerup` from `pointercancel`
  ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/Element/pointercancel_event)). A value field
  and a moved node keep where they got to, as each frame showed it. Refused: one edge for both, by
  which a half-drawn cut deleted what lay under it. palantir's `AGENTS.md` holds its half.
- **The full textures last viewed stay, up to 512 MiB**, the least recently viewed going first and
  those on screen kept: five at 24 MP, so two previews compared in one viewer flip at once. The
  worker's cache drops its values by the same rule. Refused: freeing one as its viewer turns away,
  which shows the thumbnail at each flip; keeping each until its node goes, which has no bound.
- **A pane layout that does not load is reset and reported**, as each other inconsistency a load can
  mend: how the panes were split must not keep a graph closed. Microsoft's Reactor docking likewise
  never throws on a load, logs the reason and leaves the app its default layout
  ([persistence](https://microsoft.github.io/microsoft-ui-reactor/main/reference/docking/persistence)).
  Cost: the next save writes the default over it. Refused: failing the decode.
- **Replace keeps the route of a wire it carries over**, under the new port's number where that
  differs: the node keeps its id and its place, so the wire joins the same two ends. A wire is still
  both of its ends, and one moved to another node or port by hand drops its route. Refused: dropping
  each, by which every ribbon round a node is tied again after a Replace.
- **An answer to a conflict carries on what the save was for**, as a save that met none does. Refused:
  dropping the quit or the open, which the person then asks for twice.
- **A large image uploads in bands, a bounded number of bytes a frame**, as Bevy bounds what a frame
  sends to the GPU
  ([`RenderAssetBytesPerFrame`](https://docs.rs/bevy_render/0.18.1/bevy_render/render_asset/index.html)).
  Refused: one write, a frame of 32 ms at 61 MP; tiles drawn side by side, whose seams a linear
  filter shows.
- **A band's direction is the mean axis of its strands**, each angle doubled, averaged and halved, the
  standard mean of undirected lines (Mardia and Jupp, *Directional Statistics*;
  [the same in a CRAN package](https://cran.r-project.org/web/packages/tectonicr/vignettes/statistics.html)).
  Refused: the sum of the directions, which cancels for two opposite wires; each turned to the
  first's way, which hangs on which is first and jumps as one passes a right angle to it.
- **A bundled file's name is one every system takes**, checked as text and not by the running
  system's rules: the reserved characters, device names and trailing dot or space of
  [Naming Files](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file). Refused: the
  source's own name, which another system does not unpack. Module doc of `resource_name.rs`.
- **An unpack is held to the free space, not to a total.** Refused: a cap, as a real project may hold
  hundreds of GiB.
- **Two editors merge their preferences by field, under a lock**, as `QSettings` merges an INI file
  under an advisory lock ([docs](https://doc.qt.io/qt-6/qsettings.html)). Refused: following the file
  live, which changes a running editor under a person's hands; the last writer, which drops the
  other's choices.
- **An act stops where its caller did**, between two actions, as MCP asks that a receiver of a
  cancellation stop processing
  ([cancellation](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/cancellation)).
  Refused: cutting an action in half, which can leave a button held.
- **A driven session keeps its last 64 shots.** Its answer carries the picture itself, so the file is a
  copy an agent may read again soon. Refused: all of them, in a folder that is RAM on some systems.
- **`ModuleOrder` holds the order inside `core` too**, by a folder it is given. Refused: trust, under
  which four modules came to import each other in a ring.

## Looked at and kept

So that no one "fixes" them:

- `App` is large because it mediates; a type per topic would take 4 to 6 owners as parameters.
- `GraphCtx → UnsettledCtx → CanvasCtx` and `DrawCtx` are four types on purpose: a step before the
  geometry is rebuilt cannot read it.
- The gesture controllers stay apart; their buffers outlive a gesture. One enum was considered.
- `SubscriptionUi` beside `WireUi`, `BroughtIn::repoint` beside `Fragment::repoint`: alike, not the same.
- `ReportMailbox`'s merge rules, the preview tickets kept as a span, the values drained before the
  reports until batch 9 removes the need.
- `FileJob` holds a channel and a join handle: the wake is sent from inside the thread.
- The save on the frame, the recovery's clone, the whole folder read a scan: recorded decisions.
- The `mcp` files import each other in a ring through one constant and one enum: one private unit.
- The 256 MiB copy test takes 0.16 s, and no test passes 1 s when it runs alone. **[ran]**

# Part 2: Plan

Whoever addresses an item deletes it, and the batch with its last item. Each batch leaves the build and
the tests green. Batches run in order; "after" names a real dependency. An item states its test where
one is not obvious from the defect. What an item adds to palantir lands there first, with palantir's own
gate and its `AGENTS.md` entry.

## Batch 1: what went away is stale

Files: `core/edit/{validate,error,edit_facts,document_request}.rs`, `core/edit/graph_intent/`,
`core/edit/undo_history/`, `core/edit/step/`, `core/open_document/mod.rs`, `gui/graph_ctx/node_ctx.rs`,
`graph_ui/gesture/`, `graph_ui/pane_header.rs`.

- [ ] **1.1 [ran]** `graph_intent/mod.rs` `SetSubscription`, `SetInput`: an event wire released after an undo
  or a library update took its port panics (`UndeclaredEvent` is malformed). The four `Undeclared*`
  rejections give `Ok(None)`; a self-subscription and a seed of `AddNode` stay malformed. So does an
  `AddNode` or a `ReplaceNode` of a compound the set lost (`Unresolved::MissingCompound`), which a
  Replace dialog can hold through a library update; a missing func stays malformed. Four rows of
  `ports_the_declaration_lacks_are_refused` change; add the drag of `subscription_ui.rs` over a
  compound whose interface loses the event.
- [ ] **1.2 [ran]** `graph_intent/mod.rs` `insert_routes`: a tie line released in the frame its wire goes
  panics (`WireAbsent`, `RouteIdxOutOfRange`). Skip a wire the graph lost or one already on the tie,
  clamp `at` to its route, make no step when none is left; the two variants and `TieAlreadyOnRoute`
  go, an empty list stays `EmptyTie`. Test: one held and one
  gone wire tie the held one.
- [ ] **1.3 [ran]** `gesture/tie_ui/tie_menu_ui.rs` `release_label`: a right-click on a tie that holds a
  ghost wire panics, as on any project whose func is missing. `NodeCtx::shown_input`, `shown_output`,
  `shown_event` answer the declared port, else the ghost port's saved name, else its number. Test: the
  menu over a wire into a ghost node, and over one whose port is gone.
- [ ] **1.4** `gesture/new_node_ui/{mod,node_palette,landing}.rs`: a palette opened by a dropped wire keeps
  its landing port while a followed compound updates; a removed port panics at the next frame, a retyped
  one at the pick. `Search::at` holds the `definition_revision` and the scan it was filtered from, and
  refilters as either moves, keeping the focused row by identity. After 1.8.
- [ ] **1.5** `gesture/wire_ui/mod.rs`, `gesture/subscription_ui.rs:104`: a drag whose start port is gone
  reads as a release. End it, as when its node goes.
- [ ] **1.6** `open_document/mod.rs:227`, `undo_history/mod.rs:119`: Esc after an edit landed mid-drag leaves
  the nodes part-way. The `Cancel` arm always applies `otherwise`, with no gesture; `withdraw` returns
  nothing. Test: extend `a_cancel_takes_the_gesture_back_whole` by a second move before the cancel.
- [ ] **1.7** `gesture/gestures.rs`: two buttons hold two gestures at once, against `held_item`'s doc.
  `pointer_held()` (drag, wires, band, breaker, tie line, knob; not the camera) keeps a second from
  latching; a pan still starts.
- [ ] **1.8** `open_document/mod.rs:333`, `edit_facts.rs`, `pane_header.rs:165`: each frame of any drag
  digests the open library compound: 0.8 ms a frame for eight nested ones of 100 nodes **[ran]**.
  `EditFacts::definition` is true for every step but `SetPoss`, `SetTies`, `SetDepth` and
  `SetSelection`; `land` moves `definition_revision` by it, and the header keys on it.
- [ ] **1.9** `document_request.rs:34`, `graph_intent/mod.rs:719`: the gesture is named by the request and
  by two intents, held equal in debug alone. `Graph` carries `Option<GestureId>`; `InGesture`, the two
  fields and `GraphIntent::gesture` go, and one helper commits, settles and folds in `commit`.
- [ ] **1.10** `gesture/tie_ui/tie_widget.rs:85`: Esc on the knob writes the old angle into the open entry.
  It takes `push_cancel`, as the group drag does.
- [ ] **1.11** `new_node_ui/palette_rows/mod.rs:48,155`: `uses` scans the graph set once a row a frame and
  twice a comparison. `Listed::rank` and `PaletteRow::Compound::used` are worked out once a refilter.
- [ ] **1.12** Gate cases with no test: `KeepInput` and `KeepSubscription` of a live wire the graph refuses;
  `ReplaceNode` of a boundary node, an unknown id and a nil one, which reports `Role::RemoveNode`;
  `NotRepointable`; `SetInterface`, a tie and a move in a read-only compound; `ports` in
  `each_shape_fact_strands_the_geometry`. Rows in the tables there.
- [ ] **1.13** `gesture/button_stroke.rs:68`: switching application in mid-stroke makes the cut, with every wire
  and node under the unfinished line. palantir's `Drag::Cut`, the edge `cut_gesture` and a vanished
  widget leave in place of `Stopped`; the stroke answers `Idle` on it, and the wire, the band and the
  tie line drop theirs as on Esc. A node drag keeps where it got to, and palantir's `Slider`,
  `DragValue`, `Splitter` and tabs take it as `Stopped`. Test: hold the cutter over a wire, send
  `SurfaceFocusLost`: no intent.

## Batch 2: clips, fragments and steps

Files: `core/clip/`, `core/edit/{fragment,bring_in,unwired,port_edit}.rs`, `core/edit/collapse/`,
`core/edit/compound_intent/`, `core/edit/step/`, `core/edit/undo_history/`, `core/document/wire_key.rs`,
`gui/command/mod.rs`.

- [ ] **2.1 [ran]** `clip/mod.rs` `parse`, `fragment.rs:315`: a clip whose route names a tie it lacks panics
  at the paste. `parse` refuses it through `Fragment::is_whole`.
- [ ] **2.2 [ran]** `bring_in.rs:117`: a clip that lists a compound before one it places panics in the trial
  commit. `Entered::parse` orders the definitions by `placed_first`, each once, and the callers owe no
  order; an update takes its own definition by id. Test: a nested clip reversed pastes as the plain one.
- [ ] **2.3** `clip/mod.rs`: a relative path in a clip enters memory, and a debug build panics. `parse`
  refuses what `PathForm::of` calls relative.
- [ ] **2.4** `clip/tests.rs:58`: the size bound is tested with text that fails anyway. Pad a valid clip: it
  parses at `MAX_BYTES` and not one byte past.
- [ ] **2.5** `fragment.rs:93`: copies of overlapping nodes stack in the order of their random ids. `capture`
  sorts by `(z, node_id)` and states the order on `Fragment::nodes`.
- [ ] **2.6** `collapse/mod.rs:327`, `fragment.rs:212`: `expand` rebuilds the id map `remap` threw away and
  relies on its call order. `remap` returns `Remapped`; the `VecDeque` and the popped selection go.
- [ ] **2.7** `collapse/mod.rs:136,176`: a collapse numbers its ports by random node id, so wires cross.
  Inputs sort by the topmost consumer's `(y, x)` and then its port's place, outputs by the source's.
- [ ] **2.8** `graph_intent/mod.rs:845` `replace`: each tie on the node is dropped, wires whose ends both
  stay included. Each wire and ghost wire of `entry` is mapped through `remap`, its event ends
  included. Where the new record holds the mapped wire, the insertion's ties give that wire the old
  route; the removal still releases the old one, so undo is the two steps back. A mapped wire the
  record holds as a ghost keeps its route too. Tests: a wire on the same port number, one on a
  renumbered port and a subscription keep their route; a wire of a port with no match loses it; undo
  and redo give each view back.
- [ ] **2.9** `graph_intent/mod.rs:814`, `step/set_node.rs:184`: Replace closes a pinned inspector, as the
  removal prunes the views while the node is absent. One step swaps the node and prunes after. Test: the
  tab stands through the replace, its undo and its redo.
- [ ] **2.10** `step/set_interface.rs:96`: an update counts as kept the ghosts of the compound's own graph,
  which the next step replaces. Under `RefusedFate::Ghost` that graph is left out. Test: give the old
  definition of `an_update_takes_the_librarys_definition` a wired input; the count stays 1.
- [ ] **2.11** `step/{set_input,set_subscription}.rs`: clearing a ghost on an undeclared port takes a row
  away and asks for no relayout. `ports` is true where a half is a ghost and the halves differ.
- [ ] **2.12** `step/set_node.rs:64,83`, `step/set_interface.rs:50`, `collapse/mod.rs:113`: "each wire of this
  wiring" is written four times. `WireKey::of_wiring` and `of_ghosts`.
- [ ] **2.13** `compound_intent/mod.rs:170,311`, `graph_intent/mod.rs:780,786,853`: "apply unless a no-op,
  then push" and "an unwired input takes its default" are written three and two times.
  `UndoStep::land`; one function in `unwired.rs`.
- [ ] **2.14** `graph_intent/mod.rs:380`, `gui/command/mod.rs:619`: which boundary nodes stay is written in
  the gate and in the menu. One `keeps_boundary` in `core/edit`, read by both.
- [ ] **2.15** `graph_intent/mod.rs:565`: `into_step` holds an `unreachable!` for `ReplaceNode`. The lowering
  pushes its own steps, so it is an arm like the rest.
- [ ] **2.16** `port_edit.rs:189`: `apply` answers the old interface when its result is invalid, which only
  a bug of ours makes. It panics.
- [ ] **2.17** `undo_history/mod.rs`: one flat buffer with a moving head saves no allocation, as each entry
  is encoded apart, and holds 1 MiB: three picks of 2,000 files evict all before them.
  `VecDeque<Vec<u8>>` under 16 MiB.
- [ ] **2.18** `graph_intent/tests.rs:1251,1291,1360,1510`: three tests repeat
  `every_edit_undoes_and_redoes_the_whole_document`. Move their four own values into `graph_rows`, keep the
  no-op asserts, delete the rest; about 160 lines go.

## Batch 3: how a session and a document end

Files: `app/`, `core/io/document/file_job.rs`, `core/io/recovery/`.

- [ ] **3.1** `app/mod.rs:424`: with the prompt off, the window's X removes the recovery copy and the same
  frame writes it again, so the next launch offers work the person gave up. `answer_close` prompts or
  calls `quit`, and `quit` calls `end_recovery`, which takes the `Recovery`. Test: dirty, a frame, 31 s
  on, `answer_close`, a frame, drop: no copy.
- [ ] **3.2** `app/discard_dialog.rs:31`: the close is vetoed where the dialog records, so a conflict raised
  in that frame lets the window close on unsaved work. `read_input` calls `keep_open` on
  `CloseAnswer::Keep`.
- [ ] **3.3** `app/mod.rs:798`: Save As while a pack runs leaves the new document's inputs in the old
  document's folder. A save that moves the path cancels the pack and says so. Test: extend
  `pack_resources_points_the_paths_at_the_copies_as_one_edit`.
- [ ] **3.4** `app/mod.rs:459`: "Don't ask again", then a cancelled file picker, turns the guard off with the
  edits still open. `perform` answers `Transition`; the preference goes off on `Done` alone.
- [ ] **3.5** `app/document_dialog.rs:21`: any other dialog replaces the question about a crashed session.
  `App::recover`; it shows while no document dialog is up.
- [ ] **3.6** `app/mod.rs:501,811`: Overwrite after a save that a quit or an open waits on drops the
  quit or the open. `apply_discard_outcome` puts it in the conflict its save raised, as
  `ConflictPrompt::then`; once Overwrite or Save As leaves the document clean it is performed, and a
  ticked "Don't ask again" taken. A failed or cancelled save drops it. Test: extend
  `app/tests.rs:150`'s conflict row by each of the three answers.
- [ ] **3.7** `file_job.rs` `poll`: a cancelled pack leaves "wait for it to end" on the status bar.
  `JobResult::Cancelled` clears the family.
- [ ] **3.8** `app/*_dialog.rs`, `app/mod.rs:474`: five arms each put the dialog back, ids come in three
  schemes, two files hold one list height. `DialogStep`, `DialogAnswer`, `DialogButton`, `scroll_list`.
  After 3.1 to 3.6.
- [ ] **3.9** `app/mod.rs:1065,1149,1183`, `app/session/{internals,bench}.rs`: "the first pass reads input"
  is written three times, two of them in the harness and the bench. `Session::open_pass`.
- [ ] **3.10** `app/mod.rs`, `App::new`: 28 lines word a preferences failure. `OpenFailure::report`.
  `EditCommand` has one variant: `AppCommand::PickPath`.
- [ ] **3.11** Tests: the Save answer whose save lands; Overwrite, Save As and Cancel by the dialog's own
  buttons; Later, and the copy offered again; a restored document that still refuses to write over a newer
  file; a failed recovery write that keeps the restored copy; an unusable recovery folder.
- [ ] **3.12** `app/tests.rs:1477`, `core/io/recovery/tests.rs:17`: the first sleeps through a disk write and
  passes if it never lands, the second spins with no bound. `recovery::internals::finish_write` joins it.
- [ ] **3.13** `app/tests.rs`, dialog tests, `driver/tests.rs:1598`: one table for Return and Esc over
  `DocumentDialog::record`; the prompt over an open menu tested once, in the app, with its Cancel click.
- [ ] **3.14** The window's X has no test, as nothing outside palantir can press it. palantir's
  `Harness::request_close`; then three rows: dirty, the prompt up and no `WindowCommand::Close`; dirty,
  then Cancel, still open; clean with a recovery copy, closed and no copy left.

## Batch 4: numbers at the tool's border

Files: `crates/darkroom-app/src/{cli.rs,mcp/params.rs,mcp/tool.rs}`, `driver/{shot,locator,error}.rs`.

- [ ] **4.1 [ran]** `params.rs:135,168,173,175,230`, `shot.rs:80`: `1e39` reads as infinity. In a shot's world
  region it ends the session, beside a window the window; in a scroll it answers success and does nothing.
  `Finite` for the five fields.
- [ ] **4.2** `shot.rs` `Region::rect`, `locator.rs` `EditorTarget::World`: a finite world point can still
  overflow under the camera. `EmptyRegion` and `LocateMiss::OffScreen`. Test:
  `Rect::new(3e38, 0.0, 3e38, 10.0)`.
- [ ] **4.3 [ran]** `cli.rs:298`: `--scale 1e6` starts and panics at the first shot. A ceiling, as `--size`
  has: 8, at which a 1 x 1 window still answers a shot.
- [ ] **4.4 [ran]** `params.rs:88`: `max_side: 0` is refused after the whole batch played.
  `Option<NonZeroU32>`.
- [ ] **4.5** `driver/error.rs`: `BadChord` and `BadPinch` are made in `params.rs` alone. `ParamError` there.

## Batch 5: paths, archives and the load

Files: `core/document/`, `core/edit/bring_in.rs`, `core/io/document/`, `core/io/export.rs`,
`core/open_document/`, `app/export_dialog.rs`, `crates/scenarium/src/graph/`, `crates/common`. After 5a.

### 5a: moves, no change in behavior

- [ ] `core/edit/free_name.rs` → `core/document/free_name.rs` (3 importers).
- [ ] `core/io/recovery/` → `core/recovery/`.
- [ ] `core/document/pane_kind.rs` → `gui/command/pane_kind.rs`;
  `gui/frame/clip_commands.rs` → `gui/command/clip_commands.rs`.
- [ ] `core/document/load_report.rs` splits into `core/document/reconciled.rs` and
  `core/open_document/load_report.rs`; `Document::reconcile` returns `Reconciled`, `load` and `restored`
  build the `LoadReport` whole, `publish::log_repairs` takes `&Reconciled`.
- [ ] `ModuleOrder` in `common` takes `within: &'static str`, empty at the crate root; a second test holds
  `core`'s order. Its `preview_func` and `worker_outbox` rows come with batch 9, under today's names
  until then.

### 5b

- [ ] **5.1** `core/document/mod.rs:752,764`, `core/io/export.rs:50,133`: a path default of an interface
  input is saved absolute, not bundled, and leaks into an export that says "It holds no path". Both walks
  visit the defaults, with `PathHolder`; the export lists and strips them; `ForeignPath` and
  `DocumentValidationError::RelativePath` name the holder. Tests: a default inside the folder reads
  relative in the file and moves with it; an export lists and strips it.
- [ ] **5.2** `resources/pack/mod.rs`: a pack skips the defaults. `repointed` returns `Repointed`, one whole
  interface a compound, which `land_job` raises as `SetInterface`.
- [ ] **5.3** `export.rs:74`, `bring_in.rs:237`, `pack/mod.rs:159`: three functions decide whether an input
  writes, and two miss an instance's. An export so offers to bundle an output, and a folder it cannot read
  fails the whole export. `PathUse` for the three; one path used both ways counts as read.
- [ ] **5.4** `resource_name.rs:21,80`: a capture named by its time does not unpack on Windows, one with a
  backslash nowhere. `new` writes a portable name and `checked` holds the same rule as text. Test:
  `M31_22:30.fits` → `M31_22_30.fits`, `a\b.fits` → `a_b.fits`, `CON.fits` → `_CON.fits`.
- [ ] **5.5** `resources/mod.rs:60,118`: entries of 4 GiB each have no total, so a 100 MB archive can fill the
  disk, from a library folder with no click. The sizes of what is not unpacked yet are summed against
  `free_space` before the first write: `RefusedEntry::NoSpace`.
- [ ] **5.6** `document_format.rs:119`: the check for several `document.ron` entries cannot see them.
  `has_duplicate_names` → `DuplicateEntries`; a missing one is `NoDocumentEntry`.
- [ ] **5.7** `core/document/layout_file.rs`: a layout palantir refuses closes the whole document.
  `ReadDocument` takes the place of `Document`'s `Deserialize`, in `FileOwned` and `RecoveryFile`; a
  refused layout is the default one there, and `ReadDocument::reconcile` reports it as
  `DocumentRepair::LayoutReset`, which leaves the document dirty as each repair does. The report line
  gives palantir's reason. Text that is no layout at all still fails the decode. Tests: a split ratio
  out of bounds opens the graph on one pane with that one repair; a round trip holds each field of `Document`.
- [ ] **5.8** `core/document/load_report.rs:210` and two test names: the load says "in a row" of nodes it
  stacks at the origin. The text says so.
- [ ] **5.9** `core/open_document/mod.rs:9`: the doc says a load drops refused wiring, which is kept as
  ghosts. `core/document/mod.rs:15` says only a load makes a ghost; Replace, Update and a copy do too.
- [ ] **5.10** `the_status_line_names_each_kind` never sets `refused_entries`; `core/document/tests.rs` cites
  an entry of `ISSUES.md` that is gone.

## Batch 6: the active graph and the panes

Files: `core/document/mod.rs`, `core/open_document/mod.rs`, `app/mod.rs`, `graph_ui/mod.rs`,
`graph_ui/gesture/pan_zoom/`, the readers of `.active`.

- [ ] **6.1** `open_document/mod.rs:242,275,285`: a finished pack makes a graph with no tab the active one, so
  the graph chords stop and the status bar and inspector read another graph. `commit` takes an
  `EditSource` and `apply_edits`, which only renames it, goes; `follow_library` drops its workaround. Test:
  pack a path in an untabbed compound; `active()` is Main and Select All is available.
- [ ] **6.2** `core/document/mod.rs` `apply_view`: closing the active compound's tab leaves it active.
  `settle_active` ends `apply_view`, `prune_views` and `reconcile`; `active` goes private; `validate` asks
  for an open tab; `remove_compound` loses its reset. Tests: tabs Main, Compound, Preferences; a
  layout reset under an active compound leaves Main active.
- [ ] **6.3** `core/document/mod.rs` `enter`: the compound mark pressed in the Inspector opens the graph in the
  sidebar. A tab already open is shown; else it opens in the focused group if that holds a graph's tab,
  else in the main graph's.
- [ ] **6.4** `graph_ui/mod.rs:221`, `pan_zoom/mod.rs:62`: "Show <node>" loses its framing for a pane not on
  screen, as the ask is taken before the pane is measured. It stays until the canvas has a size and no node
  is unmeasured; `Framing::intent` takes the size. Test: extend
  `the_run_lines_link_enters_the_compound_of_its_cause` to the camera.

## Batch 7: the status bar

Files: `core/status_log/`, `app/mod.rs`, `gui/state/run_state/`, `gui/main_window/status_bar/`.

- [ ] **7.1** `status_log/mod.rs`, `app/mod.rs:870,1004`: the rescan after a refused publish clears its
  message, so the publish seems to do nothing. `LibraryScan` and `Publish`.
- [ ] **7.2** `status_log/mod.rs` `slot`: a failed run and its repair erase "save failed". `standing`, one a
  family. Test: `error(Document)`, `error(Run)`, `succeeded(Run)`: the save line is back.
- [ ] **7.3** `run_state/mod.rs:342`: a cache failure goes with the next good run. `StatusFamily::Cache`,
  cleared by the next Clear cache or Save to disk and by a new document.
- [ ] **7.4** `status_bar/mod.rs:78`: "2 nodes · 3 selected", as one count leaves out ghosts and the other
  takes ties. Both count placed nodes, ghosts among them.
- [ ] **7.5** Tests: an export, plain and bundled; a publish over a changed file; a paste whose func is
  missing, each to its status line.

## Batch 8: the shared library

Files: `core/document/sync_state.rs`, `core/shared_library/`, `core/edit/{bring_in.rs,compound_intent/}`,
`app/mod.rs`, `graph_ui/pane_header/`, `sample/sample.darkroom`. After 1.8 and 7.1.

### 8a: moves, no change in behavior

- [ ] `graph_ui/pane_header.rs` → `pane_header/{mod,crumbs,library_actions,tests}.rs`.

### 8b

- [ ] **8.1** `sync_state.rs` `SyncState::of`: the open issue of `docs/ISSUES.md`. A follower whose placed
  compound has no share of its own reads changed here and stops following, with no word.
  `DefinitionDigest::own` holds each definition below. A copy is changed here when its `whole` moved and
  some definition under it, not level with the library's, has an own digest that no share under it
  recorded; changed there by the same rule on the library's side. The two digests lose `Copy`; the sample
  is saved again in the editor; the issue goes. Tests: the issue's case, and the same with the inner
  under another id.
- [ ] **8.2** `publish.rs:86`: the question names a nested compound nobody changed in that file.
  `overwritten` reads the published compound's own share: `synced.library.own.get(&placed)`. After 8.1.
- [ ] **8.3 [ran]** `app/mod.rs` `publish`: publishing Outer records a share on Inner, which another file
  lists, so the author's change to Inner reads "update available" and Update reverts it.
  `is_shared_through` keeps what the written file lists or nobody does. Test: two files; Inner stays
  `ChangedHere`.
- [ ] **8.4** `shared_library/mod.rs:205`, `pane_header`, `app/mod.rs` `publish`: a library file open in the
  editor is compared with itself: "changed in the library" on each edit, and a Publish that makes the next
  save conflict. `Listing::OpenFile`: `LibraryFile::canonical`, taken at the scan, against
  `OpenFile::canonical`, taken at the open, the save and the restore; a path that does not resolve
  stands as it is.
- [ ] **8.5** `shared_library/mod.rs:171`: publishing a compound two equal files hold leaves the library
  listing none, and followers stop in silence. `LibraryEntry::files`, `PublishError::HeldTwice`,
  `Listing::Several`.
- [ ] **8.6** `compound_intent/mod.rs:225`: each update of a follower leaves the last inner copy unused.
  Its last steps take out, those placed first last, each compound the old definition placed, however
  deep, that no node places now, whose own digest is the one the old share's `local.own` holds, that
  is not shared, following or locked, and that no tab shows. Tests: two library changes of the inner
  leave one inner copy; an edited one stays, as does one the main graph places; one undo brings all
  back.
- [ ] **8.7** `scanner.rs`, `app/mod.rs:1250`: a driver settles before a scan lands. `is_scanning` joins
  `is_busy`, and `rescan` wakes. The header shows no standing while the rescan of its own publish runs.
- [ ] **8.8** `scanner.rs:113`: a panic of the scan reads as an empty library. It panics here, as
  `Recovery::land` does.
- [ ] **8.9** `pane_header.rs:137,363`: the publish question lives in a cache and panics unless `sync` ran
  first. `LibraryActions` with `ReadAt`; `Crumb` and its kin narrow to the folder.
- [ ] **8.10 [unsettled]** `resources/mod.rs` `unpack_entry`: on Windows a scan that stages a bad entry below
  the watched folder may ask for the next scan, without end. First a test on the Windows lane: does a
  `WatchDepth::Folder` watch hear a file made in a subfolder? If so, a scan does not stage again an entry
  refused under the same file stamp.
- [ ] **8.11** `shared_library/tests.rs:180,251,584,846`: two tests build an `Update` by hand past
  `SharedLibrary::update`, and one func is built twice.

## Batch 9: the worker's word

Files: `core/{worker_bridge,preview_sink,runtime_host,runtime_library}`, `gui/state/run_state/`,
`driver/{mod,backend}.rs`, `crates/scenarium/src/{worker,exec}`. After 7.3.

### 9a: moves, no change in behavior

- [ ] `core/preview_sink/` → `core/preview_func/`; `core/worker_bridge/report_mailbox.rs` →
  `core/worker_outbox/mod.rs`. The types keep their names until 9.2.

### 9b

- [ ] **9.1** `worker_bridge/mod.rs:111`, `run_state/mod.rs:327`, `scenarium/src/worker/worker_task/mod.rs:199`:
  after Clear cache the status bar keeps the size from before it, until the next run. The worker measures
  after it evicts and posts `Evicted`; `clear_cache_projections` becomes `apply_eviction`; `evict_cache`
  returns `Result<(), NoCompiledWork>`; `consumer_cone` goes. Test: run, evict, sync: both figures are 0.
- [ ] **9.2** `preview_sink/mod.rs`, `run_state/mod.rs:527`: a value of the closed document can show in one
  opened after it from the same file. `WorkerOutbox`. What lands before the `Cleared` goes with it, as
  now. Test: `publish`, `Cleared`, `Installed`, drain: nothing published.
- [ ] **9.3** `worker_bridge/mod.rs:89`: a run goes out as two or three posts, so with the event loop on it can
  rebuild the loop twice and end two runs. `run(compiled, unshown, RunAsk)`, one post.
- [ ] **9.4** `runtime_host/mod.rs:379`: Run on an empty document raises `runs_asked` for a run the worker never
  makes, and `wait_run` waits its whole time. `send_run` counts a program that holds a node. Test: it
  answers `NoRun`.
- [ ] **9.5** `runtime_host/mod.rs:138`: opening a project creates its cache folder though nothing runs.
  `compile` compiles; `send_run`, the evict and the flush prepare the root.
- [ ] **9.6** `runtime_host/mod.rs:238`: in On Change each edit compiles the document though it holds no
  preview: 1.0 ms at 1,000 nodes **[ran]**. `has_live_preview` first.
- [ ] **9.7** `scenarium/src/worker/worker_task/mod.rs:117`: where a panic unwinds, a node that panics leaves a
  run that never ends. `WorkerTask::drop` posts `Ended`, and `drain` panics on it; the converter's thread
  holds a guard that wakes. Test: `wait_run` fails at once with the node's message.
- [ ] **9.8** `driver/mod.rs:339`: beside a window `wait_run` can return before the previews landed. It settles
  after it saw the end; `wake_pending` goes.
- [ ] **9.9** `runtime_host/tests.rs:277`: the flush a first save owes is claimed and not checked. Run on a host
  with no path, give it one, expect the blob.
- [ ] **9.10** `worker_bridge/tests.rs:56,79,183`, `runtime_host/tests.rs:246`: tests spin on `yield_now`. One
  wake over a channel and one `reports_until`; the "held, then after" graph once.
- [ ] **9.11** `driver/mod.rs` `wait_run`: during a long pack it passes its timeout and does not see that its
  caller left. palantir's `AgentWindow::settle_within`, called for `GIVE_UP_POLL` at most, `StillBusy`
  read as not settled yet.

## Batch 10: node cards, previews and the viewer

Files: `gui/format/`, `graph_ui/node_ui/`, `gui/graph_ctx/`, `gui/pane/{inspector.rs,image_viewer/}`,
`gui/state/preview_store/`, `gui/theme/tint_scale.rs`, `gui/command/mod.rs`.

- [ ] **10.1** `format/shown_value.rs:16`, `const_editor/mod.rs:319`: 0.0004 reads 0.000, and a scrub or an
  arrow stores 0. `float_decimals` of the document's value; the scrub's speed has 1 % of a finite span as
  its floor, else the value's last decimal. Test: 0 → 3, 0.15 → 3, 0.005 → 3, 0.0015 → 4, 0.0004 → 4; a
  scrub out and back makes no edit.
- [ ] **10.2** `port_row/mod.rs:812`, `inspector.rs:505`, `const_editor/mod.rs:107`: a kept constant is written
  by a second formatter (`kept 0.30000001192092896`), while most arms of `ShownValue` run in tests alone.
  `ShownValue(&ConstValue)`, by the value's kind, for the three; an empty path reads `UNSET`.
- [ ] **10.3** `node_ui/mod.rs:196`: a preview never says it was skipped or failed, nor counts its ghosts.
  Every node has the footer; a preview's ends in its image facts.
- [ ] **10.4** `header/mod.rs:229`, `port_row/mod.rs:312,333,472,749`: in a read-only compound the title, menus
  and clears offer edits the gate refuses. `NodeCtx::read_only`; Run, Inspect and Clear cache stay.
- [ ] **10.5** `image_viewer/toolbar.rs:73`: the viewer's Display chip does the same.
  `PreviewDisplay::read_only`.
- [ ] **10.6** `port_row/mod.rs:823`, `inspector.rs:198,218`: a save path reads `Image · save path (png)` on the
  card and `Image` in the inspector. `TypeLabel` in `format/`, for both.
- [ ] **10.7** `header/mod.rs:84`, `port_row/mod.rs:809`: one ghost strength, two constants. `TintScale::ghost`.
- [ ] **10.8** `image_viewer/mod.rs:647`: on an image over the texture limit every zoom figure is of the
  texture. `logical_size` from `native_size`. Test: texels 100 x 50 of 200 x 100 draw 200 x 100 at 1.
- [ ] **10.9** `image_viewer/mod.rs:526`: a second drag button makes the image jump. `PanDrag`.
- [ ] **10.10** `preview_store/mod.rs:296,337`: ten previews viewed in turn hold 960 MB at 24 MP. `reconcile`
  notes each image `Document::viewed` names as last viewed now, then returns the full textures least
  recently viewed to `Unasked` until they hold `FULL_BYTES_MAX`, those on screen aside, an upload
  counted as its whole. The viewer's doc says so. Tests, with a bound of two images: of A, B, C viewed
  in turn A goes, of A, B, A, C it is B; three on screen all stay.
- [ ] **10.11** `preview_store/{mod.rs:317,job_queue.rs:51}`: conversions no one will show still run and hold
  their sources. `send` replaces a waiting job of the same node and kind; `Jobs::retain` on `remove`,
  `clear` and `reconcile`.
- [ ] **10.12** `preview_store/error.rs:26`: an `Arc` lets one draw clone an error it can borrow.
- [ ] **10.13** `format/percent.rs:28`: 9.96 % prints `10.0%`. The decimals follow the printed value.
- [ ] **10.14** `command/mod.rs`, `ExportCompound`: offered while a job runs, then refused. It asks
  `ctx.job().is_none()`, as Pack Resources does.
- [ ] **10.15** `graph_ctx/mod.rs:8`: the doc promises O(1); the ghost accessors scan. It says so.
- [ ] **10.16** `image_viewer/{mod.rs:119,toolbar.rs:43,105}`: a comment over the wrong arm, two adjacent `impl`
  blocks, a doc that names two of four users.
- [ ] **10.17** `image_viewer/tests.rs`: one `ViewerFixture` for six literals; tests of Fit, 100 %, the pin,
  backdrop and sampling; in the interface card a rename, a move, a retype and a default.
- [ ] **10.18 [ran]** `preview_store/mod.rs:522`: `load_image` holds the frame that lands a full raster, 12.6 ms
  at 24 MP and 32 ms at 61 MP on a laptop GPU, once a run with a viewer open. palantir's
  `Ui::stream_image`; `FullImage::Uploading`, over which the thumbnail stands, becomes `Resident` once
  the handle is. Test: a raster of three bands is resident on the third frame, and after a device
  loss in the second still becomes so.

## Batch 11: preferences

Files: `gui/pane/preferences.rs`, `core/io/preferences/`, `app/mod.rs`.

- [ ] **11.1** `preferences.rs:156`: each step of a drag on the memory field is a durable write on the frame,
  30 from 2 to 32 GiB. `edited.committed`.
- [ ] **11.2** `preferences.rs:45`: the form does not scroll, so a short pane hides its last sections.
  `Scroll::vertical()`, as the inspector.
- [ ] **11.3** `preferences.rs:251`: picking a file that came back keeps "File not found". Browse clears
  `checked`.
- [ ] **11.4** `core/io/preferences/mod.rs:260`, `preferences_store.rs`: the last of two editors to quit
  writes back all the other changed. `PreferencesStore::save(base, session)`: take `<file>.lock`, as the
  file itself is replaced by each write; read the file; write `merged`; `base` is `App`'s
  `saved_preferences`. A field takes the session's value where it differs from `base`, else the
  file's; the window is the session's; the recent documents are the session's, then those of the file
  that neither the session nor `base` lists, to the cap. A missing file takes the session whole. One
  that does not read or parse, as a person edits it, is left alone: `PreferencesSaveError::Reread`. A
  lock held for 200 ms gives `Locked`, so a stopped process cannot hold a frame. `merged`
  destructures, so a new field has to choose. Tests: B sets the library folder, A only moves its
  window: the file holds both; both set one field: the later save stands; a document A forgot stays
  forgotten and one B opened stays listed; a file that does not parse keeps its bytes.

## Batch 12: the canvas

Files: `graph_ui/{mod.rs,wid.rs,pane_header/,scene/,draw/,gesture/,node_ui/mod.rs}`. After 8a.

- [ ] **12.1** `scene/tie_layout/mod.rs:260`: parallel wires through three or more ties cross in most layouts,
  as each band reads the last pass of its neighbors. Pass 0 orders by the middle of the wire's ends; the
  rest write in place, forward then back. `next_slots` goes. Test: two level wires, and a fan-out, through
  three ties, in both key orders.
- [ ] **12.2** `tie_layout/mod.rs:245`, `gesture/tie_ui/tie_line.rs:81`: a tie over wires that run opposite ways
  turns up to 90° from its preview. `strand_dir` for both: the sum of `(x² - y², 2xy)` over the unit
  runs, its angle halved. Test: chords (200, 0) and (-200, 10) give the axis of (200, 0) and
  (200, -10); two at right angles give `None`; no order of the runs changes the answer.
- [ ] **12.3** `gesture/tie_ui/tie_widget.rs:174`: a tie line forgets a tie that scrolled out of view.
  `cross_band` before the cull.
- [ ] **12.4** `pane_header.rs:535`, `gesture/pan_zoom/camera_gesture/`: Esc on a held zoom drag clears the
  selection and the zoom goes on; a scroll in the drag is lost. `CameraGesture` holds the scrub. Test:
  drag the zoom, Esc: zoom 1, the selection stands.
- [ ] **12.5** `draw/wire/mod.rs:248`: the hover of 1,998 wires is looked up for the few in view. As a closure
  after the cull it takes 7 % off a cached large-graph frame and 6 % off a pan **[ran]**.
- [ ] **12.6** `node_ui/mod.rs:85`, `scene/canvas_geometry/mod.rs:128`, `gesture/wire_ui/mod.rs:145`: each node
  is resolved before the cull drops it, 0.04 ms a frame by `docs/PERF.md`. Test the cull on the placement
  first; `node_world_rect` takes an id and a position.
- [ ] **12.7** `scene/cull_region/mod.rs:11`: the margin is 16 where a resting shadow reaches 33 below a node.
  `keeps_node` takes its own, `offset.y + 3 * blur` of the theme.
- [ ] **12.8** `wid.rs:110,118`: two ids lack `darkroom.<area>.<name>`. `of_trigger`, beside `of_port`.

## Batch 13: the driver and the MCP server

Files: `driver/`, `crates/darkroom-app/src/mcp/`, `crates/darkroom-app/Cargo.toml`, `packaging/`. After 4 and 9.

- [ ] **13.1** `mcp/tool.rs:154`, `driver/mod.rs` `act`: a cancelled act plays on, clicking and saving in the
  person's file, and holds the process after the client left. `given_up` before each action;
  `DRAG_STEPS_MAX`, as one drag may ask for 4 billion frames.
- [ ] **13.2** `mcp/mod.rs:65,87`, `connection.rs:99`, `session_thread.rs`: beside a window the last answer
  races the exit; headless the writer's join has no bound; `Arc<SessionThread>` is shared to post one task.
  `ServerEnd::WindowClosed`, `served`, a wait of at most 1 s; `close` on `Tasks`.
- [ ] **13.3** `driver/locator.rs` `find_all`: a port cannot be named while a ghost of that title exists. Keep
  the first miss and answer it only when nothing matched.
- [ ] **13.4** `driver/locator.rs` `find_port`: of two ports of one name the first is taken in silence.
  `find_ports`: `Ambiguous`, and `nth` picks.
- [ ] **13.5** `driver/shot.rs` `legend`: a shot of two graphs lists one. Each graph with a pane, and
  `LegendNode::graph`.
- [ ] **13.6** `driver/state.rs`, `locator.rs`: an event wire is invisible and its ends have no name.
  `event_wires`, `events`, `disabled`, `Side::{Event, Trigger}`.
- [ ] **13.7** `driver/{offscreen,window_backend,backend}.rs`: six verbs are written twice and have drifted: an
  offscreen open can settle on a frame that never showed the document, and a call after a quit answers
  differently. One body a verb over `AgentWindow`, `query` for both.
- [ ] **13.8** `driver/mod.rs` `ProjectFiles::of`: a project copy fails on a socket, as git's fsmonitor makes,
  and hangs on a pipe. Files, folders; the rest is stepped over.
- [ ] **13.9** `driver/mod.rs` `act`: an answer queued for a window that hangs can answer the person's own
  dialog later. When the drop's query fails, `run_on_main` drops it.
- [ ] **13.10** `driver/mod.rs` `shot`: shots pile up in RAM on some systems. The last 64 stay, and the
  tool's text says so.
- [ ] **13.11** `mcp/protocol.rs:386,273`: a refusal with no id writes `"id": null`, which both schemas leave
  out; the newer asks for `serverInfo` in each result's `_meta`.
- [ ] **13.12** `mcp/params.rs:22`, `tool.rs:116`: the defaults are written twice, once for the agent alone.
  Format them.
- [ ] **13.13** `Cargo.toml:7`: `[package.metadata.bundle]` feeds a tool nothing runs and disagrees with
  `Info.plist`. Delete it; its note on the icons goes to `packaging/macos/bundle.sh`.
- [ ] **13.14** `packaging/{macos,linux}/install.sh`: a relative `DARKROOM_BIN` installs a dead link. Resolve it
  before the `cd`; refuse one that does not run.
- [ ] **13.15** `driver/tests.rs`: one opening 18 times: `opened`, `header`, `port`. The `SessionConfig` of
  `mcp/tests.rs` once.

## Batch 14: opening an archive off the frame

Files: `core/io/document/{mod,file_job}.rs`, `core/io/document/resources/`, `core/open_document/`,
`app/mod.rs`, `driver/`. After 3 and 5.

- [ ] **14.1** `core/io/document/mod.rs:97`: a load decodes and unpacks in one call. `decode`,
  `Decoded::needs_unpack` and `Decoded::into_loaded`, with `load` as the three in a row; the unpack
  reports each entry to its `JobProgress` and stops on its cancel between two entries and inside one,
  leaving no staged file. An entry already unpacked stays, as the next open takes it.
- [ ] **14.2** `app/mod.rs:737`: the first open of a `.darkroomz` unpacks every file inside one frame, with no
  progress and no cancel. `load_document` decodes, and where `needs_unpack` starts `JobKind::Open`,
  refused with a word while another job runs. `land_job` makes the document of it by
  `OpenDocument::from_loaded` against the library as it then is, and asks the guard again with
  `PendingTransition::Adopt`, which costs that type its `Clone` and `Eq`. Tests: the old document
  stands, and takes an edit, until the job lands; that edit raises the prompt; a cancel leaves the old
  document and no staged file; a second open starts no job.
- [ ] **14.3** `file_job.rs` `cancel_pack`: `cancel(kind)`, as the status bar's cancel and a replaced
  document stop a pack or an open, and a Save As the pack alone. Quitting cancels an open too.
- [ ] **14.4** `core/open_document/mod.rs` `open_at_launch`: a launch on an archive to unpack opens the
  empty document and starts the job. The driver's open stays one call on the frame: its caller waits,
  and is owed whether the project opened.

## Batch 15: scenarium

- [ ] **15.1 [ran]** `crates/scenarium/src/graph/wiring.rs:138`, `ghost_wiring.rs:258`: each node deleted
  rebuilds the whole wiring. Delete all at 1,000 nodes takes 119 ms and its redo 111; with
  `BTreeMap::extract_if` in `wiring.rs` alone 14 and 6.5. Both functions, no change in behavior.

## Batch 16: fixtures

- [ ] **16.1** About 40 sites spell out `document::save(.., SavedPaths::Relative, Replace::Any)`, a library file
  with one compound, or a share on both sides. In `core/document/internals.rs`: `save`, `library_file`,
  `Synced::level`, `add_instance`.
- [ ] **16.2** `app/tests.rs:1342,1385`: two loops record full frames until the scan lands. A settle, after 8.7.
- [ ] **16.3** `assert_close` in two wire test files; `revert` and `undo_all` in two edit test files; six empty
  documents and five `LaunchInputs` in `app/tests.rs`. One of each.
