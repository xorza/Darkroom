# Review: darkroom

Scope: `crates/darkroom` and its caller `crates/darkroom-app`, with the parts of `scenarium` and
`lens` their findings rest on. Paths are under `crates/darkroom/src/` unless they name a crate. The
defects were found by reading. None was reproduced, so each bug in the plan starts with its failing
test.

# 1. Proposal

The layers hold: `platform`, `core`, `gui` and `driver` import one way, and no shared pointer hides an
owner. What costs is inside them. One fact has two owners, or one question is answered again further
from its home, and nearly every bug found is such a pair that drifted. Around these sit layers that
only forward: a queue that brings an act back to where it started, getters repeated on each context,
and nine kinds of undo step that write the same thing.

The proposal gives each fact one owner and each question one answer, and removes what then only
forwards. No new layer is added, and no saved document changes shape.

## Root causes

### One pointer's gesture is kept once per pane

Each `GraphUi` owns a `Gestures`, so the types let two panes hold the pointer. `MainWindow` forbids it
by asking every pane about the others and passing the answer down three levels. A viewer's pan gets
neither rule a canvas has: a viewer hidden in mid-pan keeps it, and Esc does not take it back.

```
before                                    after
MainWindow                                MainWindow
├─ GraphUi × n ── owns Gestures           ├─ owns Gestures            each drag names its graph
│    asked about the others each event    ├─ GraphUi × n              palette, framing
└─ ImageViewer × n ── owns its pan        └─ ImageViewer × n          framing, and the pan of it
     outside settle and cancel                 ended by settle, taken back by cancel
```

One value cannot be held twice, and a pane is handed its own drag alone. `PointerClaim` and the loops
over the canvases go. The crate already refused this shape one level down, for the controllers of one
canvas. A viewer keeps its pan, as all that reframes a viewer ends the pan there.

### Acts and outcomes leave their owner through the app's queue and come back

`Session` owns the undo history, the dialogs and the window, yet undo, a dialog's tick and a viewer's
full texture are queued for `App`, which calls straight back. Warnings about an edit go the same way.
Each replaces the one before it, so of several facts about one edit a person reads only the last.

```
before                                              after
Session → push_app(Undo) → App → Session::undo      Session::raise → Session::undo
Session → push_app(Warn) × 4 → App → StatusLog      EditReport::report(&mut StatusLog)   one note
viewer  → push_app(ConvertFull) → App → store       App::update → PreviewStore::convert_viewed
```

`AppCommand` is left with what needs `App`: jobs, the runtime, preferences, dialogs, recovery. The
Replace dialog still goes through it, as a palette two levels below the session asks for it.

### What an open waits for has two owners

While an archive unpacks, `FileJobs` holds the job and `Session::awaited` holds what the open was asked
with. Six sites keep the two in step, and an `expect` and an `unreachable!` stand where they could
differ. A crash's recovery has the same flaw: two fields of `App`, one of which cannot be without the
other.

```
before                                    after
FileJobs ── job, path                     FileJobs ── job ── OpenAsk
Session  ── Awaited::Unpack { remember }    poll → Opened { ask, loaded }
  joined at landing by expect             Session ── Awaited { waiting, content_revision }
```

The ask travels with the job and comes back with its result, so a cancel drops both.

### A published picture bypasses the worker's report stream

Reports leave the worker through its callback. Pictures leave through an `Arc<WorkerOutbox>` captured
by two node functions, so the function library cannot be built without the worker's outbox. The host
then works out again, from the document, which nodes publish and which are disabled. The compiler knows
better: a preview inside a disabled instance runs on every change.

```
before                                         after
RuntimeLibrary ── Arc<WorkerOutbox>            lambda → ctx.publish(value)
  lambda → outbox.publish                        → WorkerReport::Published → WorkerOutbox
worker → callback → outbox                     RuntimeLibrary ── no outbox
host: preview? disabled? ← Document            host: which publish, which are off ← CompiledGraph
```

There is one door out, which the engine's progress steps already take. `Program`, which carried the taps
beside the program that holds them, goes.

### What of a compound travels is decided by each route

Clip, library, publish, export and Make Unique each rebuild by hand what goes along with a compound.
Export forgot the author's lock and the names of types this build lacks.

```
before                                    after
clip    ─┐                                clip    ─┐
library ─┤  each picks the view, the      library ─┤
publish ─┤  lock, the marks and the       publish ─┼─ Carried, CarriedSet   core/document
export  ─┤  type names                    export  ─┤
unique  ─┘                                unique  ─┘
```

`Carried` has the fields that travel and no others, and `CarriedSet` cannot be made without its
manifest.

### A question is answered again further from its home

| Question | Its home | Answered again in | What drifted |
|---|---|---|---|
| What is a node, a graph or a port called? | `Document::node_name`, `Graph::shown_*` | `driver/state.rs`, `dock_panes`, `NodeCtx::shown_*` | the driver says `main` for a pane named `Main`, and cannot name an unnamed ghost |
| Where is a picture's stretch kept? | `Document::preview_stretch` | the viewer's toolbar | a click cuts a wired Display and changes every instance |
| Which tab is in front? | `Workspace::shown_tabs` | `closable_tab`, `Session::fill_window` | Close Tab closes a tab nobody sees |
| What becomes of wiring a graph cannot hold? | `GraphIntent::KeepInput` | `Fragment`, by `SetInput` | a paste drops wires without a word |
| Is this view valid? | `GraphView::repair` | `GraphView::validate`, the edit gate | a place the editor accepts is reset by the next open |
| May this copy follow the library? | `SyncState` | `LibraryActions`, `App` | nothing yet |

Each gets one method at its home, and the second answer is deleted. For the view, "valid" is defined as
"repair finds nothing to do", so the two lists are one.

### Nine kinds of undo step write one thing

Every graph step says "this key held A and now holds B". Nine payload types, a trait and two sets of
matches spell it, and the rule "a route goes with its wire" has five homes. Four bools beside them
form one ladder, as each implies the next, and a second revision counter repeats what the definition
revision says.

```
before                                              after
UndoStep::Graph { graph, GraphStep }                UndoStep::Graph { graph, GraphPatch }
  GraphStep: 9 kinds, each `dyn Reversible`           one table per kind of key: key, from, to
StepFacts { saved, definition, program, node_set,   StepFacts { reach: Reach, touched }
            3 counts, touched }
GraphRevision per graph                             the definition revision
```

This is tldraw's history: an entry is a diff of records added, updated as `[from, to]` and removed, an
undo applies its reverse, and a gesture folds diffs by key
([`RecordsDiff`](https://github.com/tldraw/tldraw/blob/main/packages/store/src/lib/RecordsDiff.ts),
[`HistoryManager`](https://github.com/tldraw/tldraw/blob/main/packages/editor/src/lib/editor/managers/HistoryManager/HistoryManager.ts)).
`TiesDraft` already has this form for ties and routes.

### Contexts forward what they do not protect

`AppCtx` has a getter for each of seven fields, and `DocCtx` and `GraphCtx` repeat them. The
preferences reach a record by three ways, for a borrow problem that no longer exists. A menu row exists
that its own recorder refuses, as the recent files are out of its reach.

```
before                                    after
AppCtx   7 private fields, 7 getters      AppCtx   pub(crate) fields, `preferences` among them
DocCtx   7 forwards                       DocCtx   { app: AppCtx, open }
GraphCtx 7 forwards                       GraphCtx { app: AppCtx, open, its own four }
WindowParts, DockPanes, ViewerLook        ctx.app.preferences
  carry preferences by hand
```

The levels stay, as each adds facts. `Stage` and `CanvasCtx` already expose their fields.

### General parts name their users, and closed sets are spelled twice

| Part | Knows | Goes to |
|---|---|---|
| `widgets::Chip` | `Command` | `command_menu::chip`; the widget takes a `Shortcut` |
| `Theme` | how a node's card, a dialog's foot and the inspector are built | the one user of each |
| `core::io::preferences` | the run mode, the memory rule, each ML model by name | `runtime_host`; `lens::MlModel` |
| `graph_ctx::NodeShape` | what sizes a card | `graph_ui/scene`, its one reader |
| `PaneKind` and `TabRef` | the same panes, twice | one `PaneKind` beside `TabRef` |
| `PortRef` and `ExposedEnd` | a port of either side, twice | one enum `PortRef` in `core/document` |
| `PaletteEntry` and `PaletteRow` | the palette's sources, twice | one enum and one struct of texts |

Adding a pane kind takes twelve edits today, and the compiler misses three of them.

### A driven session's end depends on the tool that meets it

Any driver call can find that the editor quit, and only `act` turns that into the session's end. After
any other tool, a headless server lives on with its GPU device.

```
before                                    after
act   → DriverError::Quit → quit()        McpSession::run
other → DriverError::Quit → tool error      ├─ Call::run(&mut Driver)
                                            └─ Driver::has_quit() → end(Quit)
```

### The tests run a second copy of the editor's frame

`CanvasHarness` has its own copy of `Session::answer`, which differs from the real one in seven cases.
The session's harness and its bench are one struct written twice, and a helper of the edit tests hides
whether an edit was refused.

```
before                                    after
CanvasHarness ── its own answer, settle   CanvasHarness ── SessionHarness ─┐
SessionHarness ── its own frame           bench Editor ────────────────────┴─ Shell
bench Editor ── the same frame again        Session::take, then Session::drain
```

## Target

Only what crosses between parts is declared. The inside of a part is designed when its batch starts.

### Data structures

```rust
// gui/main_window/mod.rs: what one pointer and one key do across panes
pub(crate) struct MainWindow {
    gestures: Gestures,
    graph_panes: BTreeMap<GraphId, GraphUi>,
    image_viewers: HashMap<ViewTarget, ImageViewer>,
}
impl MainWindow {
    /// The pane to fill, of those on screen that fill: under `at`, else the focused, else the active
    /// graph's, else the first. `None` while one fills, which gives the window back.
    pub(crate) fn fill_target(window: &Window, document: &Document, at: Option<Vec2>) -> Option<TabRef>;
}

// gui/pane/graph_ui/gesture/gestures.rs: a step finds its drag by graph and grip, as the same
// grip exists on every canvas. The two can be on different canvases.
pub(crate) struct Gestures { held: Option<Held>, camera: CameraGesture }
pub(crate) struct Held { graph: GraphId, grip: Grip, last: Drag, camera: Viewport, gesture: HeldGesture }
// camera_gesture: HeldDrag { graph: GraphId, drag, left }; a scroll moves the anchor of its own graph's
impl Gestures {
    /// What a canvas draws and answers by: its own drag, never another's.
    pub(crate) fn held(&self, graph: GraphId) -> Option<&Held>;
    pub(crate) fn may_act(&self) -> bool;
    /// End each drag whose graph no pane shows, and step the rest where the canvas moved.
    pub(crate) fn settle(&mut self, window: &Window, ctx: DocCtx<'_>, out: &mut DocumentQueue);
    pub(crate) fn cancel(&mut self, ctx: DocCtx<'_>, out: &mut DocumentQueue) -> bool;
}

// gui/pane/image_viewer/mod.rs: the framing the pan began at, `None` being the fit, is what Esc restores
struct PanDrag { button: PointerButton, anchor: Vec2, began: Option<Viewport> }
impl ImageViewer {
    pub(crate) const fn let_go(&mut self);
    pub(crate) const fn take_back(&mut self) -> bool;
}
```

```rust
// gui/command/mod.rs: what a command asks of the session itself; replaces PaneAsk
pub(crate) enum SessionAsk { Canvas(CanvasAction), FillWindow, Undo, Redo }

// gui/stage.rs: lends the status log, so an outcome is said where it is known
pub(crate) struct Stage<'a, C> {
    pub(crate) ctx: C,
    pub(crate) window: &'a Window,
    pub(crate) out: &'a mut Requests,
    pub(crate) status: &'a mut StatusLog,
    pub(crate) commands: &'a mut Commands<UiAction>,
}

// gui/frame/requests/mod.rs
pub(crate) struct Requests {
    pub(crate) document: DocumentQueue,
    app: VecDeque<AppCommand>,
    /// An edit changed what a run reads; taken before each app command.
    program_changed: bool,
}

// core/open_document/edit_report.rs: `touched` other than Nothing means a step landed
pub(crate) struct EditReport {
    pub(crate) facts: StepFacts,
    pub(crate) losses: Losses,
    pub(crate) refused: Option<EditRefusal>,
}
impl EditReport { pub(crate) fn report(&self, status: &mut StatusLog); }   // one note for all of it

// core/open_document/mod.rs: undo and redo return this; `hidden` is a changed graph no tab shows
pub(crate) struct Replay { pub(crate) report: EditReport, pub(crate) hidden: Option<GraphId> }

// gui/state/preview_store/mod.rs
impl PreviewStore {
    /// Start the full texture of each image a viewer on screen shows and none was asked for.
    pub(crate) fn convert_viewed(&mut self, document: &Document);
}
```

```rust
// core/io/document/on_disk.rs: a file's path, stamp and form, which never travel apart
pub(crate) struct OnDisk { path: PathBuf, stamp: Option<FileStamp>, format: DocumentFormat }

// core/io/document/file_jobs.rs: carried with the job and never read by it past the path
pub(crate) struct OpenAsk {
    pub(crate) path: PathBuf,
    pub(crate) remember: Remember,
    pub(crate) content_revision: u64,
    pub(crate) dont_ask_again: bool,
}
// JobResult::Opened { ask: OpenAsk, loaded: Result<Box<LoadedFile>, DocumentLoadError> }

// gui/app/waiting.rs: a transition that waits for the export or for the open edit
pub(super) struct Awaited { pub(super) waiting: Waiting, pub(super) content_revision: u64 }

// gui/app/crash_recovery.rs: no question without the recovery that found the copy
pub(super) struct CrashRecovery { own: Recovery, prompt: Option<RecoverPrompt> }
```

```rust
// scenarium: the running node is stamped by the context, so no function can publish for another
impl CtxManager { pub fn publish(&self, value: DynamicValue); }
// WorkerReport::Published { program_id: ProgramId, value: DynamicValue }
// WorkerMessage::HoldValues { program_ids: Vec<ProgramId> }: nodes whose inputs the host keeps too, so
// the values that feed them are not dropped for memory. Replaces the last list; an id the program lacks
// is ignored.
impl CompiledGraph { pub fn nodes(&self) -> impl Iterator<Item = ProgramNode>; }
pub struct ProgramNode { pub id: ProgramId, pub func: FuncId, pub disabled: bool }

impl GraphSet {
    pub fn node_at(&self, id: ProgramId) -> Option<&Node>;
    /// Where the constant `input` reads is held, or would be where none is: itself, or its instance's
    /// input through `Inputs`. `None` where a node computes it. `constant_at` reads the value there.
    pub fn constant_home(&self, path: InstancePath, input: InputPort) -> Option<ConstHome>;
    pub fn placed_first(&self, roots: impl IntoIterator<Item = CompoundId>) -> Vec<CompoundId>;
}
pub struct ConstHome { pub path: InstancePath, pub input: InputPort }

// core/runtime_host/mod.rs: read off the installed or the compiled program where it is asked, and
// kept nowhere. A tap's node is `view_tap::tap` of its id, as today.
fn publishers(compiled: &CompiledGraph) -> impl Iterator<Item = ProgramNode>;
```

```rust
// core/document/carried.rs, from edit/bring_in.rs: what of a compound travels; every other mark
// stays behind
pub(crate) struct Carried { id: CompoundId, compound: Compound, view: GraphView, locked: bool }
impl Carried { pub(crate) fn into_parts(self) -> (Compound, CompoundSide); }

/// Each definition once, after those it places, with the names a reader needs.
pub(crate) struct CarriedSet { definitions: Vec<Carried>, manifest: Manifest }
impl CarriedSet {
    pub(crate) fn of(document: &Document, roots: impl IntoIterator<Item = CompoundId>, library: &Library) -> Self;
}

// the one answer to each question of the table above
impl Document {
    pub(crate) fn graph_name(&self, graph: GraphId) -> &str;
    pub(crate) fn validate(&self) -> Result<(), DocumentValidationError>;   // a repair finds nothing
}
impl Workspace { pub(crate) fn front_tab(&self) -> Option<TabRef>; }   // the filled tab, else the focused
impl SharedLibrary {
    pub(crate) fn follow(&self, document: &Document, id: CompoundId, open: Option<&Path>) -> Option<Plan>;
}
// core/edit/view_stretch.rs; `None` where the graph that holds it takes no edit
pub(crate) fn set(document: &Document, program_id: ProgramId, to: DisplayStretch) -> Option<DocumentRequest>;
```

```rust
// core/edit/step/graph_patch.rs: sorted by key, each key once, made by GraphDraft alone
pub(crate) struct GraphPatch {
    nodes: Vec<Swap<NodeId, Option<HeldNode>>>,          // without wiring
    inputs: Vec<Swap<InputPort, InputState>>,
    subscriptions: Vec<Swap<Subscription, SubscriptionState>>,
    placements: Vec<Swap<NodeId, Option<NodePlacement>>>,
    ties: Vec<Swap<TieId, Option<Tie>>>,
    routes: Vec<Swap<WireKey, Option<Route>>>,
    selected: Vec<Swap<ItemId, bool>>,
}
struct Swap<K, V> { key: K, value: Change<V> }
enum HeldNode { Node(Node), Ghost(GhostNode) }

// core/edit/step/graph_draft.rs: TiesDraft widened. Ending a wire ends its route here, and
// `finish` reads each `from` out of the document, so no caller can state a wrong one. SetInterface
// keeps the routes its edit ends as a patch of each view, in place of its SetTies.
pub(crate) struct GraphDraft<'a> { /* the graph, its view, the new value of each key */ }

// core/edit/step_facts.rs: each level holds those before it
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]   // a batch folds by `max`
pub(crate) enum Reach { #[default] Navigation, Layout, Definition, Program }
pub(crate) struct StepFacts { pub(crate) reach: Reach, pub(crate) touched: Touched }

// core/edit/landing.rs: what a commit tells the person, kept out of the history
pub(crate) struct Landing { pub(crate) steps: Vec<UndoStep>, pub(crate) losses: Losses }
pub(crate) struct Losses { dropped: usize, ghosted: usize, entered_ghosts: usize }
```

```rust
// gui/frame, gui/graph_ctx: plain bundles of shared borrows
pub(crate) struct AppCtx<'a> {
    pub(crate) theme: &'a Theme, pub(crate) library: &'a Library,
    pub(crate) worker_record: &'a WorkerRecord, pub(crate) previews: &'a PreviewStore,
    pub(crate) shared: &'a SharedLibrary, pub(crate) preferences: &'a Preferences,
    pub(crate) job: Option<JobStatus>,
}
pub(crate) struct DocCtx<'a> { pub(crate) app: AppCtx<'a>, pub(crate) open: &'a OpenDocument }
// GraphCtx gains `app` and `open` in place of its forwards; its own four fields stay private,
// as `of` resolves them together.

// core/document: closed sets, each once
pub(crate) enum PaneKind { Viewer, Inspector }          // tab_ref.rs, top to bottom
impl TabRef { pub(crate) const fn pane(self) -> Option<PaneKind>; }
pub(crate) enum PortRef { Input(InputPort), Output(OutputPort) }   // port_ref.rs

// lens: MlModelPaths keeps its serialized form
pub enum MlModel { Denoise, StarRemoval }
impl MlModelPaths {
    pub fn get(&self, model: MlModel) -> Option<&Path>;
    pub fn get_mut(&mut self, model: MlModel) -> &mut Option<PathBuf>;
}
```

```rust
// darkroom-app/src/mcp/tool.rs: one parsed call, which knows the driver and no session
pub(crate) enum Call { Act(ActParams), Open(OpenParams), Shot(ShotParams),
                       State(StateParams), Ui(UiParams), WaitRun(WaitRunParams) }
// darkroom: impl Driver { pub fn has_quit(&self) -> bool; }

// gui/app/session, under `internals`: the one frame tests and benches run
pub(crate) struct Shell { /* a Session and all its AppCtx and Stage borrow */ }
impl Session {
    fn take(&mut self, action: UiAction, stage: &mut Stage<'_, AppCtx<'_>>);          // queues
    pub(crate) fn answer(&mut self, action: UiAction, stage: &mut Stage<'_, AppCtx<'_>>); // take, drain
}
```

### Ownership graph

```
App                                                     main thread
├─ owns Session                                         replaced whole with the document
│  ├─ owns OpenDocument ── Document, UndoHistory ── UndoStep
│  ├─ owns MainWindow
│  │  ├─ owns Gestures                                  handles GraphId → graph_panes
│  │  ├─ owns BTreeMap<GraphId, GraphUi>
│  │  └─ owns HashMap<ViewTarget, ImageViewer> ── Option<PanDrag>
│  ├─ owns Option<DocumentDialog>
│  └─ owns Option<Awaited>
├─ owns FileJobs ── running job ── OpenAsk              channel ← job thread; shared Arc<JobProgress>
├─ owns RuntimeLibrary
├─ owns RuntimeHost
│  ├─ owns Compiler
│  ├─ owns WorkerRecord                                 shared Arc<CompiledGraph> ↔ worker
│  └─ owns WorkerBridge                                 shared Arc<WorkerOutbox> ↔ worker's callback
├─ owns PreviewStore                                    shared job queue ↔ preview thread
├─ owns LibraryScanner, Option<CrashRecovery>           channel ← their threads
├─ owns StatusLog, LivePreferences, Dialogs, Option<Sheet>, Themes
└─ owns Requests

palantir Window ── owns CanvasScenes                    written by a record, read by the next update
AppCtx ⊂ DocCtx ⊂ GraphCtx, Stage                       borrow App and Session for one action or pass

mcp-session thread
└─ owns McpSession ── Driver                            channel (bound 16) ← server
```

### Call graph

```
App::update
├─ RuntimeHost::sync(&mut StatusLog) -> ValueNews
├─ PreviewStore::{take(ValueNews, &Document), land, reconcile}
├─ App::land_job ── FileJobs::poll() -> Option<JobResult>
├─ each action
│  ├─ Session::answer(UiAction, &mut Stage<AppCtx>)
│  │  ├─ Session::take
│  │  │  ├─ Session::raise ── Command::raise(&mut Stage<GraphCtx>) -> Option<SessionAsk>
│  │  │  │  └─ Session::undo ── OpenDocument::undo() -> Replay
│  │  │  └─ MainWindow::answer_canvas ── GraphUi::answer(CanvasAction, &mut Gestures, stage)
│  │  └─ Session::drain ── OpenDocument::commit(requests, &Library, source) -> EditReport
│  │     ├─ GraphIntent::commit ── GraphDraft::finish() -> GraphPatch ── UndoStep::land
│  │     └─ EditReport::report(&mut StatusLog)
│  └─ App::run_commands ── run_command(AppCommand)      [I/O: dialogs, files]
├─ Session::settle ── MainWindow::settle
│  ├─ Gestures::settle(&Window, DocCtx, &mut DocumentQueue)
│  └─ ImageViewer::{let_go where no tab shows it, settle}
├─ App::run_commands
├─ PreviewStore::convert_viewed(&Document)
└─ RuntimeHost::refresh(&Document, &Library, shown, RunMode)

App::record ── Session::record ── MainWindow::record(DocCtx, WindowParts)
└─ GraphUi::record(GraphCtx, &mut CanvasScene, Option<&Held>)

worker: lambda ── CtxManager::publish(DynamicValue) ── WorkerReport::Published
└─ WorkerOutbox::post                                   latest value per node; wakes the window

mcp-session: McpSession::run ── Call::run(&mut Driver) -> Result<Vec<Content>, ToolError>
└─ Driver::has_quit() ── McpSession::end(Quit)
```

### Module layout

```
core/
  document/        + carried.rs, port_ref.rs; PaneKind in tab_ref.rs
  document_file/   was io/document and io/export.rs; + on_disk.rs
  runtime_host/    + run_mode.rs, memory_headroom.rs from io/preferences
  preferences/     was io/preferences
  edit/            + view_stretch.rs, repoint.rs, landing.rs; step/graph_patch.rs, graph_draft.rs
gui/
  app/             + crash_recovery.rs
  command_menu.rs  above widgets, and draws the chip of a command
  widgets/         right above theme: no command, no context, no action
  pane/graph_ui/   + scene/node_shape.rs, node_ui/port_glyph.rs; PaneHeader goes

tiers of core:  … → edit, document_file → clip, open_document, runtime_host, shared_library
                  → preferences, recovery
```

`internals/module_order.rs` holds each of these boundaries. It gains `core::document`, which has no
ring once `holds_tab` stands on `TabRef`, and `gui::main_window`.

### Shared ownership that stays

- **`Arc<WorkerOutbox>`, the preview job queue, `Arc<JobProgress>`, the scanner's flag**: two threads
  read and write each, and either can end first.
- **`Arc<CompiledGraph>`**: immutable, and read by the host and the worker for as long as each needs.
- **`Wake`**: each thread's owner holds the one way to wake the window.
- **The quit flag and the native dialog flag**: a driver on another thread outlives the app.
- **`Rc<[DragStart]>`**: an immutable list that a drag queues each frame, where a copy would allocate.

## Decisions

- **One pointer, one value, as egui keeps one dragged widget per context**
  ([`interaction.rs`](https://github.com/emilk/egui/blob/main/crates/egui/src/interaction.rs)). A middle
  pan in one pane and a zoom drag in another no longer run together: the last one pressed holds the
  camera, as within one pane today. Refused: a viewer's pan in the same value, which a fit, a zoom, a
  new image, another preview and a pin would each have to end from outside.
- **The panes may write the status log.** Today they can only ask for a warning about an edit. The
  detour that limits them is what lost messages.
- **`view_tap`'s refusal stands.** It refuses an engine that reports outputs by itself and keeps a record
  of what it sent. `publish` is called by the function and records nothing.
- **The library is `App`'s, not the runtime's.** Load, save, edits and export read it, and only the
  outbox tied the two. `RuntimeHost` takes it beside the document.
- **Undo keeps diffs, not snapshots.** A snapshot of a 1,000-node graph for each slider step would leave
  the history tens of entries deep.
- **Compound, interface, name, side and definition steps stay steps of their own.** They write
  the graph set, not one graph, and folding them in would make the patch a diff of the whole document.
- **`validate` runs the repair on a copy.** All its callers are debug asserts, so a release build pays
  nothing.
- **Open, save and quit stay on `App`**, as `crates/darkroom/AGENTS.md` decides. Only the crash recovery
  leaves, as it needs no borrow of `App`.
- **The context levels stay, and `Deref` between them is refused**, as it hides which level a fact comes
  from.
- **The worker keeps the results a preview still holds when memory runs short.** Dropping its copy frees
  nothing and costs a run. Each run names every publisher that is on or shows a picture, so one that
  publishes for the first time is covered. Cost: with many large previews less can go, and the free
  memory a person set can be missed, as today. Refused: leaving it, as
  [ComfyUI](https://github.com/comfyanonymous/ComfyUI/blob/master/comfy_execution/caching.py) does, which
  sizes a result without asking who else holds it; its loop that reads the free memory again after each
  drop, which drops the shown results too; the reference count, which a value shared by two slots raises
  as well.
- **A paste keeps the wiring its graph cannot hold as ghosts, and its note counts them**, as a load does
  and a compound in the same clip. Unreal can likewise keep a node's pins that no longer match
  ([`ESaveOrphanPinMode`](https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Engine/ESaveOrphanPinMode)).
  Refused: pasting nothing, by which one missing port blocks every other node; dropping the wires, as
  Blender does
  ([`clipboard.cc`](https://github.com/blender/blender/blob/main/source/blender/editors/space_node/clipboard.cc)).
- **A run that names a node its program lacks panics.** `ExecError` has that one case, and the editor
  cannot cause it: a program and its seeds are one post, and a later install drops the seeds its program
  lacks (`BatchIntent::push`). The same function already panics on a fired event's emitter. Cost: a
  future bug of the host ends the session where it left a note.
- **One patch replaces the graph steps only if the bench allows it.** A drag's step fills one table, so
  it should cost what it does today. If 1,000 dragged nodes or their undo get slower, one enum with one
  trait takes its place, which still removes the second set of matches.
- **Fill the Window takes the active graph where the focus is on a pane that does not fill**, and is greyed
  out where no pane on screen does. VS Code's Toggle Maximize Editor Group likewise acts on the active
  group wherever the focus is, under a precondition
  ([`editorActions.ts`](https://github.com/microsoft/vscode/blob/main/src/vs/workbench/browser/parts/editor/editorActions.ts)).
- **Left as they are:** the three parameter enums that mirror the driver's, as the wire format is the
  app's; the window geometry inside the preferences, as moving it resets each person's settings once;
  `StatusFamily`, as one owner reports nearly all of it.

# 2. Plan

Batches are in order. The first comes first because the others rest on its tests. An item marked
**bug** starts with the failing test.

## Batch 1. Tests run the editor's own frame

Files: `gui/app/session/`, `gui/pane/graph_ui/test_internals.rs`, `gui/app/tests.rs`, `core/edit/*/tests.rs`.

- [ ] Design `Shell`, `Session::take` and what each harness keeps.
- [ ] `GraphIntent::commit_one` returns `IntentError`; its swallowed `Refused` blinds
  `stale_references_still_refuse_quietly` and eight more sites.
- [ ] `Shell` replaces the fields, `update` and `record` written in both `SessionHarness` and the bench's
  `Editor`. Compare one `integration/editor_frame` case before and after.
- [ ] `CanvasHarness` stands on `SessionHarness` and `Session::take`; its copy of `answer` goes. Assert in
  the harness that no action came which a canvas does not raise, which the copy's panic held.
- [ ] One private `AppHarness` in `gui/app/tests.rs` for 101 calls that pass `(&mut ui, &mut app)`.
- [ ] `DocumentFixture::{commit, commit_compound, compound, drag_start}` replace the copies in five files.
- [ ] `StatusLog::lines`, a field only its own test reads, and the Undo exception in `menu_bar.rs` go.
- [ ] Gaps: `Driver::ui`, a failed publish, `PackError::{Read, Write}`, `RefusedEntry::{TooLarge, WrongLength, Read}`.

## Batch 2. The worker's one stream

Files: `scenarium` `runtime/`, `worker/`, `exec/`; `core/{runtime_host, runtime_library, worker_outbox, worker_bridge, preview_func, view_tap}`.

- [ ] Design `NodeSink` in place of `StepSink`, and how `WorkerOutbox::post` keeps the latest value a node.
- [ ] `CtxManager::publish` and `WorkerReport::Published`; the outbox leaves `RuntimeLibrary`,
  `preview_func` and `view_tap`. Both ways run on the worker's task under one lock, so the order holds.
- [ ] **Bug**: Run on Change runs a preview inside a disabled instance, as `runs_preview` reads
  `node.disabled` alone (`runtime_host/mod.rs:516`). `publishers` reads
  `ProgramNode::disabled`, which the compile sets through instances. `has_live_preview` stays, as it spares a compile.
- [ ] **Bug**: a picture nothing shows any more is freed on the frame, in `RuntimeHost::take_in` and
  `PreviewStore::take`. Both hand it to the store's retire queue.
- [ ] `collect_roots` panics on an unknown seed, and `ExecError`, `WorkerError::Exec`
  and `ValueNews::cleared` go. `BatchIntent::push` holds that a seed is in its program; its test stays.
- [ ] **Bug**: short of memory, the worker drops results a preview still holds, which frees nothing.
  `RuntimeHost::send_run` adds `HoldValues`, and `RuntimeCache::relieve` passes over what feeds those nodes.
- [ ] `RuntimeLibrary` moves to `App`; `RuntimeHost::set_ml_model_paths` goes; `refresh` takes the run mode.
- [ ] `CacheRootChange` inlines to one bool.

## Batch 3. One pointer

Files: `gui/main_window/mod.rs`, `gui/pane/graph_ui/{mod.rs, gesture/, probe/, draw/, node_ui/}`, `gui/pane/image_viewer/`.

- [ ] Design the held value. Today's map of panes gives three matches for free that now need the graph: a
  drag's step, a scroll beside a held camera drag, and what a canvas draws.
- [ ] `Gestures` moves to `MainWindow`; `PointerClaim`, `others` and the loops in `settle`, `cancel` and
  `answer_canvas` go. `a_held_gesture_holds_the_pointer_in_every_pane` and `a_covered_canvas_drops_what_was_held_on_it` stay.
- [ ] **Bug**: a viewer hidden in mid-pan keeps its pan and jumps on the next drag (`image_viewer/mod.rs:236`
  returns before it is cleared). `MainWindow::settle` calls `let_go` on each viewer no tab shows.
- [ ] **Bug**: Esc during a viewer's pan leaves the filled window or clears the selection. `MainWindow::cancel` asks `take_back`.
- [ ] **Bug**: a tie line released after an undo took its wires clears the selection
  (`gesture/tie_ui/mod.rs:64`). Filter the marks by what the graph holds, as `breaker_ui::release` does.
- [ ] **Bug**: the zoom bar shows the old zoom in the frame a waiting framing lands (`zoom_bar.rs:52`). Pass the camera drawn.
- [ ] `StrokeProbe { Idle, Cut, Tie }` marks a hit as it finds it, in place of two probes with two
  protocols; a mark without a stroke can no longer be written.
- [ ] `CanvasGesture` splits into `CanvasDrag` and `CanvasClick`; `CameraGesture::takes`, `is_by` and two `unreachable!` go.
- [ ] `record_canvas`'s four matches become exhaustive methods of `HeldGesture`.
- [ ] `PortRef` becomes the enum in `core/document`; `ExposedEnd` and five panics go. Its kind stays in the widget ids.
- [ ] Small: eight getters of `CanvasScene` and `DrawCtx` go; `node_under`, the band, the framing and the group drag walk `node_placements`, not `nodes()`.

## Batch 4. Facts of an edit

Files: `core/edit/{step_facts.rs, landing.rs, step/, plan.rs}`, `core/open_document/`, `core/document/graph_revision.rs`, `gui/pane/graph_ui/canvas_scene.rs`.

- [ ] Design `Landing` and how a refused plan gives its losses back.
- [ ] **Bug**: undoing a lock, a follow or a share of a compound no tab shows says nothing. `Side` touches
  its graph, and `EditReport::committed` goes.
- [ ] `Reach` replaces four bools.
- [ ] `GraphRevision` goes; a canvas sweeps its caches as the definition revision moves, in a pass that already walks every node.
- [ ] `Losses` leave the history, so an undo reports none. The next batch has an undo use `EditReport::report`.

## Batch 5. Acts stay with their owner

Files: `gui/app/`, `gui/command/`, `gui/frame/requests/`, `gui/stage.rs`, `gui/state/preview_store/`, `core/open_document/`, `core/io/document/file_jobs.rs`.

- [ ] Design the order of an update's steps around `program_changed`.
- [ ] **Bug**: of several warnings about one edit only the last is shown, as `StatusLog::park` replaces its
  family. `EditReport::report` writes one note, or clears the last where an edit landed whole;
  `Requests::land` goes. So does `AppCommand::Warn`: `clip_commands.rs:38`, `:47` and `command/mod.rs:555`
  write to `Stage::status`.
- [ ] `SessionAsk` with Undo and Redo; `UiAction::Tick`; `AppCommand::{Undo, Redo, Tick}` go.
- [ ] `PreviewStore::convert_viewed` after the settle; `ViewCommand::ConvertFull` and `FullView::Unasked` go.
- [ ] `OpenAsk` in `FileJobs`; `AwaitedStep`, `await_job`, the `expect` and the `unreachable!` go. An
  archive's open clears whatever waits, or an archive that landed just before it would take its place. A
  quit during an export still waits, by the check in `perform`.
- [ ] `CrashRecovery` takes about 130 lines out of `app/mod.rs`, and the `expect` between its two fields.
- [ ] **Bug**: confirming an export of a compound an undo took out panics (`app/mod.rs:723`). The confirm asks the document and closes.
- [ ] `OpenDocument::undo` and `redo` return `Replay`; `bring_forward` turns private.
- [ ] **Bug**: a viewer draws a plain number in the error ink (`image_viewer/mod.rs:138`). `NoImage` holds the `PreviewMessage`.
- [ ] Picture store: `FullTexture { Unasked, Converting, Held }`, a borrowed `FullView`, `Conversions` and
  `PreviewConverter` as one, and one fn that says which queued jobs stay.
- [ ] Small: `FileCommand` folds into `AppCommand`; `ReplaceDialog`, `DiscardPrompt` and `ImageSave` unwrap;
  a running job refuses an export before its file dialog.

## Batch 6. What travels, and what follows

Files: `core/document/`, `core/clip/`, `core/edit/{fragment, bring_in, make_unique, compound_intent}`, `core/shared_library/`, `core/io/export.rs`, `gui/pane/graph_ui/pane_header/`.

- [ ] Design `CarriedSet`, and how the library's own files build one.
- [ ] `Carried` and `CarriedSet` serve all five routes. **Bugs**: an export drops the lock and the names of
  types this build lacks (`export.rs:149`, `:124`).
- [ ] **Bug**: a paste drops wires on undeclared ports and wires that close a loop (`fragment.rs:413`).
  `Fragment` lands them by `KeepInput` and `KeepSubscription`, with the saved port name from the
  manifest, and `Losses` counts the ghosts for the note. The rules in `core/clip/mod.rs` follow.
- [ ] **Bug**: a definition enters with its author's output path where that constant is a ghost
  (`bring_in.rs:333`). Drop every ghost that holds a path, as export does.
- [ ] `Fragment` holds `Wiring` and `GhostWiring`. Check first how ties and routes write as map keys, and
  have `Clip::is_whole` refuse wiring of a node the clip lacks.
- [ ] `SharedLibrary::follow` and `SyncState::followable`; `publish` returns a `Plan` in place of digests.
- [ ] `CompoundIntent::SetMark` for four variants; `UntouchedDigests::settle(self)` in `sync_state.rs`.
- [ ] A paste commits once: `Plan` reports a malformed edit from outside as a refusal, and the trial copy goes.

## Batch 7. One answer to each question

Files: `core/document/`, `core/edit/view_stretch.rs`, `gui/command/`, `gui/main_window/`, `gui/pane/image_viewer/toolbar.rs`, `driver/`, `scenarium` `graph/`.

- [ ] Design `constant_home`, and which graph's lock the stretch toggle asks.
- [ ] **Bug**: the viewer's stretch toggle replaces a wired Display by a constant (`toolbar.rs:190`).
  `view_stretch::set` writes where `constant_home` finds it.
- [ ] **Bug**: Close Tab closes a tab a filled pane hides (`command/mod.rs:687`); Fill the Window is offered
  where it does nothing. `Workspace::front_tab` and `MainWindow::fill_target` answer them.
- [ ] **Bugs**: the driver cannot name an unnamed ghost, calls the main graph `main`, and numbers a lost
  trigger. `node_name`, `graph_name` and `Graph::shown_trigger` replace its own rules and `NodeCtx::shown_*`.
- [ ] **Bug**: a place past 2²⁴ is accepted and reset by the next open. One `reachable` clamp in `graph_view.rs` for the gate, the camera and the load.
- [ ] `Document::validate` is a repair that finds nothing; two validators and seven error cases go. The
  repair tests assert exact results, which holds what the second list caught.
- [ ] **Bug**: an untyped output reads as a ring in the inspector's list (`inspector.rs:185`). `PortDot` takes the side.
- [ ] **Bug**: editing a path or an enum value on an input of any type stores text (`const_editor/mod.rs:292`). Keep the kind of the value it edits.
- [ ] `GraphSet::node_at` for four spellings of the lookup; `TabRef::held_by` ends the ring in `core::document`.

## Batch 8. The driven session ends at one place

Files: `crates/darkroom-app/src/mcp/`, `driver/`.

- [ ] Design `McpSession::run` around `Call` and the panic edge.
- [ ] **Bug**: a quit met by any tool but `act` leaves a headless server running. `run` asks
  `Driver::has_quit`; `Job`, `McpSession::{open, quit}` go.
- [ ] `NotStarted` is one case of `Ended`, not one in each of two enums.
- [ ] `EditorTarget::Pane` in place of `EditorRegion::Nth` and its own search; an index of the window is refused.
- [ ] `WindowBackend` folds into `WindowLink`; five cases of `DriverError` fall to `Played`, two to `Open`.
- [ ] `CanvasPlace` holds the world-to-window formula for the canvas and the driver.

## Batch 9. Files

Files: `core/io/document/`, `core/io/cache/`, `core/io/preferences/`, `core/shared_library/scanner.rs`, `core/edit/repoint.rs`.

- [ ] Design the load around `OnDisk`, and the errors as `{ path, cause }`. Settle first what `ErrorChain` prints, so no message changes.
- [ ] `OnDisk` in `DecodedFile` and `LoadedFile`; a driver's open takes the same route as a person's.
- [ ] **Bug**: a killed unpack or pack leaves up to 4 GiB that nothing sweeps (`resources/staged.rs:45`).
  Sweep by `common::fs::is_stale_temporary` as the folder is next written.
- [ ] **Bug**: a pack leaves out a missing or oversized file and says nothing (`pack/mod.rs:97`). Name them as a save does.
- [ ] **Bug**: a folder change starts a second scan beside the first (`scanner.rs:73`). The scan takes a cancel.
- [ ] **Bugs**: without a configuration folder the preferences go to the working directory; a relative recent file stays relative.
- [ ] `core/edit/repoint.rs` plans what a pack changes; `Repointed` and its translation in `App` go.
- [ ] `Document::paths()` replaces `for_each_path`; one `beside` names both folders of a document; `DocumentWriteError` goes.

## Batch 10. One patch for graph edits

Files: `core/edit/step/`, `core/edit/graph_intent/`, `core/edit/undo_history/`. Needs batch 4.

- [ ] Add a drag of 1,000 members to `integration/edit/cpu`, and measure it, delete, duplicate and undo.
- [ ] Design `GraphDraft` and the order of `GraphPatch::write`: wiring off, nodes, wiring on, view, prune.
- [ ] `GraphPatch` replaces the nine step kinds, `GraphStep` and `Reversible`. A stale intent is an empty patch.
- [ ] One debug check in `write`, that each slot holds the half it leaves, replaces those of `SetNode` and the panics of `absorb`.
- [ ] A removal and the defaults its consumers take back are one patch; `fed_inputs` goes.
- [ ] Measure again. If the drag or the undo is slower, keep the small form.

## Batch 11. Contexts and the surround

Files: `gui/frame/`, `gui/graph_ctx/`, `gui/command_menu.rs`, `gui/main_window/`, `gui/widgets/`, `gui/theme/`, `gui/pane/graph_ui/palette/`.

- [ ] Design which accessors stay as sugar on `GraphCtx`.
- [ ] `AppCtx::preferences` replaces `run_mode`, `WindowParts::preferences`, `DockPanes::recent` and `ViewerLook::preferences`.
- [ ] Contexts expose `app`, and 21 forwards go. About 115 call sites gain `.app`.
- [ ] `command_menu::record` draws the recent files; the `unreachable!` and the second separator rule in `menu_bar.rs` go.
- [ ] `command_menu::chip` takes on and disabled from the command table; `Chip::command` goes.
- [ ] The theme's rules of single users go to them; `exec_hue` is one table for ink and frame; `SchemeTheme::new` builds both halves.
- [ ] One `toggle_looks` for the chip and the icon button; `TypeLabel` names a path type without the trip through `PathType`.
- [ ] `PaneKind` once; `TabHome` goes, and the three sites with a wildcard match it in full.
- [ ] `PaletteRow` is the one enum and `PaletteEntry` a struct; a pick resolves to `Placed`, so Replace takes no edit apart.
- [ ] `lens::MlModel` replaces `MlModelKind`; the preferences and their form loop over it.
- [ ] `PaneHeader` goes; a ghost row resolves its look in one match.

## Batch 12. Moves

Names, paths and visibility only. `crates/darkroom/AGENTS.md` and `internals/module_order.rs` follow.

- [ ] `core/io/document` and `export.rs` to `core/document_file`, `io/preferences` to `core/preferences`, `RunMode` and `MemoryHeadroom` to `runtime_host`.
- [ ] `node_shape.rs` to `graph_ui/scene`, `port_glyph.rs` to `graph_ui/node_ui`, `zoom_range` to `gui/pane`,
  `gesture_keys.rs` into `canvas_input.rs`, `aim.rs` into `canvas_ctx.rs`, `canvas.rs` into `wid.rs`, `main_window/sheet` to `gui/sheet`.
- [ ] `command_menu` moves above `widgets` in the tiers, and `widgets` to right above `theme`; `core::document` and `gui::main_window` get an order.
- [ ] Docs that state what is no longer so: `document_queue.rs:15`, `open_document/mod.rs:153`, `tab_ref.rs:30`,
  `requests/mod.rs:15`, `app/mod.rs:104`, `canvas_geometry/mod.rs:114`, `dock_panes.rs:3`, `core/wake.rs`.
