# Review: `crates/`

Every crate of the workspace, at `8769c877c`: about 310,000 lines, tests included. The submodules were
read only where a crate depends on them. The review was reading and hand traces, with some arithmetic
replayed in Python, and one run of the test suite for its timings: 2,899 passed, none failed, 10 are
ignored, and eight tests take over 1 s, all in `lumos`. No bug below was reproduced in the running
app. So an expected value is derived by hand, and what only a run can settle is the first batch of
the plan.

Item names such as `DED1` are the plan's, and each has one entry there.

- [Part 1: Proposal](#part-1-proposal): the causes, the target, the decisions, what saved files go through
- [Part 2: Plan](#part-2-plan): 21 batches, 291 items

# Part 1: Proposal

The shape of the workspace is right and stays. The crates depend one way. Ownership is a tree with no
cycle, and every shared handle but five has a reason that holds. The frame thread waits on no lock
held for long, and on no I/O but what a person asks for: a document's open, save, publish and
bundling, and the preferences file. What the target changes is
mostly what a value *means* when it crosses a border: between a document and its file, a stack and
its header, a node and its cached result, an edit and the edits it depends on. It adds a few owners
and moves no layer.

## Root causes

Ordered by what they cost a person who uses the editor.

1. **Edits that hold only together travel as a loose list.** A refused first edit lets the rest run,
   and what follows names a node that is not there. So Duplicate, Expand and Redo can end the app, and
   a refused Collapse leaves half its work. (DED1, DED3, DED14)
2. **A save does not know what it is about to replace.** It rebuilds the file from memory and disk
   alone. A bundled file the open could not unpack is gone after the next save, and so is what another
   program wrote meanwhile, and nothing keeps the work of a session that crashed. (DCO1, DCO4, DCO5,
   DCO11, DCO13, DCO14, DCO6, DCO10, XTE2)
3. **Code that copies or removes nodes reads the live wires alone.** Ghost wires, ghost nodes and the
   two boundary nodes are left out, so a copy panics or loses wiring for good. (DED2, DED5, DED11,
   DAS12, SCG-1, SCG-4)
4. **Two paths to a file were never handled: a link, and a disk that is not local.** Publishing puts a
   plain file in place of a link, and each save to some network shares fails. A name's length and a
   dot in a name have the same root, a path taken as simpler than it is. (COM1, COM2, COM4, COM7,
   DPW5, DCO9, DCO15, DCO16)
5. **An interface port is not treated as the declaration it is.** It is made from a name and a type,
   so the default, the picker and the span are lost, and what it holds is checked by no library. The
   constant an input starts with can lie outside its own domain, which ends the app. (DED4, SCD-1,
   SCD-2, SCG-3, SCG-5, DPW4)
6. **A definition enters a document by several partial paths.** One leaves out the views, one the
   bounds, one takes a stale manifest, and one digest stands for two forms of the definition. So a
   copy nobody edited reads as changed, and an update can nest too deep and end the app. (DED6, DED7,
   DED10, DED13, SCG-2, SCG-6, SCG-7, DCO6)
7. **A flag or a scale is not kept to the value beside it.** A repaired pixel stays marked as clipped,
   a clipped pixel marks its neighbors, a rejected hit marks the stack, and a rescaled image states
   the old unit. Positions, noise and headers then come out wrong with no sign of it. (LCA-1, LSA1,
   LSA3, LKA-1, LIM1, LIO1, LIO4, LKA-2)
8. **An operation reads the empty parts of an image as data.** A fit is applied far from where it was
   measured, and HDR and Extract Background take the area no frame reached for sky. (LKB1, LOP1, LOP2)
9. **What is known at one border is lost at the next.** A file states its orientation, its alpha and
   its end, and the reader does not ask. LibRaw calls a damaged tile a success. Text and numbers enter
   in a form that a later write refuses. (IMG2 to IMG5, IMG7, IMG9, IMG10, LRS1, LRS2, LIO2, LIO3, LIO5
   to LIO7, SCD-7)
10. **A cache key does not say everything its value depends on.** It leaves out that the algorithm
    changed, which file a link names and an output not yet made. And whether a value can be used again
    is guessed from the cache mode, so memory is held for nothing or dropped too early. (SCA1 to SCA5,
    SCE-6)
11. **The wanted state is kept only as what now runs.** An event loop a cancel stopped is forgotten, a
    new document inherits the old one's loop, and an edit takes away the run a person asked for.
    (SCE-1, SCE-2, SCE-7, DAS6, DAS8, DAS10)
12. **What belongs to the open document has no single owner.** Dialogs outlive it, a preview it no
    longer holds is trusted, and commands run at one place of a pass while edits land at more. (DAS2,
    DAS5, DAS7, DAS11, APP-1, APP-2)
13. **Nobody owns what "this folder changed" means.** On Linux the library scan hears its own reads and
    never stops; every watch dies with its folder. (DCO2)
14. **Who a master belongs to is written beside it and not in it**, so Build Masters can overwrite a
    person's own file. (LEN2, LEN9)
15. **The canvas does not know what the pointer holds, and gestures measure on the screen.** A drag ends
    when its node leaves the view, or slips when the view moves. (DGE1 to DGE6, DND2 to DND5)
16. **A widget is named by what it shows and not by where it stands.** A half-typed value can land on
    another node. (DPW1, DPW3)
17. **The driver acts before it has the app's answer, and has its own idea of what is on screen.** A
    call reports success for what did not happen, or waits for what cannot come. (DAP-1 to DAP-8,
    DAP-10 to DAP-12, DAP-21, XOW-1, XOW-4)
18. **A node's description carries less than its widget could show, and its output is never tested.** So
    names, help and ranges are missing, and Transform applies its steps in reverse. (LEN1, LEN5 to
    LEN8, LEN10, XDU-6, XTE1)
19. **A bound is written for the usual case and not checked at its edge.** (LRB-1, LCA-3, LDP1, LSB1,
    LSB2, LSB4, LSA4 to LSA6, LKA-4, LKA-5, LOP3, LCA-4)
20. **One rule is written in two places that then part.** (DAS4, DED12, DPW6, DPW7, DGE8, DND8, XDU-7 to
    XDU-9, LRB-4, LRB-7, LKA-3, LKB2 to LKB4, LCA-6, COM10)
21. **Tests check a stand-in, themselves, or a case that cannot differ,** and repeat costly setups.
    (LRA-1 to LRA-3, LRB-3, LTI1, LTI9, LTI12, LSA9, SIM3, SIM4, XTE4, XTE6 to XTE9)
22. **Names, comments and leftovers fell behind the code.** Batches 19 to 21, and the items marked
    *dead*.

An item no cause names is a fault of its own.

## Data structures

Each type the target adds or changes, under the plan's item that brings it. A type not shown stays as
it is, and one signature that changes alone is stated in its item. Bodies are left out, but where the
body is the decision.

### Editing a graph

**DED1, DAS1.** A `Plan` is whole or absent: `commit` works on a document it can put back, so no caller sees half of one.

```rust
/// Edits that hold only together: a refusal of one leaves the document as it was before the first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Plan { edits: Vec<PlannedEdit> }
#[derive(Clone, Debug)]
enum PlannedEdit { Compound(CompoundIntent), Graph { graph: GraphId, intent: GraphIntent } }
impl Plan {
    pub(crate) fn compound(&mut self, intent: CompoundIntent);
    pub(crate) fn graph(&mut self, graph: GraphId, intents: impl IntoIterator<Item = GraphIntent>);
    /// Clones `document` first; on an error puts the clone back and truncates `steps` to its length at entry.
    pub(crate) fn commit(self, document: &mut Document, library: &Library, steps: &mut Vec<UndoStep>)
        -> Result<(), IntentError>;
}
// document_request.rs: `graph` becomes the active graph, as for DocumentRequest::Graph.
DocumentRequest::Plan { graph: GraphId, plan: Plan }
// document_queue.rs
pub(crate) fn push_plan(&mut self, graph: GraphId, plan: Plan);
```

**DED2.** `KeepInput` cannot fail on a value the graph refuses, since a refused value has a place, the ghost.

```rust
// fragment.rs, remapped as the live wires are
ghost_bindings: Vec<(InputPort, GhostBinding)>,
ghost_subscriptions: Vec<(Subscription, GhostSubscription)>,
// graph_intent/mod.rs; writes_graph = true, an absent end is stale (Ok(None))
/// Put `to` on `input` as the graph can hold it: live where it admits it, else kept as a ghost.
KeepInput { input: InputPort, to: InputState },
KeepSubscription { subscription: Subscription, to: SubscriptionState },
// collapse/mod.rs
#[error("{name} keeps a wire across the selection that its graph cannot hold")]
GhostCrosses { node: NodeId, name: String },
```

**DED11.** The one answer to "what does this input hold with no wire".

```rust
/// What `port` holds once the wire into it goes: its declared default, else nothing, as for an
/// input of a ghost node or one its node does not declare.
pub(crate) fn binding(graph: &Graph, scope: Scope<'_>, port: InputPort) -> Option<Binding>
```

### The app and its dialogs

**DAS2.** At most one dialog, by the `Option`; none outlives its document, as `Session` is replaced whole.

```rust
// gui/app/document_dialog.rs
/// The dialog over the open document: one at a time, gone with the document it asks about.
#[derive(Debug)]
pub(super) enum DocumentDialog {
    Discard(DiscardPrompt),
    /// The file changed on disk since it was opened (DCO5).
    Conflict(ConflictPrompt),
    /// A crashed session left unsaved work (DCO14).
    Recover(RecoverPrompt),
    Export(ExportDialog),
    Replace(ReplaceDialog),
}
// gui/app/discard_dialog.rs: replaces DiscardGuard and Answered
#[derive(Debug)]
pub(super) struct DiscardPrompt { pub(super) transition: PendingTransition }
impl DiscardPrompt {
    pub(super) fn record(&self, ui: &mut Ui, theme: &Theme, file_name: Option<&str>) -> Option<DiscardOutcome>;
}
// gui/app/conflict_dialog.rs
#[derive(Debug)]
pub(super) struct ConflictPrompt { path: PathBuf }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConflictChoice { Cancel, Overwrite, SaveAs }   // in the order shown: Save As is the default
impl ConflictPrompt { pub(super) fn record(&self, ui: &mut Ui, theme: &Theme) -> Option<ConflictChoice>; }
// gui/app/session/mod.rs
pub(crate) struct Session {
    pub(crate) open: OpenDocument,
    main_window: MainWindow,
    pub(super) dialog: Option<DocumentDialog>, // None in Session::new
}
```

**XDU-8.** The last button is the default and holds the focus, so Return means the same in each dialog.

```rust
// gui/app/confirm_dialog.rs
/// A dialog that asks one question: the message band, the footer band, and the rule that ends it.
pub(super) struct ConfirmDialog<'a, T> {
    /// Keys every widget id of the dialog.
    pub(super) name: &'static str,
    pub(super) title: InternedStr,
    pub(super) note: &'a str,
    /// What Esc and a press outside answer.
    pub(super) dismissed: T,
    /// Left to right; the last is the default: it wears the accent and holds focus on opening, so
    /// Return answers it. Never one that destroys what the person did not ask to lose.
    pub(super) buttons: &'a [DialogButton<T>],
}
pub(super) struct DialogButton<T> { pub(super) wid: WidgetId, pub(super) label: &'static str, pub(super) answer: T }

impl<T: Copy> ConfirmDialog<'_, T> {
    /// `body` records under the note, `leading` at the footer's left. `None` while it stays up.
    pub(super) fn show(self, ui: &mut Ui, theme: &Theme, body: impl FnOnce(&mut Ui), leading: impl FnOnce(&mut Ui)) -> Option<T>;
}
/// The id of `part` ("modal", "message", "footer", "title", "note") of the dialog `name`.
pub(super) fn part_wid(name: &'static str, part: &'static str) -> WidgetId;
```

**DAS7.** Values are taken before reports, under one call, so a value never comes ahead of the program that made it.

```rust
/// Take the values previews published, then every report posted before them: a value's `Installed` is always among the reports
/// taken with it or before. Returns the superseded run count.
pub(crate) fn drain(&self, reports: &mut VecDeque<WorkerReport>, published: &mut HashMap<ProgramId, DynamicValue>) -> u64;
```

**APP-1.** The host asks the editor what it shows as it compiles, so the two records cannot part for longer than a run.

```rust
// gui/state/preview_store/mod.rs
/// Whether `program_id` has a value here, or one converting.
pub(crate) fn holds(&self, program_id: ProgramId) -> bool;
// core/runtime_host/mod.rs: run_once, run_previews, run_node and start_event_loop take these two in place of `graphs`
document: &Document, shown: impl Fn(ProgramId) -> bool
/// Compile `document` for a run, with each preview node of the program that `shown` denies.
fn compile_for_run(&mut self, document: &Document, shown: impl Fn(ProgramId) -> bool) -> RunProgram;
struct RunProgram { compiled: Arc<CompiledGraph>, unshown: Vec<ProgramId> }
// core/worker_bridge/mod.rs
/// Install a program for a run and drop what it cached of `unshown`, so the run computes them again. It stops no event loop.
pub(crate) fn install_for_run(&self, compiled: Arc<CompiledGraph>, unshown: Vec<ProgramId>) -> Result<(), WorkerExited>;
```

**XOW-1.** The drop alone takes the runtime, and joins it or abandons it by the answer of `Worker::exit`.

```rust
// common/src/bg_runtime.rs
/// End without waiting for work that does not return: its thread runs until the process exits. For a caller whose patience ran
/// out; an ordinary drop joins.
pub fn abandon(self) { self.runtime.shutdown_background() }
// worker_bridge/mod.rs
pub(crate) struct WorkerBridge {
    worker: Worker,
    reports: Arc<ReportMailbox>,
    /// Taken by the drop alone.
    runtime: Option<BgRuntime>,
    quit_patience: Duration,
}
pub(crate) fn new(wake: Wake, quit_patience: Duration) -> Self; // RuntimeHost passes QUIT_PATIENCE
```

**DCO14.** One file a session, named by the lock it holds, so no session writes or offers what another has.

```rust
// core/io/recovery/mod.rs
/// This session's recovery copy, `<id>.ron`, its own while it holds the lock on `<id>.lock`.
#[derive(Debug)]
pub(crate) struct Recovery {
    file: PathBuf,
    lock: FileLock,                              // common::fs, over std's File::try_lock
    /// The content revision last written, and when.
    written: Option<(u64, Instant)>,
    /// At most one write in flight, on the thread `recovery-write`.
    writing: Option<JoinHandle<Result<(), DocumentSaveError>>>,
    /// The copy this session restored, removed once its own first copy is on disk.
    restored: Option<LeftBehind>,
}
impl Recovery {
    pub(crate) fn new(folder: &Path) -> io::Result<Self>;
    /// Writes when the document is dirty, changed since the last write, and that is 30 s ago, or at
    /// once over a restored copy; the time until the next is due, for `Ui::request_repaint_after`.
    pub(crate) fn tick(&mut self, open: &OpenDocument, library: &Library, now: Instant) -> Option<Duration>;
    /// After a save, a discard, a replaced document and a clean quit.
    pub(crate) fn remove(&mut self);
}
// core/io/recovery/left_behind.rs
/// A crashed session's copy, held by its lock, so two launches at once do not offer the same one.
#[derive(Debug)]
pub(crate) struct LeftBehind { file: PathBuf, lock: FileLock }
impl LeftBehind {
    /// Each copy in `folder` whose lock is free, newest first, at most 10; older ones are removed.
    pub(crate) fn claim_all(folder: &Path) -> Vec<Self>;
    pub(crate) fn load(&self) -> Result<RecoveryFile, DocumentLoadError>;
    pub(crate) fn remove(self);
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryFile {
    pub(crate) on_disk: Option<OnDisk>,          // DCO5's, so it guards the first save after a restore; None when the path is not Unicode
    pub(crate) manifest: Manifest,
    pub(crate) document: Document,               // its paths absolute
}
// gui/app/recover_dialog.rs
#[derive(Debug)]
pub(super) struct RecoverPrompt { left: Vec<LeftBehind> }   // asks about the first
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecoverChoice { Later, Discard, Restore }
impl RecoverPrompt { pub(super) fn record(&self, ui: &mut Ui, theme: &Theme) -> Option<RecoverChoice>; }
```

### Files and folders

**COM1.** Each system's refusal of a sync is named by its error number; every other error is still the save's.

```rust
// platform/mod.rs
/// `file` on its disk, as far as the system it lies on offers.
pub(crate) fn sync(file: &File) -> io::Result<()> { os::sync(file) }
// platform/linux/mod.rs and platform/windows.rs
pub(super) fn sync(file: &File) -> io::Result<()> { file.sync_all() }
// platform/macos.rs
/// `F_FULLFSYNC`, and plain `fsync` where the file system has no such request, as Go's `File.Sync`.
pub(super) fn sync(file: &File) -> io::Result<()>;      // sync_all; if refuses_full_sync(&e) { libc::fsync, again on EINTR }
fn refuses_full_sync(error: &io::Error) -> bool;        // raw_os_error in {ENOTSUP, ENOTTY, EINVAL}
// platform/unix.rs
pub(super) fn sync_parent(parent: &Path) -> io::Result<()>;
// Ok on EACCES from the open, and on EINVAL, EBADF or ENOTSUP from `platform::sync`; any other error kept
```

**COM2, DCO8.** Every publication goes to the end of the link chain, at most 40 links.

```rust
/// The file `path` names: itself, or what a chain of links ends at, which need not exist.
fn link_target(path: &Path) -> io::Result<PathBuf>;
const LINKS_MAX: usize = 40; // as Linux follows
```

**DCO2, XOW-2, DAS3, LEN3, LEN4, DCO17.** One owner of what a change is, of the folder's identity and of arming again. The thread `folder-watch` ends when `_alive` drops.

```rust
//! common/src/fs/folder_watch.rs, `pub use fs::folder_watch::{FolderWatch, FolderWatchError, WatchDepth}`; `fs::watcher` goes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchDepth { Folder, Tree }

/// Tells `on_change` whenever what the folder of a path holds may have changed: an entry made, removed,
/// renamed or written, the folder itself gone, back or replaced, and events the system says it lost.
/// Never for a read or for attributes alone, but on Windows, which reports those as a write.
#[derive(Debug)]
pub struct FolderWatch { folder: PathBuf, depth: WatchDepth, /** Dropped, it ends the thread. */ _alive: mpsc::Sender<Infallible> }

impl FolderWatch {
    /// A folder that is not there is waited for. Blocks on the file system.
    pub fn new(folder: impl Into<PathBuf>, depth: WatchDepth, on_change: impl Fn() + Send + Sync + 'static)
        -> Result<Self, FolderWatchError>;
    pub fn folder(&self) -> &Path;
    pub const fn depth(&self) -> WatchDepth;
}
pub enum FolderWatchError { Create(#[source] notify::Error), Register { folder: PathBuf, #[source] source: notify::Error } }

const CONTENT: EventKindMask = CREATE | REMOVE | MODIFY_DATA | MODIFY_NAME;
const CHECK_EVERY: Duration = Duration::from_secs(5);
struct FolderId { file_id: Option<FileId>, created: Option<SystemTime> }  // `of(path) -> Option<Self>`: None when missing or no folder
struct Armed { id: FolderId, _watcher: RecommendedWatcher }
struct Keeper { folder, depth, on_change: Arc<dyn Fn() + Send + Sync>, armed: Option<Armed>, broken: Arc<AtomicBool>, refused: bool }
```

```rust
pub(crate) struct LibraryScanner { followed: Option<Followed>, library: SharedLibrary, wake: Wake }
struct Followed { folder: PathBuf, changed: Arc<AtomicBool>, watch: Option<FolderWatch>, pending: Option<Receiver<Landed>> }
struct Landed { library: SharedLibrary, watch: Option<FolderWatch> }
```

### Documents and their files

The shapes that DCO1, DCO3, DCO4, DCO10, DCO11, DCO12, DCO13 and DCO15 share, in `crates/darkroom/src/core/io/document/resources/`. `mod.rs` keeps the module doc, `RESOURCES`, `MAX_RESOURCE_BYTES` and `folder`; each type below gets its own file. A `ResourceName` can only be made in the full form, so nothing else reads a path's text for it.

```rust
// resource_name.rs: the one parser and writer of `resources/<64 lowercase hex>/<file name>`.
// Replaces digest_of, unpacked_entry, is_digest and two format! calls.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ResourceName(String);
impl ResourceName {
    fn new(digest: &blake3::Hash, file: &str) -> Self;      // a file name of another form reads "resource"
    fn parse(value: &str) -> Option<Self>;                  // the full form alone
    fn of_unpacked(path: &Path) -> Option<Self>;            // <any>-resources/<digest>/<file>
    fn unpacked_in(&self, root: &Path) -> PathBuf;          // root/<digest>/<file>
    fn digest(&self) -> &str; fn file(&self) -> &str; fn as_str(&self) -> &str;
}
/// The archive whose resources folder `path` lies in: `/p/a.darkroomz` for
/// `/p/a.darkroomz-resources/<digest>/<file>`. The inverse of `folder`.
fn archive_of(path: &Path) -> Option<PathBuf>;

// hashed_copy.rs: the one loop that reads a resource, for unpack, pack and bundle.
pub(super) struct HashedCopy { pub(super) digest: blake3::Hash, pub(super) len: u64 }
pub(super) enum CopyError { Read(io::Error), Write(io::Error), Cancelled }
/// 64 KiB at a time, `cancel` read per chunk, an interrupted read tried again, as `io::copy` does.
pub(super) fn copy_hashed(source: &mut impl Read, sink: &mut impl Write, cancel: &CancelToken)
    -> Result<HashedCopy, CopyError>;

// staged.rs: the one way a file gets under its digest.
pub(super) struct Staged { file: AtomicFile, pub(super) copy: HashedCopy }
impl Staged {
    /// Streamed into a temporary in `root` (`AtomicFile::new(root.join("resource"), Durable)`).
    pub(super) fn read(source: &mut impl Read, root: &Path, cancel: &CancelToken) -> Result<Self, StageError>;
    /// To `name.unpacked_in(root)`, read-only. A file already there is success, seen before the
    /// commit or after a failed one: the name is the digest of the content.
    pub(super) fn commit(self, root: &Path, name: &ResourceName) -> io::Result<PathBuf>;
}

// bundle.rs
pub(crate) struct Bundle {
    pub(crate) document: Document,           // each bundled path as its ResourceName
    pub(crate) files: BundledFiles,
    pub(crate) missing: Vec<ResourceName>,   // named by the document, held by no archive and no file
}
pub(crate) struct BundledFiles { archives: Vec<ZipArchive<File>>, entries: Vec<(ResourceName, ResourceSource)> }
enum ResourceSource {
    Archived { archive: usize, index: usize },  // copied raw, compressed as it lies
    File { path: PathBuf },                     // deflated and hashed as it is read
}
pub(crate) fn bundle(document: &Document, save_path: &Path, extra: &BTreeSet<String>)
    -> Result<Bundle, DocumentSaveError>;
```

`common::fs::AtomicFile` gains `pub fn commit_as(self, destination: impl AsRef<Path>) -> io::Result<()>`: the same commit under another name in the same file system, for a name known only once the bytes are. It takes COM1's sync and COM2's link rule as `commit` does.

Where `bundle` finds each `ResourceName`, first hit wins: (1) the archive at `save_path`; (2) `archive_of(path)`, the archive the file was unpacked from; (3) the unpacked file. No open-document state is needed, as the path itself names its archive. An archive that is not there, or is no ZIP, holds nothing; any other error on opening it fails the save, since its entries would be lost unseen.

**DCO1.** A save says what it could not carry. `write` owns the source archives, so they are closed before the commit.

```rust
// io/document/mod.rs; `save` and `save_bundling` both return it
pub(crate) struct SaveReport { pub(crate) missing: Vec<ResourceName>, pub(crate) stamp: Option<FileStamp> } // stamp: DCO5
// document_format.rs
pub(super) fn write(self, file: &mut File, ron: &[u8], files: BundledFiles, cancel: &CancelToken)
    -> Result<(), DocumentWriteError>;
```

**DCO3.** A refusal inside a library file is a case of its own, so a scan cannot drop it.

```rust
// shared_library/mod.rs, in place of ScanFailure; `failures()` becomes `problems()`
pub(crate) enum ScanProblem {
    File { path: PathBuf, error: DocumentLoadError },
    Resource { path: PathBuf, refused: RefusedEntry },   // path: the library file
}
```

**DCO5.** A save states what it may replace; the compare runs last, just ahead of the rename.

```rust
// io/document/file_stamp.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FileStamp { len: u64, mtime_ns: i128 }  // from FileIdentity::from_metadata
// io/document/mod.rs: `Loaded` gains `stamp`, read off the open handle before the first byte
pub(crate) enum Replace { Any, Unchanged(FileStamp) }     // a new parameter of `save`; `save_bundling` is `Any`
// error.rs, in DocumentSaveError
#[error("{path} changed on disk since it was opened", path = .path.display())]
ChangedOnDisk { path: PathBuf },
// open_document/mod.rs, in place of `path: Option<PathBuf>`
struct OnDisk { path: PathBuf, stamp: Option<FileStamp> }  // stamp: None where the system states no time
on_disk: Option<OnDisk>
pub(crate) enum Overwrite { IfUnchanged, Always }          // a new parameter of `save_to`
```

**DCO9.** The one door by which a document's path enters memory.

```rust
// io/document/mod.rs
/// `path` as memory holds a document's: absolute, its folder resolved by the file system where
/// it goes through `..`. A link with no `..` stays as the person typed it.
pub(crate) fn absolute_path(path: &Path) -> io::Result<PathBuf>
```

**DAS13.** Only the copying leaves the frame. The document is read before and edited after it, on the main thread.

```rust
pub(crate) fn sources(document: &Document, library: &Library, root: &Path) -> Vec<PathBuf>;  // on the frame
pub(crate) fn copy_all(sources: &[PathBuf], root: &Path, job: &JobProgress) -> Result<Copies, PackError>;
pub(crate) fn repointed(document: &Document, library: &Library, copies: &Copies) -> Vec<PackedInput>;
// file_job.rs
pub(crate) struct JobProgress { cancel: CancelToken, done: AtomicUsize, count: usize }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobKind { Pack, Export }                    // a quit cancels the first and waits for the second
pub(crate) enum JobResult { Packed(Result<Copies, PackError>), Exported(Result<SaveReport, DocumentSaveError>) }
pub(crate) struct FileJob { progress: Arc<JobProgress>, kind: JobKind, landed: Receiver<JobResult>, thread: Option<JoinHandle<()>> }
```

### Compounds

**DED6, DCO7.** `local` is always the digest of the definition as this document holds it: `Document::settle` is the only writer after a change of form.

```rust
// crates/darkroom/src/core/document/sync_state.rs (new; SyncState moves here with its label(), so bring_in and shared_library both read it)
/// The last share of a copy with the library, by a place, an update, a follow or a publish: each side's digest then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Synced { pub(crate) library: CompoundDigest, pub(crate) local: CompoundDigest }
impl SyncState {
    pub(crate) fn of(synced: Option<Synced>, local: CompoundDigest, library: CompoundDigest) -> Self;
}
// CompoundSide.synced and SideMarks.synced: Option<Synced>

// crates/darkroom/src/core/document/mod.rs
impl Document {
    /// The compounds whose definition is as it last synced (local == synced.local); a side with no compound is skipped.
    pub(crate) fn untouched(&self) -> Vec<CompoundId>;
    /// Takes each of `ids` as it now stands for what it last synced: sets synced.local to its digest.
    pub(crate) fn settle(&mut self, ids: &[CompoundId]);
}

// crates/darkroom/src/core/edit/compound_intent/mod.rs
CompoundIntent::Synced { id: CompoundId, library: CompoundDigest }   // commit computes `local` from the document
NewCompound { .., library: Option<CompoundDigest> }                  // the library definition it is a copy of; side.synced is None

// crates/darkroom/src/core/edit/bring_in.rs
Carried { .., library: Option<CompoundDigest> }                      // replaces `synced`
pub(crate) struct Entered { definitions: Vec<Carried>, digests: HashMap<CompoundId, CompoundDigest>, type_names: TypeNames }
impl Entered {
    /// Reconciles the definitions together, strips their output paths, gives empty path inputs their defaults, repairs their views (DED7), then digests them.
    pub(crate) fn parse(carried: Vec<Carried>, library: &Library, manifest: &Manifest) -> Self;
    /// An update's own definition, the last one.
    pub(crate) fn take_last(&mut self) -> Carried;
    pub(crate) fn bring_into(self, document: &Document) -> BroughtIn;
}
impl BroughtIn { pub(crate) fn repoint(&self, compound: &mut Compound); }   // what is left of `enter`: instance ids alone
```

**DCO6.** What is written is merged over the file as it is now, and refused when that is not the version the person was asked about.

```rust
// crates/darkroom/src/core/shared_library/publish.rs (new)
pub(crate) struct Publish<'a> { pub(crate) path: &'a Path, pub(crate) expected: CompoundDigest, pub(crate) document: &'a Document, pub(crate) id: CompoundId }
/// Reads the file again, merges `id` and what it places (SCG-6), writes it whole. Each compound written, with the digest the next scan reads for it.
pub(crate) fn publish(publish: Publish<'_>, library: &Library) -> Result<Vec<(CompoundId, CompoundDigest)>, PublishError>;
#[derive(Debug, Error)]
pub(crate) enum PublishError {
    #[error("the library file {} changed since it was read; look at it again", path.display())] Moved { path: PathBuf },
    #[error("the library file cannot hold it")] Placement(#[source] PlacementRejection),
    #[error(transparent)] Load(#[from] DocumentLoadError),
    #[error(transparent)] Save(#[from] DocumentSaveError),
}
// scanner.rs
/// Asks for a scan at the next poll, as the watch does.
pub(crate) fn rescan(&self);
// io/document/resources/mod.rs
/// Puts each unpacked path of `document` where a load of `archive` will unpack it; the bytes do not move.
pub(crate) fn relocate(document: &mut Document, archive: &Path);
```

**SCG-2, DED9.** The set is judged as the edit would leave it, by one private fold behind three questions.

```rust
// crates/scenarium/src/graph/graph_set/set_edit.rs (new): a set as an edit would leave it
#[derive(Debug, Default)]
pub(super) struct SetEdit<'a> {
    /// Whole graphs put in, each under its compound's id, held or not.
    pub(super) definitions: BTreeMap<CompoundId, &'a Graph>,
    /// Nodes put into one graph, and the one they take the place of.
    pub(super) nodes: Option<NodeEdit<'a>>,
}
#[derive(Debug)]
pub(super) struct NodeEdit<'a> { pub(super) graph: GraphId, pub(super) removed: Option<NodeId>, pub(super) added: Vec<&'a Node> }

// crates/scenarium/src/graph/graph_set/mod.rs
impl GraphSet {
    pub fn admit_nodes<'a>(&self, graph: GraphId, nodes: impl IntoIterator<Item = &'a Node>) -> Result<(), PlacementRejection>;
    pub fn admit_replacement(&self, graph: GraphId, node_id: NodeId, with: &Node) -> Result<(), PlacementRejection>;   // DED13
    pub fn admit_definitions(&self, definitions: BTreeMap<CompoundId, &Graph>) -> Result<(), PlacementRejection>;
    /// The one fold behind the three.
    fn admit(&self, edit: &SetEdit<'_>, first: GraphId) -> Result<(), PlacementRejection>;
}
// crates/darkroom/src/core/edit/error.rs
#[error("the compound was not updated")] Update(#[source] PlacementRejection),
```

**SCG-5.** An interface edit records the defaults it moves, so its undo puts them back.

```rust
pub struct WiringChange {
    /* refused, named_before, named_after as today */
    /// Each input of an instance whose default comes or goes with the edit; `None` is unbound.
    defaults: BTreeMap<InputPort, DefaultMove>,
}
/// A default an interface edit takes off or puts on one input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultMove { before: Option<ConstValue>, after: Option<ConstValue> }
```

**DED4, SCD-3.** A new interface input is made from the inputs it feeds, at one place.

```rust
// crates/darkroom/src/core/edit/port_edit.rs   (DataSide and PortEdit::Add go)
PortEdit::AddInput { port: PortId, decl: InputDecl }
PortEdit::AddOutput { port: PortId, decl: OutputDecl }
/// The declaration an interface input of `data_type` takes from the inputs it feeds, at least one.
pub(crate) fn exposed_input(data_type: DataType, consumers: &[&InputDecl]) -> InputDecl;
```

**SCD-2.** A default is checked against the library at each door: the editor's, the load's and the retype's.

```rust
// crates/scenarium/src/library/mod.rs
/// Whether `input` may declare the default it holds: none, or one its type and domain take exactly, an enum's variant among those registered. An enum the library lacks keeps its default.
pub fn admits_default(&self, input: &InputDecl) -> bool;
// crates/scenarium/src/graph/reconciled.rs
Repair::InterfaceDefaultDropped { port: PortId, value: ConstValue }   // under GraphId::Compound(id)
// crates/darkroom/src/core/edit/port_edit.rs
pub(crate) fn apply(self, interface: &Interface, library: &Library) -> Interface
```

**DPW4.** The editor of a constant says what was asked; its host says for which target.

```rust
// const_editor/mod.rs
pub(crate) enum ConstEdit { Set(ConstValue), PickPath(PathType) }
pub(crate) fn show(self, ui: &mut Ui) -> Option<ConstEdit>;
// app_command.rs
pub(crate) struct PathPick { pub(crate) target: PathPickTarget, pub(crate) path_type: PathType }
pub(crate) enum PathPickTarget { Input { graph: GraphId, port: InputPort }, InterfaceDefault { compound: CompoundId, port: PortId } }
```

### The worker and the cache

**SCE-1.** A loop asked for and not yet running is a state, so a cancelled start is owed and not lost.

```rust
// worker/worker_task/mod.rs
#[derive(Debug, Default)]
enum EventLoop {
    #[default]
    Off,
    /// Asked for, but the run that initializes its sources was cancelled or refused.
    Owed,
    Running(ActiveEventLoop),
}
impl EventLoop { const fn is_on(&self) -> bool }            // not Off
// WorkerTask::event_loop: EventLoop
const fn for_intent(intent: &BatchIntent, event_loop: &EventLoop) -> EventLoopTransition
```

**DAS8.** `swap_document` is the host's whole half of a swap. A batch states a clear and an install as two facts, so neither hides the other.

```rust
// core/runtime_host/mod.rs
/// End the outgoing document's run, drop its program and values, and point the disk cache at `path`'s store.
pub(crate) fn swap_document(&mut self, path: Option<&Path>) {
    self.worker.cancel_run();
    self.disk_backed = false;
    self.dispatch(WorkerBridge::clear);
    self.set_document_cache(path);
}
// scenarium worker/batch_intent/mod.rs, in place of `graph_state: Option<GraphOp>`
/// The program and all it cached go before `install` lands.
pub(crate) cleared: bool,
pub(crate) install: Option<Arc<CompiledGraph>>,
// core/status_log/mod.rs
impl StatusFamily { const fn of_document(self) -> bool } // Run, Document, Edit: true; Preferences, View, Library: false
impl StatusLog { pub(crate) fn document_replaced(&mut self) } // drops a line of such a family
```

**DAS6.** The mailbox tells an automatic refresh from a run a person asked for, under the lock that orders a cancel against a take.

```rust
// scenarium worker/protocol.rs, beside RunNodes
/// Run these nodes to keep a view current. Unlike `RunNodes`, `Worker::cancel_refresh` takes it back.
RefreshNodes { program_ids: Vec<ProgramId> },
// worker/mod.rs
/// Void the refreshes posted so far, and stop the run in flight if it is a refresh alone. A run asked for goes on.
pub fn cancel_refresh(&self);
// worker/batch_intent/mod.rs
pub(crate) refresh: Vec<ProgramId>,          // cleared or retained by Clear and Update as seeds.program_ids is
pub(crate) fn void_refresh(&mut self);
/// Whether an edit may take the batch's run away: it refreshes, and asks for no other run.
pub(crate) fn is_refresh(&self) -> bool;     // !refresh.is_empty() && seeds.is_empty() && loop_request is not Start
// worker/mailbox/mod.rs, in Pending
/// Whether the batch last taken is a refresh alone.
refreshing: bool,                            // set in take_into from intent.is_refresh()
```

**SCE-6.** A value outlives its last reader only where a later run can find it by its key.

```rust
/// Whether `node_idx` keeps its value past its last reader: its mode keeps RAM and its key can
/// make the value a hit. Asked of a node already reached, whose stamp is final.
fn retains(&self, node_idx: NodeIdx) -> bool {
    self.program[node_idx].cache.caches_in_ram()
        && matches!(self.cache[node_idx].stamp(), Stamp::Keyed(_))
}
/// Reads `address` as one planned reader, taking the value on the last read of a node that does
/// not retain it, and completes the read.
fn read_planned(&mut self, address: OutputAddr) -> DynamicValue
```

**SCA1.** `FuncRef` is what a key and a node's state compare, so a raised revision reaches both.

```rust
// decl/func/func_decl.rs, in FuncDecl
/// Raised when the same inputs give another result; keys cached values and node state.
pub(crate) revision: u32,                                             // 0 unless set
// decl/func/func_builder.rs
#[must_use] pub const fn revision(mut self, revision: u32) -> Self
// decl/func/func_signature/mod.rs
pub(crate) struct FuncRef { id: FuncId, revision: u32, signature: FuncSignature }
impl FuncRef {
    pub(crate) const fn new(id: FuncId, revision: u32, signature: FuncSignature) -> Self;
    pub(crate) const fn revision(self) -> u32;
}
```

### The canvas

`gu/` is `crates/darkroom/src/gui/pane/graph_ui/`.

**DGE1, DND1.** The gesture names the item whose widget it holds, and the cull asks it.

```rust
// gu/gesture/group_drag/mod.rs
pub(crate) struct Grab {
    pub(crate) item: ItemId,
    /// The item whose widget `handle` is; the canvas records it while the drag holds.
    pub(crate) held_by: ItemId,
    pub(crate) members: Rc<[DragStart]>,
    pub(crate) handle: WidgetId,
}
// gu/gesture/gestures.rs
/// The item whose widget holds the pointer for the gesture in flight.
pub(crate) fn held_item(&self) -> Option<ItemId>;
// gu/draw_ctx.rs: one more field, read by NodeUi::draw_all and TiePass::record
pub(super) held: Option<ItemId>,
```

**DGE2.** The drag keeps the pressed place in world units, and all input stages read the camera this frame will draw with.

```rust
// gui/graph_ctx/mod.rs
/// This context drawn through `camera`, the one the frame's record will use.
pub(crate) const fn with_camera(self, camera: Viewport) -> Self;
// gu/gesture/pan_zoom/camera_gesture/mod.rs: the stored camera this frame leaves, `viewport` when unmoved
pub(crate) fn input(&mut self, ui: &Ui, stage: &mut Stage<'_, UnsettledCtx<'_>>) -> Viewport;
// gu/gesture/group_drag/mod.rs
struct Anchor { grab: Grab, gesture: GestureId, /* world point of the press */ pressed_at: Vec2 }
```

**DGE3.** A stroke starts at the press, whatever frame it is recognized on.

```rust
pub(crate) enum StrokeStep { Idle, Started { from: Vec2, at: Vec2 }, Moved(Vec2), Released }
```

**DGE5.** A knob turns on its first frame as on each later one.

```rust
impl KnobDrag {
    /// The band turned to the pointer; `None` with no pointer or no such tie.
    fn turn(self, ui: &mut Ui, graph_ctx: GraphCtx<'_>) -> Option<GraphIntent>;
}
pub(crate) fn act_on_knob(&mut self, ui: &mut Ui, tie: TieId, action: PointerAction, stage: &mut Stage<'_, CanvasCtx<'_>>);
```

**DGE6.** The pan's anchor moves by what the wheel changed, so the two add up.

```rust
pub(crate) fn fold(
    anchor: &mut Option<Vec2>, delta: Option<Vec2>, v: &mut Viewport,
    scroll: impl FnOnce(&mut Viewport),
);
// delta None: anchor = None; else with Some(start): v.pan = start + delta.
// let dragged = v.pan; scroll(v); if let Some(start) = anchor { *start += v.pan - dragged }
```

**DGE8.** One opener and one purpose; an ask with no pointer opens in the middle of the view.

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Purpose { #[default] Add, Wire(PortRef), Replace(NodeId) }   // field `purpose`
pub(crate) fn open(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>, purpose: Purpose);
```

**DND5.** The press area follows the band. The tiles are derived, at most one per half thickness of reach.

```rust
// gu/draw/tie/band.rs, in place of hit_rect
/// Squares of side `2 * grow` centered along the reach, at most `grow` apart: the press target.
pub(crate) fn hit_tiles(self) -> impl ExactSizeIterator<Item = Rect>;   // ceil(len / grow) + 1 squares, both ends included
// gu/wid.rs
pub(super) fn tie_tile(graph: GraphId, tie: TieId, idx: usize) -> WidgetId;   // tie_body(graph, tie).with(("tile", idx))
// gu/gesture/tie_ui/tie_widget.rs
pub(crate) fn grab(graph_ctx: GraphCtx<'_>, tie: TieId, handle: WidgetId) -> GrabStart;
```

**DND6, DND9.** A center is derived from the node's place and an offset, so nothing has to be moved with the node.

```rust
pub(crate) struct PortLayer<K> {
    /// Glyphs of the nodes recorded last frame, alone.
    live: HashMap<K, PortInfo>,          // PortInfo { screen_rect, hovered, dragging }
    offsets: HashMap<K, Vec2>,
    started_drag: Option<K>,
}
pub(crate) fn center(&self, view: &GraphView, key: K) -> Option<Vec2>;   // placement pos + offset
```

**DND8.** One function resolves a wire's ends, for its drawing, its hover and the breaker.

```rust
/// Draws the wire `key` names through its ties, and marks it when the breaker crosses it.
fn draw_committed(&mut self, ui: &mut Ui, key: WireKey, form: WireForm, tint: impl FnOnce() -> WireTint);
// CanvasGeometry
pub(crate) fn wire_end_hovered(&self, key: WireKey) -> bool;
```

**DPW1, DPW2.** A widget id names the tab and the node it edits, so a draft cannot pass to another node.

```rust
// gui/pane/inspector.rs
/// The base every widget id of one inspector tab derives from, while it shows `node`.
fn inspector_wid(target: InspectTarget, node: NodeAddr) -> WidgetId;
fn port_wid(base: WidgetId, port: PortRef) -> WidgetId;
// gui/pane/interface_card.rs
pub(crate) struct InterfaceCard<'a> { pub(crate) wid: WidgetId, /* as today */ }
```

### The driver and the MCP server

**DAP-1.** The old copy goes only when the new project is open.

```rust
// driver/mod.rs
pub struct Driver { /* .. */ copies: u32, /// Folders of copies the editor may still read; one, unless an open got no answer.
    copied: Vec<PathBuf> }
struct Copied { folder: PathBuf, document: PathBuf }
fn copy_project(&mut self, document: &Path) -> Result<Copied, DriverError>   // into <session>/project-<n>; a copy that fails removes its own folder
fn reopen(&mut self, document: Option<PathBuf>, copied: Option<PathBuf>, step: &str) -> Result<(), DriverError>
```

**DAP-3.** An answer lives for one act.

```rust
impl Dialogs { /// Drop the answers no dialog took; how many there were.
    pub(crate) fn drop_unanswered(&mut self) -> usize }
pub struct ActReport { /* .. */ pub unused_answers: usize }
```

**DAP-5.** A press is refused where its target is covered; a picture is not.

```rust
// driver/locator.rs
pub enum EditorTarget { /* .. */ /// A node's body as it shows, covered or not: what a picture takes. No press aims at it.
    NodeFrame(String) }
/// Where the canvas draws `world`, on or off its pane; `None` while the graph has no pane.
pub(crate) fn canvas_point(app: &App, ui: &Ui, world: Vec2) -> Option<CanvasPoint>
pub(crate) struct CanvasPoint { pub(crate) at: Vec2, pub(crate) canvas: Rect }
/// Whether a press at `at` reaches one of `own`: the topmost of `widgets` there that clicks or drags.
fn reaches(widgets: &[InspectedWidget], at: Vec2, own: &[WidgetId]) -> bool
```

**DAP-7.** A wait asks at least every tenth of a second whether its caller is still there, and is bounded at an hour.

```rust
// darkroom driver
pub fn wait_run(&mut self, timeout: Duration, given_up: &dyn Fn() -> bool) -> Result<(), DriverError>
const GIVE_UP_POLL: Duration = Duration::from_millis(100);   // the longest one wait_wake
DriverError::GivenUp   // "the caller no longer waits for the run"
// mcp/session_thread.rs
type RunJob = dyn FnOnce(&mut Session, &dyn Fn() -> bool) -> Result<Vec<Content>, ToolError> + Send;
pub(crate) fn run(&mut self, job: Job, given_up: &dyn Fn() -> bool) -> ToolAnswer
// mcp/connection.rs
fn answer(self, work: impl FnOnce(&dyn Fn() -> bool) -> Body)   // given_up = !unanswered.is_wanted(&id), true after `close` too
// mcp/params.rs
pub(crate) const RUN_TIMEOUT_S_MAX: f32 = 3600.0;
```

**DAP-8.** A wait knows the act that asked for the run, so "no run" is an answer and no timeout.

```rust
// core/runtime_host: runs_asked: u64, raised in one private `ask_run` that run_once, run_node, start_event_loop and
// run_previews (only with seeds) dispatch through; `pub(crate) const fn runs_asked(&self) -> u64`
// gui/app: pub(crate) const fn run_counts(&self) -> RunCounts
// driver/run_watch.rs
pub(crate) struct RunCounts { pub(crate) asked: u64, pub(crate) ended: u64 }
pub(super) struct RunWatch { seen: RunCounts, /// Runs ended when the act that asked for the last run began; `None` once a wait saw it end.
    awaited: Option<u64> }
impl RunWatch {
    pub(super) const fn new(seen: RunCounts) -> Self          // an open: what came before it is over
    pub(super) fn note(&mut self, cur: RunCounts)             // cur.asked > seen.asked: awaited = Some(seen.ended); then seen = cur
}
```

**DAP-10.** The report's own type, exhaustive over the editor's, so a renamed private case cannot change the protocol.

```rust
/// How a node's last run went, in the instance its graph's pane shows.
#[derive(Clone, Debug, PartialEq, Serialize)] #[serde(rename_all = "snake_case")]
pub enum NodeRun { NotRun, Cached, Executed { seconds: f64 }, Running { seconds: f64 }, MissingInputs { ports: Vec<String> },
    Failed { message: Option<String> }, Skipped }
impl NodeRun { fn of(status: &ExecStatus, decl: NodeDecl<'_>) -> Self }   // exhaustive; ports named by decl.inputs()[idx]
```

**DAP-18.** The walk stops at the first entry past a limit.

```rust
pub struct CopyLimit { pub bytes: u64, pub entries: usize }
pub const COPY_LIMIT: CopyLimit = CopyLimit { bytes: 256 * 1024 * 1024, entries: 20_000 };
fn of(root: &Path, limit: CopyLimit) -> Result<Self, DriverError>   // stops at the first entry past either
DriverError::FolderTooLarge { folder: PathBuf, limit: CopyLimit }
// "the project folder {} is over the copy limit of {} MiB or {} files and folders; open it in place instead"
```

**XOW-4.** The record of a panic belongs to the thread that had it; no table of threads is kept.

```rust
thread_local! {
    /// The message and place of this thread's last panic. Global, as a panic hook takes no user data.
    static LAST_PANIC: Cell<Option<String>> = const { Cell::new(None) };
}
fn install_hook();                               // under a `static Once`, chains the hook before it; called as the thread starts
/// What `payload` says: the hook's record with its place, else its own `&str` or `String`, else "a panic with no message".
fn panic_text(payload: &(dyn Any + Send)) -> String;
fn end(&mut self, why: Ended) -> Ended;          // the reason the session ended with
```

### Nodes and images

**LEN1, IMG1.** Every step is added by `then`, so the order of the calls is the order in which they act.

```rust
// crates/imaginarium/src/ops/affine_warp/mod.rs. Type doc: "Each step applies after those before it."
fn then(mut self, step: Affine2) -> Self { self.transform = step * self.transform; self }   // private, the one way a step is added
pub fn scale(self, scale: Vec2) -> Self;                              // about the origin, as now
pub fn scale_around(self, scale: Vec2, center: Vec2) -> Self;         // new: translate(-center), scale, translate(center)
pub fn rotate(self, radians: f32) -> Self;
pub fn rotate_around(self, radians: f32, center: Vec2) -> Self;       // same three steps through `then`
pub fn translate(self, shift: Vec2) -> Self;
```

**LEN12.** The destination is the second operand, so Blend holds two images and not three.

```rust
pub fn apply_cpu(self, src: &InterleavedImage, dst: &mut InterleavedImage);
#[cfg(feature = "wgpu")] pub fn apply_gpu(self, gpu: &Gpu, src: &GpuImage, dst: &mut GpuImage);   // dst read_write, `output` binding gone
// interleaved/row_groups.rs, replaces `zip`
pub(crate) fn zip_in_place<T: Copy + Default, const N: usize>(src: &[T], dst: &mut [T], step: impl FnMut(&[T; N], &mut [T; N]));
```

**XDU-9.** One `const` check behind both descriptors.

```rust
// imaginarium/src/error/mod.rs
impl DescError {
    /// `Ok` for a size of at least one pixel whose pixels of `pixel_byte_len` bytes a `usize`
    /// counts, else the first rule broken.
    pub(crate) const fn check_size(size: USize2, pixel_byte_len: usize) -> Result<(), Self>;
}
// both descriptors; `checked` is `const` and takes a USize2, as now
pub fn new(size: impl Into<USize2>, color_format: ColorFormat) -> Self {
    Self::checked(size.into(), color_format).unwrap_or_else(|error| panic!("{error}"))
}
```

**SCD-7.** A float with no integer has none; the run names the input that asked for one.

```rust
// const_value.rs: `None` for a float with no integer: a NaN, an infinity, or one outside i64's range. A fraction is cut: 2.7 is 2.
pub fn as_i64(&self) -> Option<i64>;      // Float(v) => (v >= -9_223_372_036_854_775_808.0 && v < 9_223_372_036_854_775_808.0).then_some(v as i64)
// data_type/mod.rs, accepts_const, Authored: Int asks value.as_i64().is_some(); Float and Bool stay is_numeric_scalar()
// compiled_graph.rs
pub(crate) struct ExecInput { pub(crate) required: bool, pub(crate) data_type: DataType, pub(crate) binding: ExecBinding }   // `fs_path` becomes data_type.is_path()
// exec/error.rs, enum RunError
#[error("\"{input}\" must be an integer, got {value}")]
NotAnInteger { input: String, value: f64 },
```

**LEN10, SCD-6.** An input is named as the editor shows it.

```rust
// scenarium/src/exec/error.rs, enum RunError
#[error("\"{input}\" must be {expected}, got {actual}")]
InvalidInput { input: String, expected: &'static str, actual: String },
#[error("\"{input}\" names {path:?}, a path this system cannot read as written")]
ForeignPath { input: String, path: String },
```

**LEN8.** A field carries what a hand-written input states: a help text and a span.

```rust
// common/src/introspect/mod.rs
pub struct FieldDesc { /* as now */ pub help: &'static str, pub span: Option<FieldSpan> }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldSpan { Int { min: i64, max: Option<i64> }, Float { min: f64, max: Option<f64> } }   // closed ends; None = no upper end
```

**LEN6.** A variant is a name that files hold and a label that people read; a repeated one panics as the library is built.

```rust
// scenarium/src/data/data_type/enum_type.rs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumVariant { pub name: String, pub label: String }        // name: what a literal and a file hold; label: what the editor shows
impl From<&str> for EnumVariant; impl From<String> for EnumVariant;   // label = name
impl From<(&str, &str)> for EnumVariant;                              // (name, label)
impl EnumType {
    pub fn new(name: impl Into<String>, variants: impl IntoIterator<Item = impl Into<EnumVariant>>) -> Self; // panics on an empty or repeated name or label
    pub fn variants(&self) -> &[EnumVariant];
}
// common/src/introspect/mod.rs
FieldKind::Enum { type_id, display_name, variants: &'static [&'static str], labels: &'static [&'static str] }
```

**XDU-6.** The derive writes the list of variants, so one cannot be left out of it.

```rust
// common/src/introspect/mod.rs, written by the derive (and by the hand-made impl in its tests)
pub trait IntrospectEnum: Sized + 'static {
    /// Every variant, in declaration order.
    const ALL: &'static [Self];
    // the rest as it is
}

// imaginarium: feature `introspect-derive` on `common`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, IntrospectEnum)]
#[config(type_id = "54d531cf-d353-4e30-8ea7-8823a9b5305f")]
#[repr(u8)]
pub enum BlendMode { /* unchanged */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntrospectEnum)]
#[config(type_id = "3360655d-16af-47d8-a1bb-7ef0b3f0ddf9")]
#[repr(u8)]
pub enum Clamp { None, Black, #[config(label = "Black and White")] BlackAndWhite }

// lens/src/image/display_stretch.rs: type_id = "a2400ac8-e657-4a83-8382-ea9b36c15b0c"

// lens/src/choice.rs, exported from lib.rs as darkroom registers DisplayStretch
pub trait Choice: IntrospectEnum + Default {
    const ID: EnumId = EnumId::literal(Self::TYPE_ID);
    const DATA_TYPE: DataType = DataType::Enum(Self::ID);
    fn register(library: &mut LibraryBuilder);              // name and label pairs (LEN6)
    /// The pick a new node starts on.
    fn default_const() -> ConstValue;
    /// A required input named as the enum is, at the default pick. Its labels are the enum type's (LEN6).
    fn input(description: &str) -> InputDecl;
    fn of(value: &DynamicValue) -> Self;                    // as today
}
```

**LEN11.** The model has one owner at a time: the node's state, then the running op, then the state again.

```rust
// scenarium/src/runtime/any_state.rs
/// The held `T`, taken, the slot left empty; a value of another type stays.
pub fn take<T: Any + Send>(&mut self) -> Option<T>;
// lens/src/astro/nodes/runtime.rs: run_on_planes split, both used by run_frame_op
pub(crate) fn take_planes(value: DynamicValue) -> InvokeResult<LinearImage>;
pub(crate) async fn run_blocking_op<R, E, F>(op: F) -> InvokeResult<R>;
// lens/src/astro/nodes/ml.rs
struct KeptModel<T> { path: PathBuf, identity: FileIdentity, model: T }
fn current(kept: Option<Self>, path: PathBuf, load: impl FnOnce(&[u8]) -> Result<T, MlError>) -> Result<Self, ModelError>; // drops a stale `kept` before `load`
```

**LOP5.** lumos takes bytes, as its rule says; the reading and its error are the node's.

```rust
// image_ops/ml/backend/mod.rs
/// Tiles step by this many pixels, half a window, so each pixel lies in up to four.
const STRIDE: usize = 256;
const _: () = assert!(STRIDE >= 1 && STRIDE <= MAX_STRIDE);
pub struct OnnxModel { session: Session }
impl OnnxModel { pub fn from_bytes(model: &[u8]) -> Result<Self, MlError>; }
```

```rust
#[derive(Debug, thiserror::Error)]
enum ModelError {
    #[error("the model file {} cannot be read", path.display())]
    Read { path: PathBuf, #[source] source: io::Error },
    #[error(transparent)]
    Ml(#[from] MlError),
}
```

**XOW-5.** A step is reported by a handle bound to its node, so a late report cannot name another.

```rust
// scenarium: runtime/node_step.rs
/// How far the running node is, in steps of its own; `done <= total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeStep { pub label: &'static str, pub done: usize, pub total: usize }
/// Reports the steps of one node, from any thread; nowhere where the engine runs without a worker.
#[derive(Clone)]
pub struct StepReporter { program_id: ProgramId, sink: Option<StepSink> }
pub(crate) type StepSink = Arc<dyn Fn(ProgramId, NodeStep) + Send + Sync>;
impl StepReporter { pub fn report(&self, step: NodeStep); }
// runtime/ctx_manager.rs
pub struct CtxManager { /* as today, and */ pub(crate) step_sink: Option<StepSink> }
impl CtxManager { /* panics outside an invoke, as cur_program_id */ pub fn steps(&self) -> StepReporter; }
// exec/report/run_reporter.rs, one more case
RunPhase::Working(NodeStep)
// worker/worker_task/mod.rs: WorkerTask::new sets the engine's step sink to one that publishes Working
#[derive(Clone)]
pub(crate) struct ReportSink(Arc<dyn Fn(WorkerReport) + Send + Sync>);
// darkroom: gui/state/run_state, in ExecStatus
Running { since: Instant, step: Option<NodeStep> }
```

### Flags and detection

**LCA-1, LCA-2.** The one way a photosite is marked repaired, so the bound flags go with the value they belonged to.

```rust
// image/flags/flag_counts.rs, beside `tally`
pub(crate) const fn untally(&mut self, flags: QualityFlags);

// image/flags/pixel_flags.rs
/// Mark the pixels at `idxs` as repaired for `cause`: what bounded the value replaced says nothing of the new one.
/// byte = (byte & !RESAMPLE_CARRIED) | REPAIRED | cause, the counts moved by the bits that changed
pub(crate) fn repair_at(&mut self, cause: QualityFlags, idxs: &[usize]);

// image/cfa/cfa_image.rs, creating the plane when there is none, as `add_flags_at` does
pub(crate) fn mark_repaired(&mut self, cause: QualityFlags, idxs: &[usize]);
```

**LSA1.** The demosaic states how far it spreads a bound, and the detector takes that much back.

```rust
// bit_buffer2/erosion.rs, new, beside dilation/
impl BitBuffer2 {
    /// Keep the bits whose square of `radius` is all set, what lies outside the frame counting as set.
    pub(crate) fn erode_square(&mut self, radius: usize, scratch: &mut Self);
}
// image/metadata/image_provenance.rs
impl DemosaicProvenance {
    /// How far the demosaic carried a photosite's bound flag.
    pub(crate) const fn bound_reach(self) -> usize; // LumosRcd 5; LumosMarkesteijn One 6, Three 8; every other 0
}
```

**LKA-1.** The flag is written from the samples the value was made of, after the reduction.

```rust
// chunk_gather.rs: `Gathered::saturated` becomes
/// Whether a saturated sample is among those left to reduce.
pub(super) bounded: [bool; LANES],

impl ChunkGather<'_> {
    /// Whether a saturated sample is in the mean of pixel `lane`, `cut` naming those the reduction cut.
    pub(super) fn mean_holds_bound(&self, scratch: &GatherScratch, cut: &[u8], lane: usize) -> bool;
    /// Whether a saturated sample can be a middle one of pixel `lane`.
    pub(super) fn median_holds_bound(&self, scratch: &GatherScratch, lane: usize) -> bool;
}
// lane_reducer/mod.rs
pub(crate) fn first(&self, samples: &SampleLanes, bounded: [bool; LANES], scratch: &mut ReducerScratch) -> FirstPass;
pub(crate) fn settle(&self, samples: &SampleLanes, start: &ClipStart, bounded: [bool; LANES], scratch: &mut ReducerScratch) -> [CombinedSample; LANES];
/// Whether a pixel of `count` samples reduces to their median.
pub(crate) fn takes_median(&self, count: usize) -> bool;
```

**LSB3.** Plain numbers: each strip has its own sets, joined one after another by one thread.

```rust
/// Disjoint sets of labels; a root is the least label of its set.
pub(super) struct UnionFind { parent: Vec<u32> }
impl UnionFind {
    pub(super) fn clear(&mut self);
    pub(super) fn make_set(&mut self) -> u32;
    pub(super) fn union(&mut self, a: u32, b: u32); // the larger root under the smaller
    pub(super) fn append(&mut self, strip: &Self) -> u32; // the offset its labels take
    pub(super) fn number(&mut self) -> usize; // each entry becomes its set's number, 1..=N by least label
}
```

### Image files and calibration

**LIO1.** The record holds only while the scale beside it is the one lumos wrote.

```rust
// io/fits/metadata/domain_keywords.rs
/// The scale the samples were divided by when lumos wrote them, beside `BSCALE`, which any program may rewrite.
const RECORDED_SCALE: Keyword = Keyword::new("LUMSCALE");

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RecordedScale { pub(crate) scale: f64, pub(crate) origin: ScaleOrigin }

/// What a lumos-written header records of its samples, while the file is still as lumos wrote it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DomainRecord {
    /// `None` for an image of no domain, as a stretched one (LIM1).
    pub(crate) scale: Option<RecordedScale>,
    pub(crate) pedestal: Option<Pedestal>,
    pub(crate) quantization_sigma: Option<f32>,
    pub(crate) saturation_flagged: bool,
}

/// The record of a header stamped `CFAIMAGE` or `LINIMAGE`; `None`, logged as a warning, when another program wrote the HDU since.
pub(crate) fn read(header: &Header, scaling: &Scaling) -> Result<Option<DomainRecord>, FitsLoadError>
```

**LIM1.** An op says what it does to the scale, and the facts that no longer hold go with it.

```rust
// image/metadata/derived_facts.rs
/// What an in-place edit did to the scale of the samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    /// Values repaired, clamped, denoised or filled in: a unit is worth what it was.
    KeepsScale,
    /// An offset was added or taken: the scale holds, the pedestal is no longer known.
    Shifts,
    /// Multiplied, or mapped by a curve: no one scale relates a sample to the source.
    Rescales,
}
pub(crate) fn after_edit(&mut self, edit: Edit)
```

**LIO2.** Text enters in the form a header can hold.

```rust
// io/header_text.rs
/// `text` as a FITS header can state it: up to its first NUL, every other character outside
/// 0x20..=0x7e a `?`, trimmed; `None` when nothing is left.
pub(crate) fn header_text(text: &str) -> Option<String>
```

**LIO4.** The fact "this was demosaiced, from this noise" is in the file, so it survives a round trip.

```rust
// io/fits/metadata/demosaic_keywords.rs
pub(crate) struct DemosaicRecord { pub(crate) demosaic: DemosaicProvenance, pub(crate) mosaic_noise: Option<MosaicNoise> }
pub(crate) fn write(header: &mut Header, derived: &DerivedFacts) -> fits_well::Result<()>
pub(crate) fn read(header: &Header) -> Result<DemosaicRecord, FitsLoadError>
```

**LRS2.** A tile that cannot be read is an error, and not pixels.

```cpp
// shim/internal.cpp, with `#define LIBRAW_LIBRARY_BUILD` before the include, as LibRaw's own sources have it
// 0 when the lossless-JPEG decoder of this file stopped at a tile whose header does not read;
// 1 for every other decoder.
extern "C" int libraw_lumos_tiles_readable(libraw_data_t *lr);
```

**LEN2.** A master is ours if it says so itself.

```rust
// lumos, master_cache.rs
impl MasterKey {
    /// The key the master at `path` was written under; `None` for a FITS file that states none, or
    /// that another program wrote since (LIO1's record is void).
    pub fn of_file(path: impl AsRef<Path>) -> Result<Option<Self>, ImageError>;   // the primary header alone
}
// lumos, cfa_image.rs
/// As `write_fits`, and the header states `key` (`LUMKEY`, 64 hex digits).
pub fn write_master_fits(&self, path: impl AsRef<Path>, key: MasterKey) -> Result<(), WriteError>;
// lens, calibration/mod.rs: RoleCachePaths and cache_marker_path go
fn master_path(slot: &MasterSlot<'_>) -> Result<PathBuf, CacheError>;
enum CacheError { WriteMaster{..}, SourceDirs{..}, NotOurs { path: PathBuf } }    // Write goes
```

**LEN9.** What could not be kept goes back with the result, to the node.

```rust
struct SourceDirCache<'a> { cancel: &'a CancelToken, failures: Mutex<Vec<CacheError>> } // `store` is `&self` and `Sync`
struct BuiltMasters { masters: CalibrationMasters, cache_failures: Vec<CacheError> }
fn build(&self, cancel: &CancelToken) -> Result<BuiltMasters, MasterBuildError>
```

**LCA-5.** The error names the frame once and keeps the calibration error whole.

```rust
/// A subtracted master does not fit frame `idx`.
#[error("frame {idx} cannot take a subtracted master")]
Unfit { idx: usize, #[source] source: Box<CalibrationError> },
```

**LCA-6.** The pattern comes from the set of masters, which knows it.

```rust
pub(crate) fn detect_hot(self, dark: &CfaImage, cfa_type: CfaType, sigma_threshold: SigmaThreshold, cancel: &CancelToken) -> Result<Self, CalibrationError>
pub(crate) fn detect(image: &CfaImage, cfa_type: CfaType, sigma_threshold: SigmaThreshold, cancel: &CancelToken) -> Result<HotPixels, CalibrationError>
```

**IMG9.** A quality out of range cannot be built, and one place states the default.

```rust
// imaginarium/src/codec/jpeg_quality.rs
/// How much of a picture a JPEG keeps: 1, the least, to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegQuality(u8);
impl JpegQuality {
    pub fn checked(quality: i64) -> Result<Self, JpegQualityError>;
    pub fn new(quality: i64) -> Self;            // panics where checked refuses
    pub const fn get(self) -> u8;
}
impl Default for JpegQuality { /* 85 */ }
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a JPEG quality is from 1 to 100, and this is {quality}")]
pub struct JpegQualityError { pub quality: i64 }
// codec/raster_format.rs
/// `quality` is read for a JPEG alone.
pub fn encode(self, image: &InterleavedImage, quality: JpegQuality, out: impl Write + Seek) -> Result<(), CodecError>;
```

### Combine and image ops

**LKA-2.** The set answers which domain it is in; no stage looks for one.

```rust
// combine/stored_set/mod.rs
/// The domain the stack is computed and stated in: the reference's, else the first a frame declares.
pub(super) fn domain(&self) -> Option<&SampleDomain>;
// combine/normalization/norm_fit.rs: the domain is handed in, not looked for
fn domain_maps(frames: &[StoredFrame], target: Option<&SampleDomain>) -> Vec<DomainMap>;
```

**LKA-3.** "Too few to reject" is decided in one function.

```rust
// combine/stack_config/small_n.rs
/// How `count` samples combine where they are too few for the rejection; `None` where they are
/// not. The median of one or two samples is their mean, whose variance is exact.
pub(crate) const fn fallback_of(self, count: usize) -> Option<Fallback>;
```

**LKA-4.** The rows a chunk reads are computed in one function.

```rust
// combine/stored_set/mod.rs
/// The rows of the frames `rows` of the output read: `rows_beside` further either way where the image has them.
pub(super) fn read_rows(&self, rows: &Range<usize>, rows_beside: usize) -> Range<usize>;
```

**LKB1.** A fit states where it holds, by the leverage of the pixels it will be applied to.

```rust
// combine/normalization/background_fit.rs (replaces `quadratic`)
/// The coefficients of `1, u, v, u², uv, v²`, the last three 0 where a quadratic would
/// extrapolate over `read`, the pixels the frame itself has; `None` where too few tiles hold samples.
pub(super) fn fit(
    &mut self,
    size: USize2,
    idxs: &[usize],
    differences: impl Iterator<Item = f32>,
    read: USizeRect2,
) -> Option<[f32; TERMS]>;
// math/lstsq/mod.rs
/// The leverage of `row`, `rowᵀ(AᵀA)⁻¹row = ‖Σ⁻¹Vᵀ·row‖²`; `None` when the design is rank deficient.
pub(crate) fn leverage(&self, row: &[f64]) -> Option<f64>;
// combine/frame_read/frame_gate.rs
/// The box of the pixels of a `size` frame that contribute; the whole frame when all do.
pub(crate) fn bounds(&self, size: USize2) -> USizeRect2;
```

**LKB2.** One clip and one constant.

```rust
/// The RMS about 0 of the `values` within the settled 3σ clip, over what the clip takes from a Gaussian's; 0 for no value.
pub(crate) fn clipped_rms(values: &[f32]) -> f64;
```

**LDP4.** The plane is moved in, not copied.

```rust
/// `bands` against `stack`, whose frames scatter by `dispersion`.
pub(crate) fn against(bands: BlotRejection, stack: &StackProduct, dispersion: Option<QualityMap>) -> Self;
```

**LOP2.** The mean and the subtraction leave out the pixels nothing measured.

```rust
/// A plane's background, and its mean over the pixels that hold data.
struct FittedBg { surface: Surface, mean: f64 }
impl Surface {
    /// Its mean over the pixels `fills` does not name.
    fn mean_beside(&self, fills: &BitBuffer2) -> f64;
    fn remove(&self, plane: &mut Buffer2<f32>, fills: Option<&BitBuffer2>, remove: impl Fn(f32, f32) -> f32 + Sync);
}
```

**LOP7.** The one stretch set by hand, its parameters named by what they do.

```rust
// lens/src/astro/config/processing.rs
#[derive(Debug, Clone, Introspect)]
#[config(type_id = "f20b71b9-625e-4252-a7a0-2d35a1174ef3", name = "Hyperbolic Stretch")]
pub(crate) struct HyperbolicStretchKnobs {       // default, range
    strength: f32,                               // 0.0,  0..=10
    local_intensity: f32,                        // 0.0, -5..=15
    symmetry_point: f32,                         // 0.0,  0..=1
    shadow_protection: f32,                      // 0.0,  0..=1, at most the symmetry point: checked by lumos
    highlight_protection: f32,                   // 1.0,  0..=1, at least the symmetry point: checked by lumos
    black_point: f32,                            // 0.0,  0..=1, 1 itself refused by lumos
    color: ColorMode,                            // ColorPreserving, as Stretch::default
}
impl From<&HyperbolicStretchKnobs> for Stretch   // StretchMethod::Ghs
// lens/src/astro/nodes/processing.rs: HYPERBOLIC_STRETCH_FUNC_ID = "0123d4af-6eeb-403c-b052-b2f3b65b46ce"
// lumos
pub enum StretchMethod { Auto { .. }, Ghs { .. } }   // Asinh gone
```

### Registration and fixtures

**LRA-5.** One form of a source image.

```rust
impl WarpResult { pub(crate) fn warp_into(&mut self, image: &LinearImage, warp: Warp<'_>, scratch: &WarpScratch) }
impl<'a> FrameSampler<'a> { fn new(method: SampleMethod, image: &'a LinearImage, flagged: Option<&'a FlaggedSources<'a>>) -> Self } // visibility as today
pub(crate) struct Blot<'a> { image: &'a LinearImage, /* the rest as is */ }
```

**LRA-6.** Each scratch holds what its own stage writes, so a drizzle is not charged for a warp's plane.

```rust
// flagged_sources.rs
pub(crate) struct FlagScratch { near: Option<Buffer2<u8>>, dilation: DilationScratch }
impl FlagScratch { pub(crate) const fn heap_bytes(source: USize2, workers: usize) -> usize } // source.pixel_count() + DilationScratch::heap_bytes(source, workers)
// resample/mod.rs
struct FrameScratch { sources: FlagScratch, output: Option<Buffer2<u8>> }                     // keep, output, finish
pub(crate) struct WarpScratch { rows: ScratchPool<RowScratch>, frames: ScratchPool<FrameScratch> }
impl WarpScratch { pub(crate) const fn heap_bytes(sizes: WarpSizes, workers: usize) -> usize } // FlagScratch::heap_bytes(sizes.source, workers) + sizes.output.pixel_count()
// blot.rs
impl BlotScratch { pub(crate) const fn heap_bytes(source: USize2, workers: usize) -> usize }
```

**LRB-3.** Tests build the polynomial that ships from its terms.

```rust
// sip/mod.rs, in the test-only `internals`
impl SipPolynomial {
    /// Terms `(p, q)` with their pixel coefficients about `origin`, at a normalization scale of 1.
    pub(crate) fn of_terms(origin: DVec2, order: SipOrder, terms: &[((usize, usize), DVec2)]) -> Self
}
// internals/synthetic/distortion.rs
impl RadialField { pub(crate) fn correction(&self) -> SipPolynomial } // (3,0) -> (k,0), (1,2) -> (k,0), (2,1) -> (0,k), (0,3) -> (0,k)
```

**LRB-4.** One enum for a failed fit.

```rust
// registration/error.rs
pub enum RegistrationError {
    // TooFewStars, TooFewUnsaturatedStars, InvalidStarPos, InvalidStarField, NoMatchingPatterns,
    // AccuracyTooLow, EveryModelFailed as they are
    /// The one model asked for did not fit.
    #[error(transparent)]
    Model(#[from] ModelFailure),
}
// final_fit/fit_catalogs.rs
pub(crate) fn fit(&self, seed: &WarpTransform, model: FitModel, radius: f64) -> Result<FinalFit, ModelFailure>
```

**LTI1, LTI2.** One source of random numbers, `common::Rng`, with the one normal draw.

```rust
// the end of crates/common/src/rng.rs
#[cfg(feature = "internals")]
pub(crate) mod internals {
    impl Rng {
        /// A draw of a unit normal, by Box-Muller from two draws of `unit_f64`.
        pub fn standard_normal(&mut self) -> f64 // sqrt(-2 ln(1 - u)) * cos(TAU * v), through Libm
    }
}
```

### Errors

**XDU-4, SCG-8, LDP2, LIO8.** The wrapper says where, `source` says why, and a variant that adds no words is transparent.

```rust
// lumos/src/pipeline/error.rs: same shape for the six; texts "star detection", "registration",
// "cosmic-ray rejection", "combine", "drizzle", "frame filter"
#[error("star detection")]
Detection(#[source] InvalidConfigField),

// lumos/src/stack_product/fits/error.rs
#[error("{}", path.display())]
Refused { path: PathBuf, #[source] refusal: ProductRefusal },

// lumos/src/io/error.rs. The derive has no #[error], so the hand-written Display stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ScientificRefusal { /* unchanged */ }
// LoadError; replaces the hand-written From<ScientificRefusal>
#[error("refused as scientific input")]
Refused(#[from] ScientificRefusal),
// RasterLoadError
#[error(transparent)]
Refused(ScientificRefusal),

// lumos/src/io/fits/error.rs
#[derive(Debug, Clone, PartialEq, Error)]
pub enum FitsRefusal { /* … */ XTransPattern(#[source] XTransPatternError) } // Display arm: "the X-Trans pattern"
// FitsLoadError; replaces the hand-written From<FitsRefusal>
#[error(transparent)]
Refused(#[from] FitsRefusal),
#[error(transparent)]
Scientific(ScientificRefusal),

// scenarium/src/graph/error.rs
#[error("node {node_id:?} does not resolve")]
Unresolved { node_id: NodeId, #[source] reason: Unresolved },
#[error("the binding on {port:?} is refused")]
RejectedBinding { port: InputPort, #[source] rejection: BindingRejection },
#[error("subscription {subscription:?} is refused")]
RejectedSubscription { subscription: Subscription, #[source] rejection: SubscriptionRejection },

// darkroom/src/core/edit/error.rs
#[error("new node does not resolve")]
UnresolvedNode { #[source] reason: Unresolved },
// Rejected and RejectedSubscription as scenarium's two

// libraw/src/error.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LibrawCode { /* unchanged, its Display kept */ }
#[error("LibRaw could not open the file")]
Open(#[source] LibrawCode),
// Unpack: "LibRaw could not unpack the sensor data"; Process: "LibRaw could not process the image"
```

## Ownership graph

Every line is the target; `(new)` marks what it adds, and what a line does not say is unchanged.

```text
main                                       crates/darkroom-app/src/main.rs
├─ owns the rayon pool `par-<idx>`, for the life of the process
└─ owns one front end: Window | McpWindow | McpHeadless

App                                        the frame thread owns it whole
├─ owns Session                            replaced whole with the document
│  ├─ owns OpenDocument
│  │  ├─ owns Document { GraphSet, views, layout, BTreeMap<CompoundId, CompoundSide { Option<Synced> (new) }> }
│  │  ├─ owns on_disk: Option<OnDisk { path, stamp }> (new)
│  │  └─ owns UndoHistory, revisions, the step buffer
│  ├─ owns MainWindow
│  │  ├─ owns BTreeMap<GraphId, GraphUi>
│  │  │  ├─ owns CanvasGeometry { PortLayer<K> { live, offsets } }
│  │  │  └─ owns Gestures ─ Grab { held_by (new) } ─ shared Rc<[DragStart]> with the frame's intent
│  │  └─ owns HashMap<ViewTarget, ImageViewer>
│  └─ owns dialog: Option<DocumentDialog> (new)   Discard | Conflict | Recover | Export | Replace
├─ owns RuntimeHost
│  ├─ owns RuntimeLibrary { Library, shared Arc<PreviewSink> → the preview func's lambda }
│  ├─ owns WorkerBridge
│  │  ├─ owns Worker { JoinHandle, shared Arc<Mailbox> → WorkerTask, each event task }
│  │  ├─ shared Arc<ReportMailbox> → the worker's callback
│  │  └─ owns runtime: Option<BgRuntime> (new)     joined, or abandoned after the patience
│  └─ owns Compiler, Option<DiskRoot>, runs_asked (new)
├─ owns RunState { PreviewStore, shared Arc<CompiledGraph> → the worker, reports }
├─ owns LibraryScanner { Option<Followed { folder, FolderWatch, Receiver<Landed> (bound: one scan) }> } (new)
├─ owns job: Option<FileJob> (new)         channel Receiver<JobResult> (one result); joined on drop
├─ owns recovery: Option<Recovery> (new)   at most one write in flight; None in a driven session
└─ owns Requests { DocumentQueue, VecDeque<AppCommand> }, StatusLog, Preferences, Dialogs, Themes

WorkerTask                                 a task on `darkroom-worker`, two threads
├─ shared Arc<Mailbox> { Mutex<Pending { BatchIntent { cleared, install, refresh (new) }, refreshing (new) }>, Notify }
├─ owns ReportSink                         shared Arc<dyn Fn>, with the StepReporter of the running node
├─ owns ExecEngine
│  ├─ shared Arc<CompiledGraph> with the host
│  ├─ owns RuntimeCache { a RuntimeSlot a node, DiskStore, PathIdentities }
│  ├─ owns Planner, RunSchedule
│  └─ owns Executor { a NodeRuntime a node ─ shared SharedAnyState with that node's event task }
│     └─ KeptModel<T> lies in the node's AnyState, and is moved out for a run (new)
├─ owns EventLoop: Off | Owed | Running(ActiveEventLoop ─ JoinSet, a task an armed event) (new)
└─ owns RunEpoch ─ channel watch::Sender<u64> → the event tasks

FolderWatch (new)                          one for the library, one a Watch Directory node
└─ channel Sender<Infallible> → thread `folder-watch`, which ends when it closes
   └─ owns Keeper
      ├─ owns Option<Armed { FolderId, RecommendedWatcher ─ notify's own thread }>
      ├─ shared Arc<dyn Fn()> on_change with notify's thread
      └─ shared Arc<AtomicBool> broken with notify's thread

SessionThread                              `mcp-session`, joined on drop; shared Arc with `mcp-server`
└─ owns Session ─ owns Driver
   ├─ owns the backend: a headless App, or a handle to the window's
   ├─ owns TempDir, copied: Vec<PathBuf> (new), RunWatch (new)
   └─ shared LogRing with the global logger
the reader and the writer
├─ channel sync_channel (bounded) → `mcp-session`
└─ shared Arc<Unanswered>, which the running job asks whether its caller still waits (new)

AlignStackRun<'a>                          a call on a blocking thread; borrows its config
├─ owns Registrar, Combiner, IngestRun, Option<CheckedDrizzle<'a>>
├─ owns DetectedLights ─ Vec<DetectedLight>, StorageTier
├─ owns FrameRegistrar ─ MasterGrid ─ WarpScratch { rows, frames: ScratchPool<FrameScratch> (new) }
├─ owns RegisteredSet ─ moved into MeasuredSet for the combine
└─ owns DrizzleStage ─ Drizzler, MaskScratch ─ BlotScratch, StackRejection
CalibrationMasters                         borrowed by the lights' workers
└─ PreparedFlat ─ shared Arc<FlatGain> with each calibrated light
```

What crosses a thread: owned values alone, but for the shared cases below. `FileJob` and
`recovery-write` get a document cloned on the frame, and give back a result that the frame applies.

### Threads

| Thread | Started by | Ends |
|---|---|---|
| `par-<idx>` | `main` | with the process |
| `darkroom-worker`, 2, and at most 2 blocking | `WorkerBridge` | joined on drop; abandoned when a node outlives the patience (XOW-1) |
| `preview` | `PreviewStore` | when its queue drops |
| `library-scan` | `LibraryScanner`, one at a time | after its one result |
| `folder-watch` (new), and notify's own | `FolderWatch` | when the watch drops |
| `resource-job` (new) | `FileJob` | joined on drop |
| `recovery-write` (new) | `Recovery`, one at a time | joined on drop |
| `mcp-server`, `mcp-reader`, `mcp-writer`, `mcp-session` | `darkroom-app` | as now: the session and the writer are joined |
| `slot-<idx>`, `lumos-prefetch`, `lumos-reader` | a scoped call | with the call |

The test in `darkroom-app` that holds the editor to its threads takes the new names.

### Every shared case

Searched in shipped code for `Rc`, `Arc`, `Weak`, `RefCell`, `Cell`, `Mutex`, `RwLock`, `OnceLock`,
`LazyLock`, atomics, `static`, `thread_local` and channels. There is no `Weak` and no `RwLock`. No
shipped path was found that holds two of these locks at once, but for the gain list below. Five
change, and the watch flags get one home.

| Where | Who holds it | Verdict |
|---|---|---|
| `darkroom-app/src/mcp/session_thread.rs:23`, a static map of panics | the process | **Replaced** by a `thread_local` of the thread's last panic: a hook takes no user data, and only the thread itself reads it (XOW-4) |
| `lens/src/astro/nodes/ml.rs:164`, `Arc<Mutex<T>>` | the node's state, the running op | **Replaced** by a move out of the state and back (LEN11) |
| `lumos/src/star_detection/labeling/union_find.rs:15`, atomics | the label workers | **Replaced** by one plain `UnionFind` a strip, as strips share no label (LSB3) |
| `scenarium` `EventStateGuard` over a `MutexGuard` | an event lambda | **Replaced** by the guard itself (SCD-9) |
| `imaginarium/src/gpu/gpu_image.rs:133`, a tokio `oneshot` | one read-back | **Replaced** by std's `sync_channel(1)`, as nothing awaits it (XDU-10) |
| `darkroom/src/core/shared_library/scanner.rs:28`, `Arc<AtomicBool>` | the watcher's callback, the scanner | Kept, set by `FolderWatch`: two threads, one coalesced fact (DCO2) |
| the same file, `:128`, `mpsc` | a scan, the scanner | Kept: one message from a thread that ends |
| `lens/src/fs_watch/mod.rs:38`, `Arc<Notify>` | the watch's callback, the state, a waiting event | Kept: three lifetimes, one permit |
| `common/src/cancel_token.rs:17`, `Arc<AtomicBool>` | the caller, each run body | Kept: a cancel crosses threads |
| `common/src/logging/log_ring.rs:15`, `Arc<Mutex<VecDeque>>` | the global logger, the driver | Kept: at most 200 lines |
| `common/src/par/mod.rs:136`, `:139`, `:204`; `par/per_worker.rs:23` | the workers of one call | Kept: they end with the call |
| `common/src/fs/mod.rs:257`, `fs/temp_dir.rs:52`, static `AtomicU64` | the process | Kept: a name must be new in the process |
| `scenarium` `Arc<AsyncLambda>` (`decl/func/func_lambda.rs:59`), `Arc<dyn Fn>` (`event_lambda.rs:12`, `:33`) | each clone of a func, the program, each event task | Kept: a fire outlives the call and must own its lambda |
| `scenarium/src/runtime/shared_any_state.rs:10`, `Arc<Mutex<AnyState>>` | a node's lambda and its event task | Kept: two tasks; the guard is not `Send`, so none is held over an await |
| `scenarium/src/data/dynamic_value.rs:40`, `Arc<dyn CustomValue>` | the cache, inputs, previews | Kept: large values that never change |
| `scenarium` codecs: `data/codec/mod.rs:31`, `:38`, `data_type/custom_type.rs:18`, `library/mod.rs:72`, `compiled_graph.rs:115`, `blob_target/mod.rs:66`, `:86`, `:134` | the library, the program, blocking jobs | Kept: moved into `'static` jobs |
| `Arc<CompiledGraph>`: `exec/engine/mod.rs:36`, `worker/protocol.rs:16`, `:38`, `batch_intent/mod.rs:14`; `runtime_host/mod.rs:77`, `run_state/mod.rs:203` | the host, the worker | Kept: one program that never changes, read on two threads |
| `Arc<Mailbox>`: `worker/mod.rs:30`, `worker_task/mod.rs:82`, `active_event_loop/mod.rs:27`; its `Mutex<Pending>` and `Notify` | the host, the task, each event task | Kept: they end in no fixed order; posts are merged, so it is bounded |
| `worker/run_epoch.rs:9`, `watch`; `protocol.rs:92`, `batch_intent/mod.rs:50`, `oneshot` | the task, its waiters | Kept: one writer; one reply |
| `worker/run_summary/mod.rs:29`, `Arc<RunSummary>` | the publisher, the last report | Kept: `get_mut` gives the buffer back |
| `graph/node/special/run_sinks.rs:21`, static `LazyLock<Func>` | the process | Kept: never changes, and cannot be `const` |
| `darkroom/src/core/wake.rs:8`, `Arc<dyn Fn()>` | the worker, the watch, the preview thread | Kept: it keeps the window's type out of `core` |
| `darkroom/src/core/preview_sink/mod.rs:31`, `Mutex<HashMap>`, its `Arc` at `runtime_library.rs:19` | a lambda, the editor | Kept: the latest value of each node |
| `darkroom/src/core/worker_bridge/mod.rs:47`, `Arc<ReportMailbox>`, its `Mutex<Pending>` | the worker's callback, the editor | Kept: reports are merged, which a channel cannot do |
| `darkroom/src/gui/app/quit_flag.rs:12`, `gui/dialogs/mod.rs:47`, `Arc<AtomicBool>` | the app, the driver; the dialog thread | Kept: one bit across threads |
| `darkroom/src/gui/state/preview_store/job_queue.rs:13`, `Mutex` and `Condvar`; `preview_converter.rs:103`, `mpsc` | the store, the `preview` thread | Kept: one job a card, and no more results than jobs |
| `darkroom/src/gui/state/preview_store/error.rs:27`, `Arc<DisplayStretchError>` | the store, each viewer | Kept: cloned a frame, and its source is not `Clone` |
| `Rc<[DragStart]>`: `graph_intent/mod.rs:101`, `group_drag/mod.rs:44`, `preview_drag/mod.rs:61`, `tie_widget.rs:217` | a gesture, its frame's intent | Kept: the intent waits in the queue, and a copy would allocate on each frame |
| `darkroom/src/platform/macos/open_files.rs:30`, thread-local `RefCell` | the main thread | Kept: a system callback takes no user data |
| `darkroom-app/src/mcp/session_thread.rs:111`, `:112`, `:151`, `mod.rs:64`, `server_end.rs:38`, `connection.rs:59`, `sync_channel` | two threads each | Kept: all bounded |
| `darkroom-app/src/mcp/connection.rs:60`, `:100`, `:115`, two `Mutex`es, a `Condvar`, `Arc<Unanswered>` | the reader, the writer, each permit | Kept: the locks never nest |
| `darkroom-app/src/mcp/mod.rs:73`, `Arc<SessionThread>` | `main`, `mcp-server` | Kept: either may end it |
| `lumos/src/scratch_pool/mod.rs:86`, `:177`, `Arc<Mutex<Shelf>>` | the pool, each lease | Kept: a lease outlives its stage |
| `Arc<FlatGain>`: `shared_gains.rs:13`, `frame_gain.rs:13`, `stored_gain.rs:22`, `prepared_flat/mod.rs:32`; `flat_gain/mod.rs:46`, `OnceLock` | each frame under one flat | Kept: one plane for many frames, and its digest once |
| `lumos/src/ingest/file_set.rs:39`, `:56`, `ingest/frame_intake.rs:42`, `frame_store/run_scratch.rs:23` | parallel loads | Kept: a cell a frame |
| `lumos/src/frame_store/decode_cache/mod.rs:56`, `Mutex<Vec<GainKey>>` | parallel decodes | Kept: held over one gain's write, which takes no other lock |
| `lumos/src/progress/progress_callback/mod.rs:13`, `Arc<dyn Fn>`, `stage_counter/mod.rs:20` | the caller, each run | Kept: called from the threads of a stack |
| `lumos/src/math/lanczos/lanczos_lut.rs:30`, `math/pixel_quadrature/mod.rs:153`, static `OnceLock` | the process | Kept: tables of constants |
| `lens/src/config_node.rs:65`, `Arc<[FieldKind]>` | a lambda, each run of it | Kept: the future is `'static` |
| `libraw/src/libraw.rs:43`, `AtomicBool` | LibRaw's threads | Kept: a C callback; its place in memory is fixed by LRS3 |
| `imaginarium/src/gpu/mod.rs:31`, `OnceLock`; `gpu_image.rs:231`, `AtomicBool` | the GPU handle; one read-back | Kept |

## Call graph

One tree an entry point. `[I/O]` marks a read or a write, `[hot]` work per frame, per node of a run or
per pixel, and `→ E` the error a call can return. No target function allocates on a warm frame.

```text
App::record(ui)                                                     gui/app             [hot]
├─ sweep(ui)
│  ├─ LibraryScanner::follow(folder), poll() -> Option<&SharedLibrary>    a compare and a try_recv
│  │  └─ on a change: thread library-scan: scan [I/O] -> Landed { SharedLibrary { problems }, FolderWatch }
│  ├─ WorkerBridge::drain(&mut reports, &mut published) -> u64
│  ├─ RunState::apply_reports()
│  └─ FileJob::poll(), Recovery::tick(..) -> Option<Duration>              the write is off the frame [I/O]
├─ run_commands()                                                   after each stage that can land an edit
├─ Session::input(ui, stage) | Session::settle(ui, stage)
│  └─ GraphUi::input                                                a visible pane      [hot]
│     ├─ CameraGesture::input(..) -> Viewport
│     ├─ Gestures::input(.., GraphCtx::with_camera(camera)) -> intents on Requests
│     └─ CanvasGeometry::rebuild
├─ record_dialog(ui) -> DiscardPrompt | ConflictPrompt | RecoverPrompt | ExportDialog | ReplaceDialog
│  └─ ConfirmDialog::show(..) -> Option<T>
├─ Session::record(ui, stage, parts)                                                    [hot]
│  └─ GraphUi::record ─ NodeUi::draw_all(held), draw_committed(key, ..)
├─ Requests::spend_relayout(ui)
└─ spend_run() ─ RuntimeHost::run_previews(document, shown)

DocumentRequest::Plan { graph, plan }                               core/edit
└─ OpenDocument::commit
   └─ Plan::commit(document, library, &mut steps)                   → IntentError, the document put back
      ├─ CompoundIntent::commit(..)
      │  ├─ GraphSet::admit_definitions(..)                         → PlacementRejection
      │  └─ GraphSet::plan_interface(..) -> WiringChange { defaults }
      └─ GraphIntent::commit(..)                                    → IntentError
Collapse, Expand, Duplicate, Paste, Place, Update, Make Unique      each builds one Plan
└─ Entered::parse(carried, library, manifest) -> Entered, for what comes from a clip or a file
   └─ Entered::bring_into(document) -> BroughtIn

App::load_document(path)
└─ OpenDocument::load(path)                                         → DocumentLoadError
   ├─ io::document::absolute_path(path) [I/O]                       → io::Error
   ├─ io::document::load(path) -> Loaded { document, manifest, refused, stamp } [I/O]
   │  └─ resources::unpack ─ Staged::read(..) [I/O], Staged::commit(..) [I/O]   deletes nothing
   └─ Document::reconcile(library) -> LoadReport
App::save_document(overwrite)
└─ OpenDocument::save_to(path, overwrite) -> SaveReport             → DocumentSaveError
   └─ io::document::save(document, path, replace)
      ├─ resources::bundle(document, path, extra) -> Bundle [I/O: the archives' lists]
      └─ common::fs::publish(path, Durable, ..) [I/O]
         ├─ link_target(path), DocumentFormat::write(file, ron, files, cancel)
         ├─ the compare with `Replace::Unchanged(stamp)`            → ChangedOnDisk
         └─ platform::sync(file), rename, platform::sync_parent(folder)
App::publish(compound)
└─ shared_library::publish(Publish, library) -> Vec<(CompoundId, CompoundDigest)> [I/O]  → PublishError
Pack Resources, Export
├─ pack::sources(document, library, root) -> Vec<PathBuf>           on the frame
├─ thread resource-job: pack::copy_all(sources, root, job) -> Copies [I/O]     → PackError
└─ pack::repointed(document, library, copies) -> Vec<PackedInput>   on the frame, one undo entry

RuntimeHost::run_once(document, shown) | run_node | start_event_loop
├─ compile_for_run(document, shown) -> RunProgram                   on the frame thread
├─ WorkerBridge::install_for_run(compiled, unshown)                 → WorkerExited
└─ Worker::send(RunNodes | RefreshNodes)                            → WorkerExited
WorkerTask::run()                                                   scenarium/worker
├─ next_batch() -> BatchIntent
├─ apply_intent()
│  ├─ ExecEngine::clear(), then install(compiled)
│  ├─ evict_cache, flush_cache [I/O]
│  └─ execute(for_intent(&intent, &event_loop))
│     └─ ExecEngine::execute(seeds) -> ExecOutcome                                      [hot]
│        ├─ Planner::plan
│        ├─ RuntimeCache::prepare ─ PathIdentities::walk_queued [I/O]
│        ├─ resolve::sweep ─ node_digest(FuncRef { id, revision, signature }, ..)
│        └─ Executor::run ─ a node: serve_reuse [I/O] | serve_twin | needs_invoke ─ invoke_node ─ store [I/O]
└─ RunEpoch::advance()
Worker::cancel() | cancel_refresh()                                 Mailbox, under its one lock

Driver::act(steps) -> ActReport                                     driver              → DriverError
├─ RunWatch::note(app.run_counts())
├─ locator: Region, EditorTarget -> CanvasPoint; reaches(widgets, at, own)              → LocateError
└─ Dialogs::drop_unanswered() -> usize
Driver::wait_run(timeout, given_up)                                 → NoRun | RunTimeout | GivenUp

quit
└─ WorkerBridge::drop ─ Worker::exit(patience)                      → ExitError
   └─ BgRuntime drops and joins, or BgRuntime::abandon()

Stack Lights                                                        lens → lumos        [I/O, hot]
├─ LoadCtx::cfa ─ FitsFile | raw ─ header_text, DomainRecord::read                       → ImageError
├─ CalibrationMasters::calibrate ─ CfaImage::mark_repaired(cause, idxs)                  → CalibrationError
├─ LinearImage from the demosaic ─ DemosaicProvenance::bound_reach()
├─ StarDetector::detect ─ BitBuffer2::erode_square, Labeler ─ UnionFind
├─ ReferenceCatalog::register ─ ModelSearch::fit ─ FitCatalogs::fit                      → ModelFailure
├─ MasterGrid::warp_into ─ WarpResult::warp_into(&LinearImage, warp, scratch)
├─ Combiner::combine                                                                     → StackError
│  ├─ StoredSet::domain(), BgFit::fit(size, idxs, differences, read)
│  └─ LaneReducer::first, settle ─ ChunkGather::mean_holds_bound | median_holds_bound
└─ CheckedDrizzle::after ─ StackRejection::against(bands, stack, dispersion), OutlierMask::of
Build Masters
└─ MastersRequest::build(cancel) -> BuiltMasters { masters, cache_failures }               → MasterBuildError
   └─ SourceDirCache::load | store ─ MasterKey::of_file [I/O], write_master_fits [I/O]   → CacheError
```

`BgFit` is `BackgroundFit` after the last batch's rename (XDU-13).

## Module layout

What moves or is new; every other file keeps what it holds. Paths are under each crate's `src/`.

| Crate | File | Holds |
|---|---|---|
| `common` | `fs/folder_watch.rs` (new) | `FolderWatch`, `WatchDepth`, `FolderWatchError`, private `Keeper`, `Armed`, `FolderId`; `fs::watcher` goes |
| | `platform/{mod,unix,macos,windows}.rs`, `platform/linux/mod.rs` | `sync`, `sync_parent`, each system's own |
| `scenarium` | `graph/graph_set/set_edit.rs` (new) | `SetEdit`, `NodeEdit` |
| | `runtime/node_step.rs` (new) | `NodeStep`, `StepReporter`, `StepSink` |
| | `exec/executor/exec_frame.rs`, `exec/executor/remaining_reads.rs` (new, a move) | `ExecFrame`; `RemainingOutputReads` |
| `imaginarium` | `error/mod.rs` | `DescError::check_size`, `CodecError::Write`, `CodecError::Jpeg` |
| | `codec/jpeg_quality.rs` (new) | `JpegQuality`, `JpegQualityError` |
| `lumos` | `bit_buffer2/erosion.rs` (new) | `BitBuffer2::erode_square` |
| | `io/header_text.rs`, `io/fits/metadata/demosaic_keywords.rs` (new) | `header_text`; `DemosaicRecord` |
| | `registration/resample/warp_extent.rs` (new, a move) | `WarpExtent`, `WarpSizes` |
| | `calibration/calibration_masters/{bundle,master_stack,master_build}/tests.rs` (a move) | the tests of each |
| | `internals/synthetic/stars.rs` (new, a move) | the test builder of `Star` |
| `lens` | `choice.rs` (from `astro/config/`) | `Choice` |
| `darkroom` | `core/document/sync_state.rs` (new) | `Synced`, `SyncState` |
| | `core/document/touched.rs` (new, a move) | `Touched`, out of `core/edit` |
| | `core/edit/plan.rs` (new) | `Plan`, `PlannedEdit` |
| | `core/io/document/file_stamp.rs`, `file_job.rs` (new) | `FileStamp`; `FileJob`, `JobProgress`, `JobResult` |
| | `core/io/document/resources/{resource_name,hashed_copy,staged,bundle}.rs` (new) | one type each, out of `resources/mod.rs` |
| | `core/io/recovery/mod.rs` (new) | `Recovery`, `RecoveryFile` |
| | `core/io/recovery/left_behind.rs` (new) | `LeftBehind` |
| | `core/shared_library/publish.rs` (new) | `Publish`, `PublishError` |
| | `gui/app/{document_dialog,confirm_dialog,conflict_dialog,recover_dialog}.rs` (new) | the dialogs of one document and their shared frame |
| | `gui/app/tests.rs` (a move) | the tests of `App` |
| | `gui/format/` (from `gui/widgets/format/`, a move) | text of numbers and sizes |
| | `driver/run_watch.rs` (new) | `RunCounts`, `RunWatch` |

```text
crates, unchanged
darkroom-app → darkroom, common
darkroom     → lens, scenarium, imaginarium, libraw, common
lens         → lumos, scenarium, imaginarium, common
lumos        → imaginarium, libraw, simd, common
imaginarium  → simd, common
scenarium, libraw → common → common-derive

darkroom     platform ← core ← gui ← driver                       held by a test (XOW-6)
core         document ← edit ← open_document                      `Touched` moves down (XOW-7)
gui          format ← state ← theme ← frame ← graph_ctx ← command ← widgets ← pane ← main_window ← app
```

Two cycles go. `core/document` and `core/edit` import each other for one type, `Touched`. `widgets`,
`command` and `graph_ctx` of `gui` form one through `widgets::format`, which reads no widget. The
rest, a parent and its children or a type and its satellites, stay.

## Decisions

Each choice, what was refused and why.

### Documents and edits

- **Edits that depend on each other are one `Plan`, tried on a document that can be put back.** The
  clone costs one click, as a paste already pays. Refused: asking each edit first whether it would
  land, which repeats every rule; undoing the steps already taken, whose own refusals would need an
  answer. (DED1)
- **A copy keeps what the target graph refuses, as a ghost.** The document already keeps ghosts at a
  load, for the same reason: what a person made is not dropped in silence. Refused: leaving it out and
  counting it. (DED2, DED5)
- **An open and a scan never delete an unpacked file.** Another document may name it. The cost is
  stale bytes in the `-resources` folder, which Go's module cache accepts too, cleared by an explicit
  command alone ([`go clean -modcache`](https://go.dev/ref/mod#go-clean-modcache)). (DCO4)
- **A save compares length and modification time with what it opened, and asks.** VS Code compares the
  same two ([`etag`](https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/common/files.ts)),
  and Vim asks as well ([editing](https://vimhelp.org/editing.txt.html)). Refused: the whole
  `FileIdentity`, whose change time moves with a tag or a permission; the content's hash, a read of the
  whole file at each save. (DCO5)
- **A dialog's default button is its last, and never destroys what the person did not ask to lose.** So a
  conflict defaults to Save As, which keeps both versions. The default stands on the trailing side and
  Cancel on the leading one, as Apple's
  [guidelines](https://developer.apple.com/design/human-interface-guidelines/alerts) have it. Refused:
  Overwrite as the default, one Return from losing the other version. (XDU-8, DCO5)
- **An archive's entries are copied as they lie, compressed.** Refused: a save on another thread;
  appending to the live file, which is no atomic replace. (DCO10)
- **A copy of a definition remembers two digests, the library's and its own.** Refused: one digest,
  which must stand for two forms; a digest over paths mapped to one form, which moves on Save As. (DED6)
- **A name is given an extension, never relieved of one it does not know.** Blender does so, as
  "Removing *any* extension may remove part of the user defined name"
  ([`do_ensure_image_extension`](https://github.com/blender/blender/blob/main/source/blender/blenkernel/intern/image_format.cc)).
  (DPW5)
- **An instance takes the default of an input its interface gains**, at a person's edit and at a library
  update alike, so exposing an input changes no result and a value already set stays. Blender builds a
  socket a group gains on each placed node, with its declared default
  ([`refresh_node_socket`](https://github.com/blender/blender/blob/main/source/blender/nodes/intern/node_socket.cc)).
  Refused: at an update alone, which leaves the same hole in a person's own edit; never. (SCG-5)
- **Each pick is declared by the one derive, and saved under its `snake_case` name.** Three picks change
  their saved name with it, in the same release as the other changes of the document, and no migration is
  written. Refused: an attribute that keeps the three old names, a second spelling for good; the lists
  written by hand, where a variant can be missed. (XDU-6)

### Files and folders

- **A publication writes the file a link names.** Qt's `QSaveFile` resolves the chain too
  ([source](https://github.com/qt/qtbase/blob/dev/src/corelib/io/qsavefile.cpp)). Refused: replacing
  the link, which parts the two files with no word. (COM2)
- **A sync falls back only on the errors that say "not offered here".** Go falls back to `fsync` on
  `ENOTSUP` ([source](https://github.com/golang/go/blob/master/src/internal/poll/fd_fsync_darwin.go)),
  and PostgreSQL passes over a folder it may not open or sync
  ([`fsync_fname`](https://github.com/postgres/postgres/blob/master/src/common/file_utils.c)). Refused:
  passing over every error, which would call a lost write a save. (COM1)
- **One `FolderWatch` in `common`, over the `notify` it already uses.** It keeps the events that change
  content, and looks at the folder's identity every 5 s, as VS Code does for a path that is gone
  ([5007 ms](https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/node/watcher/baseWatcher.ts)).
  Refused: a filter at each caller, which is what there is; polling alone, which reads the disk for
  ever; watching the parent folder, which may be large or not readable. (DCO2)
- **Windows plans a run on what the process can still commit**, the least of the free memory and
  [`ullAvailPageFile`](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/ns-sysinfoapi-memorystatusex).
  (COM3)
- **Unsaved work has a recovery copy, beside the preferences, offered at the next start.** The project
  file changes at a save alone. [Blender](https://docs.blender.org/manual/en/4.2/troubleshooting/recover.html)
  and [Krita](https://docs.krita.org/en/user_manual/autosave.html) keep one too; Blender writes every two
  minutes, and here it is at most every 30 s, as a graph is small and written off the frame. Refused:
  saving the project as it is edited, which takes the meaning from Save; nothing. (DCO14)

### Runs

- **The worker's mailbox tells a refresh from an asked run.** The editor hears of a run after it
  started, so it cannot. Refused: a run's origin kept in `RunState`. (DAS6)
- **An event loop is `Off`, `Owed` or `Running`.** Refused: reading it off the running tasks, which a
  cancel takes away. (SCE-1)
- **A periodic event keeps to its schedule and skips what it missed**, near tokio's
  [`MissedTickBehavior::Skip`](https://docs.rs/tokio/latest/tokio/time/enum.MissedTickBehavior.html).
  Refused: catching up in a burst. (SCD-5)
- **Quitting abandons the worker's runtime after its patience.** Refused: joining a node that does not
  return; ending the process on the spot, while the GPU device and the store are being closed. (XOW-1)
- **A node's key holds a revision its developer raises**, as Dagster's
  [`code_version`](https://dagster.io/docs/guides/build/assets/asset-versioning-and-caching), and a test
  over the output of each cached node fails where the output moved and the revision did not. The two nodes
  that need a model file are named there as unguarded. Refused: a fingerprint of the whole build, which
  discards every saved stack at each update, as [ccache](https://ccache.dev/manual/latest.html) does for
  its compiler; a new id for each change, against the rule that a shipped id stays. (SCA1)
- **An edit replaces the refresh of the previews and never a run a person asked for.** That run ends on the
  graph it started on, and the refresh follows, as ComfyUI's run on change waits for its queue
  ([source](https://github.com/Comfy-Org/ComfyUI_frontend/blob/main/src/platform/queue/runtime/legacyAutoQueue.ts)).
  Refused: stopping it and starting it again on the new graph, which loses the node in progress at each
  edit. (DAS6)
- **A long node reports its steps, and its footer shows the last.** The report names the node it is of and is
  dropped once that node no longer runs. ComfyUI's
  [`progress`](https://docs.comfy.org/development/comfyui-server/comms_messages) message carries the same: a
  node, a value and a maximum. Refused: deleting lumos's count, which leaves a stack of many minutes a bare
  timer; a time to the end, which no stage can state, as its steps are not equally long. (XOW-5)

### The editor and its driver

- **The open document's dialog lies in `Session`.** Replacing the document drops it. Refused: resetting
  each dialog at each swap, which the next dialog forgets. (DAS2)
- **A drag keeps the pressed place in the graph's own units**, as React Flow does
  ([XYDrag](https://github.com/xyflow/xyflow/blob/main/packages/system/src/xydrag/XYDrag.ts)). (DGE2)
- **A slanted tie is pressed through squares along it.** Refused: a turned press area, which palantir
  does not offer, and whose public API would have to grow for one caller. (DND5)
- **A tool refuses an argument it does not know.** serde skips one by default
  ([`deny_unknown_fields`](https://serde.rs/container-attrs.html#deny_unknown_fields)), so a slip of
  spelling reads as success. (DAP-2)
- **The packages state the oldest macOS their parts run on**, through one value that cargo reads
  ([`[env]`](https://doc.rust-lang.org/cargo/reference/config.html#env)). (DAP-9)
- **A session that died beside a window answers each call with the reason**, and the window and its unsaved
  work stay. Refused: closing the output, which the
  [protocol](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle) allows but which tells
  the client no reason; ending the process, and the person's work with it. (DAP-4)

### Images and lumos

- **`AffineWarp`'s steps act in the order they are called, about the center**, as CSS applies its
  translate, rotate and scale about the origin it is given
  ([current transformation matrix](https://drafts.csswg.org/css-transforms-2/#ctm)). (LEN1)
- **A flag is of the value stored beside it.** A step that replaces the value drops its bound flags, and
  one that spreads a value states how far. Refused: the raw fact kept on the mosaic, which six readers
  must then remember to leave out. (LCA-1, LSA1, LSA3, LKA-1)
- **A light's background is fitted with a plane where a quadratic would reach outside its data**, told by
  the leverage of the pixels it is applied to, the usual sign of hidden extrapolation
  ([JMP](https://jmp.com/support/help/en/16.0/jmp/extrapolation-control-metrics.shtml)). Montage
  corrects each image of a mosaic by a plane
  ([mBackground](https://irsa.ipac.caltech.edu/Montage/docs/mBackground.html)). Refused: a plane
  always, which leaves the gradient of a full overlap; an offset alone. (LKB1)
- **A fill takes no part in a statistic or a filter, and keeps its value.** (LOP1, LOP2)
- **A lumos record in a FITS header holds only while the scale beside it is the one lumos wrote.**
  Refused: trusting it always; dropping it whenever a checksum fails, as many programs write none.
  (LIO1)
- **A kept master states its own key in its header.** Refused: a second file beside it, which a crash
  can part from it; the identity of the file, which a copy to another disk changes. (LEN2)
- **`CfaImage::green_proxy` goes.** Only tests call it, and no document keeps it. Refused: keeping it for a
  library user the project does not have, a path no pipeline result holds. (LIM4)
- **Every error names its cause in `source` alone**, the rule `AGENTS.md` already states. A type that
  serves as a cause implements `Error`. (XDU-4)
- **A kept master lies in a `masters` folder inside the folder of its frames**, where "select all" does not
  reach it and it travels with them. Refused: beside the folders of frames, as Siril's scripts lay it out
  ([script](https://gitlab.com/free-astro/siril/-/blob/master/scripts/OSC_Preprocessing.ssf)), where darks
  of two exposures under one parent replace each other's master; a hidden folder, whose files are hard to
  find and to delete; beside the frames, as before. (LEN2)
- **The generalized hyperbolic stretch is a node of its own, "Hyperbolic Stretch"**, with the parameters and
  defaults of [Siril's `ghs`](https://siril.readthedocs.io/en/stable/processing/stretching.html). A new one
  has a strength of 0 and leaves the image as it is, as no strength fits every image. Refused: a method of
  Auto Stretch, whose inputs would then mean nothing for half its picks; the curve kept with no node;
  deleting it. (LOP7)
- **A float FITS that does not state its full scale is refused until a person states it**, in an optional
  `Full Scale` input that the message names. Refused: dividing what passes 10 by 65,535, as Siril does, which
  reads a 14-bit or a 32-bit scale wrong with no word; a guess in the preview alone, which leaves a master
  and a stack with no answer. (LIO6)
- **A JPEG decodes through `zune-jpeg` itself, and a cut one is refused**, as
  [Pillow](https://pillow.readthedocs.io/en/stable/reference/ImageFile.html) refuses it by default. The
  crate is the decoder `image` uses already, so nothing new is compiled. Refused: `image`'s own decoder,
  which fills the missing rows with gray and offers no way to tell. (IMG5)
- **Save Image takes the JPEG quality as an input**, a whole number from 1 to 100 that starts at 85,
  [GIMP's](https://docs.gimp.org/3.2/en/file-jpeg-export.html) default. It says that a PNG and a TIFF, which
  are lossless, do not read it. A caller with no person to ask takes the same 85. Refused: a fixed quality,
  85 or [Pillow's](https://pillow.readthedocs.io/en/stable/handbook/image-file-formats.html) 75, which
  nobody can change; a raster format that carries its quality, as the quality is known before the path is and
  the format after. (IMG9)

### What saved files go through

No migration is written, as `AGENTS.md` says. All of it in one place:

- **A project**: a compound's `synced` becomes a pair and its digest covers events and the trigger, so a
  project with a shared compound saved before does not open until that field is written anew (DED6,
  SCG-3). The detection preset gains `default` (LEN5). The picks of Blend, Brightness /
  Contrast and Preview are saved in lower case (XDU-6): an older project opens and reports them, the first
  two need theirs made again, and a Preview shows Linear.
  Save Image gains Quality (IMG9), and the three loading nodes an optional Full Scale (LIO6): a project saved
  before opens, with the default of the first.
- **A recovery copy**: a new file, beside the preferences, that no other version has to read (DCO14).
- **A kept master**: it lies in `masters/` and states its key; those kept beside the frames stay there, no
  longer read (LEN2).
- **A clip**: its header states the new form (DED6).
- **A bundled project**: entries carry a ZIP64 record; an older one still opens (DCO15).
- **lumos's FITS files**: one raise of each format version, so masters, stacks and bundles written before
  are refused with a message and made again (LIO1, LIO4, LIO10, LIO11).
- **The cache on disk**: computed once more (SCA1).

# Part 2: Plan

The batches run in this order, most impactful first, each after what it needs. Each leaves the build
and the tests green, and ends with the gate of `AGENTS.md`; one that touches `simd` also runs
`cargo lint-x86` or `cargo lint-aarch64`, one that touches lumos's results `cargo real-data`, and one
that touches `fits-well` that folder's own gate. Items that an item *needs* land before it or with
it. Whoever addresses an item deletes it.

- **A test that states numbers states hand-derived ones.** Where the first run disagrees, the number
  is derived again and not pasted from the output.
- **A decision an item makes goes to the `AGENTS.md` of its crate in the same commit**, and the
  sample document is written anew once, with DED6, SCG-3 and XDU-6.
- **A line number is where the code stood at `8769c877c`**; a batch before may have moved it.

## Batch 1: Measure first

Files: `docs/PERF.md`, and a test or bench where an item adds one.

Each run settles a point that reading alone cannot. Run one bench at a time, with no build beside it. The results go to `docs/PERF.md`, and the item named is then done, changed or dropped.

- [ ] **M1: A canvas of 1,000 nodes.** *measurement*
  - **Run:** Add the document of 1,000 nodes and 2,000 wires to the session bench, 10 nodes on screen, with `cpu/pan` and `cpu/cached` as `integration` cases, and record both.
  - **Decides:** DND6 and DND7 are dropped, but for the dead field, where they would save under 0.1 ms a frame.

- [ ] **M2: Whole files in a frame.** *measurement*
  - **Run:** Time the frame that runs Pack Resources on 100 files of 50 MiB, in a release build, and `document::save` of 1 GiB of FITS files, a first and a second time.
  - **Decides:** A frame under 100 ms refutes DAS13. The saves are the "before" of DCO10.

- [ ] **M3: Detection on X-Trans frames.** *measurement*
  - **Run:** Run `cargo real-data` on the X-Trans set and keep the stars kept, the matched pairs and the rms of the final fit.
  - **Decides:** LSA2 lands only with no loss in any of the three.

- [ ] **M4: The noise estimate's share of a detection.** *measurement*
  - **Run:** `cargo bench-all -- 'noise/frame/mrs_estimate'`, then `'integration/detect/typical'`.
  - **Decides:** LSA7 lands where the first is about 10 % of the second or more.

- [ ] **M5: The "before" of five lumos changes.** *measurement*
  - **Run:** Record the RCD demosaic of a flagged mosaic (a new case, see LIM2), labeling, `integration/warp/lanczos3`, `registration/final_fit/similarity_sip`, and the wall time of each test over 1 s.
  - **Decides:** LIM2 needs a gain of 5 %. LSB3 may cost 4 %. LRA-7 and LRA-12 must beat the 6 to 10 % of noise `docs/PERF.md` records. LRB-2 and LRA-3 only note theirs. Never run the `warp_pipeline` bench here: it can take all memory.

- [ ] **M6: `min_positive` and Blend.** *measurement*
  - **Run:** On aarch64: `cargo bench -p imaginarium --bench imaginarium --features internals -- 'atomic/(contrast_brightness|blend)/cpu/.*f32'`.
  - **Decides:** SIM2 gives the op its callers back for a gain over 4 %, else deletes it. The same figures are the "before" of LEN12.

- [ ] **M7: A star's core the clip kept in part.** *measurement*
  - **Run:** Drizzle ten synthetic frames in which three hold a clipped core, and compare the core's flux with the unclipped one.
  - **Decides:** Step 2 of LKA-1 lands where the flux holds to 0.1 %.

- [ ] **M8: Two costs on real frames.** *measurement*
  - **Run:** `cargo real-data`: one stack with each detection preset, and the load of one uncompressed RAW with the pixel store zeroed.
  - **Decides:** The first is noted for LEN5. A load more than a few percent slower drops part (a) of LRS2.

- [ ] **M9: What other systems answer.** *measurement*
  - **Run:** Start the packaged app on a macOS from 11 to 13.3. Save to a network share on macOS and keep the error number. Point the library folder at a watched folder on Linux and count the scans in a minute.
  - **Decides:** The first shows whether DAP-9 is a crash or only a wrong claim; the second, that COM1's three numbers are all; the third, the loop DCO2 ends. None holds up its fix.

## Batch 2: Edits that hold together

Files: `darkroom`: `core/clip`, `core/document`, `core/edit`, `core/open_document`, `gui/app`, `gui/command`, `gui/frame`, `gui/pane`; `scenarium`: `decl/value_domain`, `graph`, `library`.

The panics a person can reach with a menu command are here.

- [ ] **DED1, DAS1: A list of dependent edits commits one by one, so a refused first edit lets the rest run: Duplicate or Expand of tied nodes in a locked compound panics, and a refused Collapse or Make Unique leaves half its work.** *bug, crash*
  - **Where:** crates/darkroom/src/core/open_document/mod.rs:177-280; crates/darkroom/src/core/edit/document_request.rs:30; crates/darkroom/src/core/edit/document_queue.rs:35,80; crates/darkroom/src/core/edit/collapse/mod.rs:51-69,88-89; crates/darkroom/src/core/edit/make_unique.rs:55-75; crates/darkroom/src/core/clip/mod.rs:137-206; crates/darkroom/src/gui/command/mod.rs:462-471,604; crates/darkroom/src/gui/app/mod.rs:840-850; crates/darkroom/src/gui/pane/graph_ui/pane_header.rs:276-300; crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/mod.rs:201-209; crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:196-204; crates/darkroom/src/gui/pane/graph_ui/node_ui/port_row/mod.rs:499,764
  - **Defect:** graph_intent/mod.rs:714-718 refuses only intents whose `writes_graph` is true (670-689), and `TieWires` is not one; with its nodes refused, `insert_routes` (838-867) returns the malformed `WireAbsent`, and open_document/mod.rs:265 panics in every build (release is `panic = "abort"`, Cargo.toml:200).
    `Duplicate` and `Expand` have no read-only check; `Collapse` has one but not for depth: its removals land, then the instance is refused `TooDeep`.
    A later `SetInput` to an absent node is stale and harmless; `SetSelection` still clears the selection.
  - **Who meets it:** any person who duplicates (or expands an instance of) tied nodes in a locked or followed compound; who collapses at the nesting limit; who makes unique, or places a library compound, in a graph that refuses it
  - **Target:** new file `crates/darkroom/src/core/edit/plan.rs`. It restores a clone and does not revert the steps in reverse, as `prune_views` closes tabs and clears `through`, the active preview and the active graph, and no step records that.
    (Declared in the proposal.)
    Rule: `OpenDocument::commit` answers a refused plan with `facts.refused` and folds no signal of it; a malformed one panics as now. The clone costs one click, as `Paste::check` already pays; no plan is raised per frame.
    Sent as a plan: Duplicate, Duplicate with Wires, Expand, Collapse, Make Unique, a palette pick (its library compounds, the node, its wire), Paste, a port exposed on a boundary (interface + wire), Add Preview from the menu, "Move to" of a ghost, and each `CompoundIntent::Update` as a plan of one (it lands several steps). `extend_graph` stays for independent edits: Delete, the breaker, Remove Ghosts, clearing an output's consumers.
    `Clip::paste` builds the `Plan` and commits a clone of it to a clone of the document, so a clip that does not fit still refuses at the raise; `CompoundIntent`, `Update` and `Carried` derive `Clone`. The read-only checks of `collapse` (with `CollapseRefusal::ReadOnly`) and `MakeUnique::placed` go: the gate and DAS4 answer.
    Tests, through `OpenDocument`: (a) a locked, then a followed compound with two nodes joined by a tied wire, Duplicate: the document equals the one before, selection included, `facts.refused == Some(ReadOnly { why })`, `can_undo() == false`; unlocked, the plan holds 2 `AddNode`, 1 `SetInput`, 1 `TieWires`, 1 `SetSelection` and lands as one undo entry. (b) The same for Expand of an instance whose definition holds a tie. (c) Seven compounds nested in a chain, the last holding a func, and an instance of the first in Main (8 levels); collapse that instance: document unchanged, `Placement(TooDeep { graph: Main, levels: 9 })`, and an open tab of another compound still open.

- [ ] **DED2: A copy of nodes drops the ghosts on them but keeps the ties of ghost wires, so Duplicate panics, and Collapse loses the ghosts for good.** *bug, crash*
  - **Where:** crates/darkroom/src/core/edit/fragment.rs:30-41,77-162,210-350; crates/darkroom/src/core/edit/collapse/mod.rs:82-287; crates/darkroom/src/core/edit/graph_intent/mod.rs:104,430-497,670-689; crates/darkroom/src/core/edit/step/set_input.rs:16; crates/darkroom/src/core/edit/step/set_subscription.rs:19; crates/darkroom/src/core/clip/mod.rs (HEADER)
  - **Defect:** `capture` reads `held.wiring()` alone, while the routes and ties it takes come from the view, which holds ghost wires too; the clone has the route and no wire, so `insert_routes` gives `WireAbsent` and open_document/mod.rs:265 panics.
    Both steps already hold ghost states (`Change<InputState>`, `Change<SubscriptionState>`); only their docs say an edit never makes one.
  - **Who meets it:** any person who duplicates, copies or collapses nodes that hold a ghost wire, constant or subscription, as a document opened without one of its funcs has
  - **Target:** the fragment carries the ghosts, so its routes are valid with no filter (a filter would hide the loss).
    (Declared in the proposal.)
    Rule: kept are ghost constants on a copied node, and ghost wires and subscriptions with both ends copied. A ghost wire from outside follows `IncomingWires`: `Drop` leaves the declared default, `Keep` keeps it. The two intents land after the nodes and before the ties, through the existing `SetInput` and `SetSubscription` steps, whose docs change. `KeepInput` with a live binding that `admit_bind` refuses writes `InputState::Ghost(GhostBinding::from(binding))`. Collapse refuses a ghost wire or subscription that crosses the selection, by name, as `SubscriptionCrosses` does.
    Tests: two nodes joined by a tied ghost wire, Duplicate: no panic, the copy has that ghost wire between the new ids and its tie. Collapse a node holding `GhostSource::Const(5)`: the inner node holds the same ghost. Collapse of one end of a ghost wire: `GhostCrosses`, document unchanged. A clip round trip keeps both lists.
  - **Saved format:** the clipboard clip gains the two lists; its header becomes "darkroom clip 3". No document change.
  - **Needs:** DED1

- [ ] **DED3: Redo of a compound's removal panics: the edit is brought forward on a compound that is gone.** *bug, crash*
  - **Where:** crates/darkroom/src/core/document/mod.rs:431-442; crates/darkroom/src/gui/app/session/mod.rs:117-147; crates/darkroom/src/core/edit/step/set_compound.rs:64
  - **Defect:** `SetCompound::facts` says it touched `Graph(Compound(id))` in both directions; `bring_forward` returns `Some(id)` for a graph with no tab, and `name_hidden_edit` `.expect`s the document to hold it.
  - **Who meets it:** any person who runs Remove Unused Compounds, then undo, then redo; or undoes an edit that added a compound
  - **Target:** `Document::bring_forward` returns `None` for a graph the document does not hold (`if !holds_graph(&self.graphs, graph) { return None; }`, before its tab check); its doc says so. Tests: Session: Remove Unused, undo, redo gives no panic, no warning, and the compound absent; `an_undo_brings_its_graph_forward_or_names_it` (core/document/tests.rs:640) gains an absent id → `None`, nothing moved.

- [ ] **SCD-1: The constant an input starts with can lie outside its own domain, and the editor panics when it sets it.** *bug, crash*
  - **Where:** crates/scenarium/src/library/mod.rs:220-261; crates/scenarium/src/decl/value_domain/mod.rs:29; crates/darkroom/src/gui/pane/graph_ui/node_ui/port_row/mod.rs:310-352; crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:279-298; crates/darkroom/src/gui/pane/interface_card.rs:384-393
  - **Defect:** crates/lens/src/astro/nodes/stacking.rs:453-463 declares Quality Limit as an optional Float between 1 and 10 with no default; `default_const` gives 0.0, `admit` refuses it, and the malformed intent aborts the app. A search of lens for inputs with a span or a picker and no default finds this one and stacking.rs:402 (Reference).
  - **Who meets it:** any person who double-clicks, or picks "Set constant" on, or drops a wire from, the stacking node's Quality Limit
  - **Target:** `ValueDomain::start(&self, zero: Option<ConstValue>) -> Option<ConstValue>` (`pub(crate)`): `Any` → `zero`; `Variants` → the first; `Int(span)` → `span.clamp(0)`; `Float(span)` → `span.clamp(0.0)`. `Library::default_const` = the declared default, else `input.domain.start(self.type_default(input.data_type))`; `takes_const` answers the same without building it. The interface card seeds from `default_const(input)`, so it follows the domain once DED4 carries it.
    Tests, extending crates/scenarium/src/library/tests.rs:422: Float 1..10 → 1.0; Float -1..1 → 0.0; Int 2..5 → 2; Int -9..-3 → -3; Int picker {1, 2} → 1; a picker of a custom type → its first; each passes `const_satisfies`. And over darkroom's composed library: every input's `default_const`, where some, passes `const_satisfies`.

- [ ] **DED5: Expand loses what crosses the compound's boundary: pass-through wires, constants, triggers and the instance's disabled state.** *bug, data loss*
  - **Where:** crates/darkroom/src/core/edit/collapse/mod.rs:296-372; crates/darkroom/src/core/edit/fragment.rs:190-208
  - **Defect:** `expand` returns early with no inner node (319-321); `rebind_from` rewrites only bindings that read `Inputs`, never what `Outputs` is bound to; the `Inputs` trigger event and the `Outputs` triggers are boundary-node ends that a fragment cannot place. crates/scenarium/src/exec/compile/mod.rs:28 states a disabled instance disables every node inside it.
  - **Who meets it:** any person who expands a compound with a wire from `Inputs` straight to `Outputs`, a trigger or event, no inner node, or a disabled instance
  - **Target:** one rule: a wire through the boundary joins its two legs, the outer one on the instance and the inner one on the boundary node; it is live when both legs are, else a ghost.
    Data: an inner input that reads `Inputs.p` takes what the instance's input `p` holds, wire or constant; unbound stays unbound. A consumer of the instance's output `q` takes what `Outputs.q` holds, resolved through the same step when that is `Inputs.p`; an output nothing feeds leaves the consumer to its default through `RemoveNode`. All of these land as `KeepInput` after the nodes, so a constant an inner input refuses (its span or picker) stays as a ghost and never panics; wire types compose, as `compatible_with` is transitive.
    Events: each outer emitter of the instance's trigger × each inner subscriber of `Interface::TRIGGER_EVENT`; each inner emitter into an `Outputs` trigger × each outer subscriber of that event; both together for a pass-through. No boundary node id leaves the compound.
    Each placed node takes `disabled |= instance.disabled`. No early return: with no inner node the instance goes and the wires join (the centroid of no node is the instance's position).
    Tests: `src → inst.1`, `Inputs.1 → Outputs.1`, `inst.1 → dst.1` gives `dst.1 = Wire(src.1)`, with and without another inner node, and `Const(5)` on `inst.1` gives `dst.1 = Const(5)`; `timer.tick → inst`, `Inputs.trigger → sink` gives exactly `[timer.tick → sink']`; 100.0 on an inner input spanning 0.5 to 4 gives a ghost constant 100.0; a disabled instance of two nodes gives two disabled nodes.
  - **Needs:** DED1, DED2

- [ ] **DED8: Undo of a collapse or of an update puts back an old camera, and in a debug build trips the check that a removal takes what the insertion put in.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/document/mod.rs:371-384; crates/darkroom/src/core/edit/step/set_compound.rs:50-62; crates/darkroom/src/core/edit/step/set_definition.rs:15-40; crates/darkroom/src/core/edit/compound_intent/mod.rs:237-256
  - **Defect:** a camera move is a view request and makes no step, so the view an undo compares or writes back is older than the live one; the same holds for the selection inside `definition.view`.
  - **Who meets it:** any person who collapses or updates a compound, pans inside it, then undoes; the crash in debug builds alone
  - **Target:** navigation is not undo state. `Document::replace_compound` keeps the live viewport of the view it replaces, in both directions. `CompoundIntent::Update` builds `view.to` from the library's view with the current viewport, and the current selection cut to the items the new view places. `SetCompound::write` compares the views with the viewport left out.
    Tests: collapse, `SetViewport` inside, undo: no panic, and the document equals the one before; update with the viewport at pan (10, 20), zoom 2 keeps it, and so do its undo and redo; a selection of {kept node, removed node} becomes {kept node}.

- [ ] **DED11: An input that loses its wire keeps nothing instead of its declared default when the wire was a ghost, or when an interface edit took it.** *bug, wrong result*
  - **Where:** crates/darkroom/src/core/edit/unwired.rs:7-19; crates/darkroom/src/core/edit/step/set_node.rs:167-178; crates/darkroom/src/core/edit/graph_intent/mod.rs:430-497,740-768; crates/darkroom/src/core/edit/compound_intent/mod.rs:145-156
  - **Defect:** `fed_inputs` chains `wires()` alone; `SetInput` holds a second copy of the default lookup; the `RefusedFate::Drop` path of an interface edit removes wires and seeds nothing. Handing ghost wires to today's lookup would panic: `unwired::binding` `.expect`s a graph node that declares the input, and a ghost wire may end on neither.
  - **Who meets it:** any person who deletes a ghost node that feeds an input with a default, or removes or retypes a compound's output that feeds one
  - **Target:** one rule: an input of a graph node that loses a wire, live or ghost, holds its declared default.
    (Declared in the proposal.)
    `SetInput { to: None }` calls it; `fed_inputs` chains `ghost_wires()`. After an interface edit with `RefusedFate::Drop`, `CompoundIntent::SetInterface` lands `UndoStep::Graph { graph, GraphStep::Input(SetInput { input, state: Unbound → Live(default), .. }) }` for each wire it refused, in every holder graph. Built as a step and not as an intent, because the intent gate refuses a locked holder, which the interface edit has already written. A refused constant leaves the input unbound; the `Ghost` fate is unchanged.
    Tests: `a_wire_that_goes_leaves_its_input_on_its_default` (graph_intent/tests.rs:395) with a ghost producer → `[Some(Const(7)), None]`; a ghost consumer and an undeclared port give `None` and no panic; `an_interface_edit_drops_wires_…` with a consumer of default 7 → `Const(7)`, also inside a locked compound, and undo gives the document as before.

- [ ] **DAS12: Cut deletes ghost nodes it did not copy, and the copying commands are offered on boundary nodes they skip.** *bug, data loss*
  - **Where:** crates/darkroom/src/gui/command/mod.rs:382-393,543-550; crates/darkroom/src/gui/frame/clip_commands.rs:18-29
  - **Defect:** Cut copies by `Clip::copy`, which takes live non-boundary nodes, then removes `remove_selection(view)`, which takes ghosts too. The clipboard write itself always lands (palantir/src/clipboard/mod.rs:52-56), so it needs no check.
  - **Who meets it:** any person who selects a live node and a ghost node and cuts, then pastes elsewhere; undo gets it back in the same session
  - **Target:** `fn selects_copyable(ctx) -> bool` (a graph node that is no boundary) in place of `selects_live_node` for Cut, Copy, both Duplicates and Collapse. `clip_commands::copy` returns the items the clip took (`BTreeSet<ItemId>`, nodes and ties), and Cut removes exactly those.
    Tests: {live A, ghost G} cut → A gone, G stays; {Inputs} alone → Cut, Copy, Duplicate and Collapse unavailable, Delete available when a second `Inputs` node stands.

- [ ] **DAS4: Commands that write a graph are offered in a locked or followed compound and then refused.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/command/mod.rs:281-365
  - **Defect:** `availability` never reads `document.read_only(graph)`; only `MakeUnique::placed` does, for one command.
  - **Who meets it:** any person who opens a menu or presses a chord in a locked or followed compound
  - **Target:** `const fn writes_graph(self) -> bool` on `Command`, an exhaustive match, read in `availability` beside the `Scope::Graph` test: `if self.writes_graph() && document.read_only(ctx.graph()).is_some() { return Availability::Unavailable; }`.
    True: Cut, Paste, Duplicate, DuplicateWithWires, Rename, AddNode, ReplaceNode, CollapseToCompound, ExpandCompound, MakeUnique, RemoveGhosts. Delete is true unless a tie is selected, as ties are view data. False: Copy, SelectAll, SelectGhosts, OpenCompound, MakeLocal, ToggleLock, ExportCompound, RemoveUnusedCompounds, the zooms and every command of the app.
    Test: a table in gui/command/tests.rs over {unlocked, locked, followed}: each command above available in the first and unavailable in the other two; Copy available in all; Delete with a tie selected available in all.

- [ ] **SCG-1: Replacing a ghost node leaves the wires from it into other nodes as ghosts.** *bug, wrong result*
  - **Where:** crates/scenarium/src/graph/load.rs:418-440; crates/scenarium/src/graph/ghost_wiring.rs:72
  - **Defect:** `Restore::Touching` tests `port.node_id == node_id`, the consumer alone, while its subscription twin tests both ends through `touches`.
  - **Who meets it:** any person who replaces a ghost node that feeds others: its outputs stay unwired though the new node has them
  - **Target:** `Restore::Touching(node_id) => ghost.touches(port, |id| id == node_id)`, with `GhostBinding::touches` as `pub(super)`. Test in graph/remap/tests.rs: nodes 1 → 2 (ghost) → 3, replace 2: live wires exactly `[(2.5 ← 1.1), (3.1 ← 2.1)]`, no ghost left; a ghost wire between two other nodes stays one.

- [ ] **SCG-4: A node moved to another declaration skips the load's rules: inputs new to it get no default, and a constant that was the old default stays as a ghost.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/graph/remap/mod.rs:297-430; crates/scenarium/src/graph/load.rs:27-57,215-257,470,597; crates/scenarium/src/graph/graph_set/mod.rs:540-640
  - **Defect:** `replaced` and `redirect` move bindings by the port map and stop; `note_ghosts` and `seed_defaults`, which do this for a load, are never called for the moved node.
  - **Who meets it:** any person who uses Replace Node; the redirect half is latent, as no shipped func has a redirect
  - **Target:** reuse the load's two steps, not new rules in `remapped`. A move translates the old `SavedDecl` onto its new ids: a mapped port under its new id, an unmapped port that landed as a ghost under its landing id, every other unmapped port left out. That translated declaration is what the node had before.
    `Graph::replaced`: after the attach and `restore(Touching(id))`, run `note_ghosts` and `seed_defaults` with `Before { manifest: &Manifest::default(), returned: {id: translated} }`, so only that node is compared. `Graph::redirect`: a live node hands its translated declaration to the `returned` map that `GraphSet::reconcile` builds per graph; a ghost node stores it as its `saved` in place of the new func's declaration. `remapped` becomes `pub(crate)`.
    Kept: a mapped input left unbound stays unbound, as it was cleared by hand.
    Tests: replace onto a func with a new input 1 of default "s" → `Const("s")`; old input default 0.5, holding 0.5, no counterpart → no ghost; holding 0.7 → a ghost 0.7; mapped and unbound → unbound; redirect to a func gaining input 4 of default 9 → 9, for a live and for a ghost node.
  - **Needs:** SCG-1

- [ ] **DED12: Two rules make a free name, and the compound one counts the compound being renamed and stacks numbers.** *dup, wrong behavior*
  - **Where:** crates/darkroom/src/core/document/mod.rs:386-401; crates/darkroom/src/core/edit/graph_intent/node_name/mod.rs:9-31; crates/darkroom/src/core/edit/compound_intent/mod.rs:172; crates/darkroom/src/core/edit/make_unique.rs:37; crates/darkroom/src/core/edit/collapse/mod.rs:211
  - **Defect:** `free_compound_name` has no `except` and takes no trailing number off, so Make Unique of "Denoise 2" gives "Denoise 2 2"; `node_name::free` strips it and its doc gives the reason.
  - **Who meets it:** any person who renames "Denoise 2" to "Denoise" beside another "Denoise", or makes unique an instance of "Denoise 2"
  - **Target:** `crates/darkroom/src/core/edit/free_name.rs`, with the doc and the strip rule of `node_name::free`: `pub(crate) fn free_name(wanted: &str, held_count: usize, taken: impl Fn(&str) -> bool) -> String`. `node_name::free` and `Document::free_compound_name(&self, wanted: &str, except: Option<CompoundId>) -> String` only build `taken` and call it; Rename passes `Some(id)`.
    Tests: {Denoise, Denoise 2}: rename the second to "Denoise" → no step; Make Unique of "Denoise 2" → "Denoise 3"; the node name tests pass unchanged.

- [ ] **DPW6: A blank name is taken for a port, an event, a trigger or a node, and a new event can repeat a name.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/edit/port_edit.rs:94-119,176-181; crates/darkroom/src/gui/pane/interface_card.rs:150-160,247-259; crates/darkroom/src/core/edit/graph_intent/mod.rs:408-425
  - **Defect:** `apply` writes the text as typed; `CompoundIntent::Rename` (compound_intent/mod.rs:158-175) already trims and refuses a blank. `RenameNode` tests `is_empty` with no trim, so "  " gives a node with an invisible title. Events are named `event {len + 1}`: remove the first of two, add, and there are two "event 2".
  - **Who meets it:** any person who clears a name in the Interface card, or adds an event after removing one
  - **Target:** one rule: a typed name is trimmed, and a blank one is no name. In `PortEdit::apply`, a blank `Rename` changes nothing, and a `SetTrigger` with a blank name keeps the current one. `RenameNode` trims before its test, so a blank leaves the node on its declaration's title. The added event is named by `free_name("event", ..)` of DED12, not by a scheme of its own.
    Tests: "" and "  " leave the interface equal; " mask " → "mask"; {event, event 2}, remove the first, add → {event 2, event}; `RenameNode { to: "  " }` → `name == None`.
  - **Needs:** DED12

- [ ] **DED14: No test runs each request through `OpenDocument` and back, which is where DED1, DED3 and DED8 hide.** *test*
  - **Where:** crates/darkroom/src/core/open_document/tests.rs; crates/darkroom/src/core/edit/graph_intent/tests.rs (`each_edit_reverts_and_redoes_the_whole_document`)
  - **Defect:** the existing sweep commits intents and reverts steps by hand, so it passes over the queue, the refusals, `bring_forward` and the camera.
  - **Who meets it:** a change to any edit
  - **Target:** one table over `DocumentRequest` in open_document/tests.rs, one row per `GraphIntent` and `CompoundIntent` variant and per plan (duplicate, expand, collapse, make unique, paste, exposed port, update), matched exhaustively so a new variant fails to compile. Each row: apply, `SetViewport` in every graph, undo → the document equals the one before with viewports left out; redo → equals the one after; `document.validate()` each time. A refused row (the same plans in a locked compound): document unchanged, `can_undo() == false`, `facts.refused` set.
  - **Needs:** DED1, DED3, DED5, DED8

## Batch 3: One move ahead of the app

Files: `darkroom`: `gui/app`.

A move alone, so that the next batch reads as a diff.

- [ ] **DAS16: `gui/app/mod.rs` holds 910 lines of tests inline.** *move*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:1124-2033
  - **Defect:** 2,033 lines, 45 % tests; `session`, `run_state`, `preview_store`, `requests` and `status_bar` keep theirs in `tests.rs`.
  - **Who meets it:** a reader of the code
  - **Target:** `gui/app/tests.rs` under `#[cfg(test)] mod tests;`, first and in a change of its own, as DAS2, DAS5, DAS8 and DAS11 all add tests there. `mod internals` stays.

## Batch 4: The open document, its dialogs and its commands

Files: `common`: `bg_runtime.rs`; `darkroom`: `core`, `gui/app`, `gui/frame`, `gui/graph_ctx`, `gui/main_window`, `gui/pane`, `gui/state`, `gui/theme`, `internals`; `lens`: `astro`, `image`; `scenarium`: `data`, `exec/cache`, `exec/report`, `worker/`.

- [ ] **DAS5: An edit landed outside the command drain leaves an app command queued, which trips an assert in debug and runs late in release.** *bug, crash*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:801-807, 837-857, 885-887, 922-1023; asserts at crates/darkroom/src/gui/app/session/mod.rs:72, 169
  - **Defect:** `Requests::land` pushes `AppCommand::Warn` for `refused`, `dropped` and `ghosted`. `follow_library` runs in `sweep`, before `Session::input` asserts the queue empty. `record_replace_dialog` runs after the last `pop_app` loop, `spend_relayout` and `spend_run`; the click's second pass then asserts in `Session::record`.
  - **Who meets it:** debug and dev builds alone: a library update that ghosts a binding, or a refused Replace; in release the warning, the relayout and the run come a pass or a frame late
  - **Target:** one drain, called after each stage that can land an edit:
    ```rust
    /// Run every queued command, in order; one a command queues runs too.
    fn run_commands(&mut self);
    ```
    Order in `record`: `sweep`; `run_commands`; `read_input` or `settle`; `run_commands`; if a dialog was up, `record_dialog` and `run_commands`; `Session::record`; `run_commands`; size and scheme; if no dialog was up before, `record_dialog` and `run_commands`; `capture.ask`; `spend_relayout`; `spend_run`; `sync_preferences`; close. A dialog that was up records ahead of the session, as the prompt does now, so a menu under it closes with no second pass. Both spends come after the last place an edit can land.
    Tests: a Replace confirmed in a compound locked while the dialog is up: two passes, no panic, the status line is the refusal; a Replace that lands: `requests` owes neither relayout nor run after that pass; a scan whose update ghosts one binding: the frame ends with the line `the update kept 1 binding(s) its ports no longer hold as ghosts`.
  - **Needs:** with DAS2

- [ ] **DAS2: The export, replace and unsaved-changes dialogs outlive the document they were raised on, and confirming an export or a compound's replace then panics.** *bug, crash*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:94-100, 267-289, 361, 389, 392-453, 456-477, 539-549, 958-961, 1014-1018; crates/darkroom/src/gui/app/discard_dialog.rs:16-55; crates/darkroom/src/gui/app/session/mod.rs:32-55
  - **Defect:** `route_opened_documents` calls `open_document_at` between frames, and a clean document goes straight to `adopt_document`, which resets none of the three. `exported` gets an empty `placed_first` and still adds `Node::instance(id)`; the save's manifest calls `Scope::decl`, which panics on an unresolved node (scenarium/src/graph/scope.rs:81-88). A replace in a gone compound reaches `graphs.graph(..)` of a graph the set lacks. A modal blocks the person's input, not these two routes.
  - **Who meets it:** any person on macOS who opens a file from Finder while the Export or Replace dialog is up; an MCP agent that opens a project while any of the three is up
  - **Target:** the dialog moves into `Session`, so replacing the document drops it with no line to remember. Refused: resetting three fields in `adopt_document`, which the next dialog forgets again.
    (Declared in the proposal.)
    `App` loses `discard`, `export` and `replace`. One `fn record_dialog(&mut self, ui: &mut Ui)` replaces the three: it matches the variant, records it, returns on `None`, else takes the dialog out of the session before it acts, so an answer that replaces the document leaves none behind. A newer dialog replaces the one up: a file handed over with unsaved edits, or the title bar's close, puts the prompt in place of an export. `ExportDialog` and `ReplaceDialog` keep their own `record`.
    Tests (gui/app/tests.rs): (1) for each of the three raised over document A, `open_driven(b, UnsavedEdits::Discard)`: `session.dialog` is `None`, the next frame lists no widget of that dialog, nothing panics. (2) Export raised, document dirty, `open_document_at(b)`: the dialog is `Discard(OpenAt(b))`. (3) `a_handed_in_document_waits_on_the_prompt_and_its_answer` keeps its rows on the new shape.
  - **Needs:** with DAS5, which orders the recording

- [ ] **XDU-8: The three confirm dialogs repeat one frame, and only one of them has a default button.** *dup, wrong behavior*
  - **Where:** crates/darkroom/src/gui/app/replace_dialog.rs:39-120; crates/darkroom/src/gui/app/export_dialog.rs:73-150; crates/darkroom/src/gui/app/discard_dialog.rs:92-110, 140-275; crates/darkroom/src/gui/app/mod.rs:397-470; new crates/darkroom/src/gui/app/confirm_dialog.rs
  - **Defect:** `Modal` gives focus on opening to its first Tab stop (palantir modal.rs doc; `Ui::focus_first_within`), and Return clicks a focused button (button/tests.rs:84). Replace's first stop is Cancel, so Return cancels; Export's is the first "bundle" box. Discard sets focus on Save and its test pins Return to Save. Read from code, not run.
  - **Who meets it:** any person who presses Return in the Replace dialog: it cancels the replace
  - **Target:** (Declared in the proposal.)
    The body is Discard's `show` of today: `set_focus(last.wid)` when `resp.opened`, `dismissed` on `OverlayClose::Dismissed`, `withdraw_input_scope` on any answer. `title_measure` moves here and caps the title and the note, not the band, so a long node name wraps in all three and a list of paths keeps its width. The three choice enums lose `Stay`; `record` returns `Option<ReplaceChoice>`, `Option<ExportChoice>`, and `DiscardOutcome` exists only once answered, so `resolve` loses its `Stay` arm. Row functions, the scroll list and `DontAskAgain` stay in their dialogs.
    Tests: the band geometry of `save_ends_the_footer_in_the_accent_and_return_picks_it` moves to confirm_dialog.rs unchanged in its numbers; replace_dialog: after the opening frames `h.key(Key::Enter)` answers `Some(Replace)`; export_dialog: the same answers `Some(Export)` with `bundled()` empty; Esc answers `Some(Cancel)` in both.
  - **Note:** A default button that confirms is what Discard's doc and test already state, and a replace can be undone

- [ ] **DAS7: A preview value published between the frame's two drains is tested against the program before its own and dropped.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/state/run_state/mod.rs:276-298, 497-526; crates/darkroom/src/core/runtime_host/mod.rs:346-357
  - **Defect:** the worker posts `Installed` before the value, but `sync` reads reports first and values second, so a value can arrive whose `Installed` was not drained. `compiled` is then `None` or lacks the new node, and the value is discarded. A value of a node both programs hold passes, so the loss is limited to an open and a new preview.
  - **Who meets it:** a person who opens a document or adds a preview whose cone runs in microseconds: rare, and the card then stays empty
  - **Target:** one drain on the host states the order, so no caller can swap it:
    (Declared in the proposal.)
    It replaces `drain_worker` and `drain_previews`. `RunState::sync` calls it, folds the reports, then publishes the values, lands and reconciles. `sync`'s doc and the "ordering does not matter" sentence go.
    Test (run_state/tests.rs): `compiled` is `None`; fold `[Installed(bare([p]))]` and take in `{p: 5}` in one sync's steps: `p` converts. Fold `[Installed(bare([q]))]` with `{p: 5}`: nothing converts. The race itself has no deterministic test; APP-1 makes the next run repair any value lost.

- [ ] **APP-1: A preview deleted and brought back by Undo stays empty, and no Run fills it.** *bug, wrong result*
  - **Where:** crates/darkroom/src/core/runtime_host/mod.rs:184-275, 321-329; crates/darkroom/src/core/worker_bridge/mod.rs:85-90; crates/darkroom/src/gui/state/preview_store/mod.rs; crates/darkroom/src/gui/app/mod.rs:715-763; cause at crates/darkroom/src/core/preview_sink/mod.rs (`func`, `.pure()`)
  - **Defect:** traced. The delete takes the node out of the document, and the next sweep's `PreviewStore::reconcile` drops its value. No program is sent: Manual sends none, and `run_previews` returns when no preview is left. The engine's slot for the node stays current. Undo restores the node with an empty card. Run compiles the same digests, `resolve::sweep` finds `ReuseSource::Resident` and marks the preview `Reuse`, so its lambda never publishes: the footer says "Cached" over an empty card until something upstream changes or its cache is cleared. The worker's belief "already shown" and the store's contents are two records with nothing between them.
  - **Who meets it:** any person in Manual who deletes a preview, or a compound's instance that holds one, and undoes it; in Run on Change when it was the document's only preview; also after reopening the same file while the worker is busy
  - **Target:** the store is the record, and each run is told what it lacks. Every program sent for a run also evicts the previews the store shows nothing for; the worker applies an eviction after the install and ahead of the run, so they publish again, their producers served from cache.
    (Declared in the proposal.)
    `unshown` is `compiled.program_ids_within(MAIN)` filtered by `document.holds_preview_node(id) && !shown(id)`; an empty one posts no `EvictCache`. Refused: an impure preview, which pulls its whole cone on every edit, against `RunMode`'s decision; keeping a deleted preview's value for the undo, up to 8192² RGBA8, which `holds_preview_node`'s doc refuses.
    Tests (driver/tests.rs, `previews_beside_a_save`): in Manual, after the opening run, delete `Shown`, `ctrl+z`, Run to Selected Node: its row reads `Executed` and its card `5` (today `Cached`, no value). A second Run to Selected Node reads `Cached`, and the card stays. In On Change with `Spare` deleted first, deleting `Shown` and undoing shows `5` with no command.

- [ ] **APP-2: A compound that follows the library is not updated when its document opens after the scan, and the pane does not say so.** *bug, wrong result*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:539-549, 801-807, 837-857; crates/darkroom/src/gui/pane/graph_ui/pane_header.rs:304-328
  - **Defect:** `follow_library` runs only when `LibraryScanner::poll` lands a scan. The launch's document gets one, as the first scan lands after it; a document opened later gets none. `compound_side.rs` promises "when the library's copy moved while this one is as it last synced, the editor updates it". The pane header of a follower shows "follows the library" in place of the state, and offers no Update. Turning Follow on for a copy that reads "update available" waits the same way.
  - **Who meets it:** any person with a library folder who opens a second document whose followed compound the library has since changed: it runs the old definition until a library file changes or the editor restarts
  - **Target:** `adopt_document` ends in `self.follow_library()`, after the session, the store and the status line are set. The update is then one undo entry of the new document, as at a launch. The Follow chip, turned on over `SyncState::UpdateAvailable`, queues `CompoundIntent::Update` ahead of `SetFollows { follows: true }`, one batch and one undo entry. `follow_library`'s doc: "from the library as last scanned".
    Tests: a library folder with one shared compound at definition 2, a document whose follower synced at definition 1: scan landed, then `open_driven`: the compound's digest equals the library's, the status reads "updated 1 followed compound(s) from the library", one undo brings definition 1 back; a follower in sync leaves the document clean. Session test: the chip over "update available" leaves `follows` true and the digests equal after one frame, both undone by one Undo.
  - **Needs:** DAS5, whose drain takes the warnings an update queues

- [ ] **DAS9: "Show <node>" selects a node of the main graph behind a compound's tab, and leaves an active graph no tab shows.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/main_window/status_bar/mod.rs:252-266
  - **Defect:** `push_enter` opens and focuses a compound's tab (core/document/mod.rs `enter`); `GraphId::Main` has no such arm. `OpenDocument::commit` sets `document.active = Main` on the `SetSelection`, and `Command::availability` then greys every `Scope::Graph` command, as Main is no visible tab.
  - **Who meets it:** any person whose run fails in the main graph while a compound's tab is in front, the common layout after Open
  - **Target:** `match graph { GraphId::Compound(id) => stage.out.push_enter(id, Some(cause.path())), GraphId::Main => stage.out.push_view(DockOperation::ActivateTab { tab: TabRef::Graph(GraphId::Main) }) }`, ahead of the selection. Main's tab is pinned, so it exists; `ActivateTab` focuses it, as `enter` and `bring_forward` do for theirs. Refused: `push_show`, which hands the focus back to the group that had it.
    Test, beside `the_run_lines_link_enters_the_compound_of_its_cause`: Main and a compound in one group, the compound in front, a failure in Main, a click on the link: the group's active tab is `Graph(Main)`, `document.active` is Main, its selection is the cause, and the command is `Pane { Main, Frame(Selection) }`.

- [ ] **DAS11: A refused edit's warning hides the run line until a file is picked for an input.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:263, 312, 502; crates/darkroom/src/gui/frame/requests/mod.rs:133-158; crates/darkroom/src/core/edit/edit_facts.rs; crates/darkroom/src/core/open_document/mod.rs:50-56
  - **Defect:** the only `succeeded(StatusFamily::Edit)` is in `pick_input_path`; the bar draws the message in place of the outcome. Clearing the line on a good edit alone is not enough: after a refused edit in Manual, Run fails and the bar still reads "the compound is locked".
  - **Who meets it:** any person who meets one refusal, a ghosted binding or an undo in a hidden compound: later runs' results, failures and their Show link stay covered
  - **Target:** the next thing the person does clears it: an edit that lands, or a run they ask for.
    - `EditFacts` gains `committed: bool` ("a step landed"), set by `StepSignals::fold`, or-ed in `BitOr`, false in `NONE`.
    - `Requests` gains `edit_landed: bool`, set in `owe_after` when `facts.committed && facts.refused.is_none()`, and `take_edit_landed`.
    - `App::run_commands` (DAS5) reads it ahead of every pop, not once ahead of the loop, as an Undo run there sets it and queues its own warning: `loop { if self.requests.take_edit_landed() { self.status.succeeded(StatusFamily::Edit); } let Some(command) = self.requests.pop_app() else { break }; self.run_command(command); }`
    - `AppCommand::Run(run)` clears the family before `self.run(run)`. The previews' run of `spend_run` does not go that way, so it cannot take a warning down in the frame that raised it.
    Tests: a refused edit, then a selection click: `status.cur()` is `None`; a refused edit, then `AppCommand::Run(Once)`: `None`; an edit that ghosts one binding keeps its own line; `AppCommand::Undo` of an edit in a compound no tab shows keeps `undid an edit in compound ...` after the next idle frame.
  - **Needs:** DAS5

- [ ] **DAS14: A cancelled run that held an error reads "Run cancelled." in the error ink.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/main_window/status_bar/mod.rs:223-251, 288-290; crates/darkroom/src/gui/main_window/status_bar/tests.rs:173-181
  - **Defect:** the ink reads `failed_count` and `missing_count`, the text returns on `cancelled` first. The test pins the text alone. The missing-input ink has the same fault.
  - **Who meets it:** a person who cancels a run after one node failed, or after one missed an input, which reads in the warning ink
  - **Target:** the words carry what the ink says. `RunLine`: cancelled with `failed_count > 0` writes `Run cancelled: 1 error.` (`Counted`), else `Run cancelled.`. Ink: failed is error; else cancelled is muted; else missing is warning; else muted. The Show link stands only where the ink is not muted. Test rows: `{failed: 1, cancelled}` is "Run cancelled: 1 error."; `{failed: 2, cancelled}` "Run cancelled: 2 errors."; `{missing: 1, cancelled}` "Run cancelled.", muted, with no link.

- [ ] **XOW-1: Quitting waits without limit on a stuck node: the 10 s patience is void.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/worker_bridge/mod.rs:28-31, 45-83, 180-193; crates/common/src/bg_runtime.rs:19-47
  - **Defect:** tokio 1.55.0: `impl Drop for BlockingPool { fn drop(&mut self) { self.shutdown(None) } }` waits for every worker and blocking thread, and `task.abort()` stops neither. After `ExitError::TimedOut` the `runtime` field drops that way. `Runtime::shutdown_background` is `shutdown_timeout(0)`.
  - **Who meets it:** any person who quits while a node is inside a call that does not return, such as a read from a stalled network share; the MCP server hangs the same way
  - **Target:** (Declared in the proposal.)
    `drop` takes the runtime and blocks on `worker.exit(self.quit_patience)`: on `TimedOut` it logs, then abandons the runtime; on `Ok` and `Panicked` the runtime drops and joins as now.
    Test: patience 50 ms, a sink whose `run_blocking` body signals entry, waits on a channel, then sets `returned`; `drop(bridge)` comes back with `returned` false; the test then sends, and waits for `returned`, so no thread outlives it.

- [ ] **XOW-3: The GPU half of `RamUsage` is always 0, and the footer's split bar has one part.** *dead*
  - **Where:** crates/scenarium/src/data/ram_usage.rs; crates/scenarium/src/data/ram_counter.rs; crates/scenarium/src/data/dynamic_value.rs; crates/scenarium/src/exec/report/{exec_outcome,node_status}.rs; crates/scenarium/src/exec/cache/runtime_cache/mod.rs; crates/scenarium/src/worker/{protocol,run_summary/mod}.rs; crates/lens/src/image/mod.rs:197; crates/lens/src/astro/masters.rs:26-30; crates/darkroom/src/gui/pane/graph_ui/node_ui/node_footer.rs:1-4, 62-64, 101-165; crates/darkroom/src/gui/state/run_state/mod.rs; crates/darkroom/src/gui/graph_ctx/node_ctx.rs; crates/darkroom/src/gui/main_window/status_bar/mod.rs; docs at crates/darkroom/src/core/runtime_host/mod.rs:130 and crates/darkroom/src/gui/theme/app_colors.rs:16
  - **Defect:** every shipped `CustomValue` writes `gpu: 0`; no shipped crate turns on `imaginarium/wgpu`; docs/TODO.md plans no GPU value. The bar "encoding the CPU:GPU split" is always one full segment, and it comes and goes with the cache, which moves the card's height against the module's own line "a run's end changes no node's height".
  - **Who meets it:** no person: the VRAM meter cannot show; a reader of about 12 files
  - **Target:** `RamUsage` and its file go. `RamCounter::add(&mut self, bytes: usize)` and `usage(&self) -> usize`; `NodeStatus.ram_bytes: usize`; `RunSummary.cache_ram_bytes`, `ExecOutcome.cache_ram_bytes` and `WorkerReport::Installed.cache_ram_bytes: usize`; `NodeRunState::ram_bytes()`, `RunState::cache_ram_bytes()`. The footer keeps the one RAM meter; `Pool`, `proportion_bar` and `BAR_HEIGHT` go. Tests: rows of 3 and 5 bytes keep 3 and 5 through `RunSummaryPublisher`; the status bar's `(process 3 MiB, cache 1024)` gives `(3 MiB, 1024)`, its GPU rows go; a footer has one height with 0 and with 1024 bytes held.

- [ ] **XOW-6: Darkroom's `platform`, `core`, `gui`, `driver` order is held by a sentence alone.** *test*
  - **Where:** crates/darkroom/src/internals/mod.rs; new crates/darkroom/src/internals/module_order.rs; crates/darkroom/src/core/mod.rs:1-2
  - **Defect:** grep over shipped code: `core` names `platform` once and `gui` only in doc comments; `gui` never names `driver`; `platform` names itself alone; no grouped `crate::{`. `named_modules` skips comment lines and `lib.rs`, so the order below passes as the code stands. scenarium and lumos hold theirs the same way, and `common/internals` is already a dev-dependency.
  - **Who meets it:** whoever adds an import against it
  - **Target:** `internals/mod.rs`: `#[cfg(test)] mod module_order;`. The new file, as scenarium's: `ModuleOrder { tiers: &[&["platform"], &["core"], &["gui"], &["driver"]], outside: &["bench", "internals"], kept: &[] }.assert_held(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))`.

- [ ] **DPW7: The library folder field takes a blank text as a folder, where the model fields read it as unset.** *dup, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/preferences.rs:176,179-181,265,397-403
  - **Defect:** `library_row` tests `!text.is_empty()`; `committed_path`, 220 lines below, tests `!text.trim().is_empty()` and says why.
  - **Who meets it:** any person who leaves a space in the Folder field: the folder is then a path of spaces
  - **Target:** `*folder = committed_path(text);`, its doc saying "the path a commit of `text` sets"; `ML_PATH_FIELD_MIN` becomes `PATH_FIELD_MIN`, as both rows use it. Test: `committed_path` of "" and "  " → `None`, of " a" → `Some(" a")`.

## Batch 5: Writing and watching files

Files: `common`: `env.rs`, `fs`, `lib.rs`, `platform`; `common-derive`: `lib.rs`, `type_identity`; `darkroom`: `core/shared_library`; `lens`: `fs_watch`.

- [ ] **COM2, DCO8: Publishing to a symbolic link replaces the link with a plain file and leaves the file it names as it was.** *bug, data loss*
  - **Where:** crates/common/src/fs/mod.rs:199-223 (`AtomicFile::new`)
  - **Defect:** `rename(2)` and `MoveFileExW` replace the link; `prepare_destination` (289) uses `fs::metadata`, so it follows it: the two halves disagree. No caller resolves first (every `publish`, `publish_bytes` and `AtomicFile::new` caller listed; none calls `canonicalize`). `QSaveFile` resolves the chain, up to 128, and writes a dangling link's target (https://github.com/qt/qtbase/blob/dev/src/corelib/io/qsavefile.cpp).
  - **Who meets it:** any person whose project or preferences file is a link (a dotfiles folder, a link to a shared copy): the first save forks it with no message
  - **Target:** the `read_link` loop of COM2. Refused: DCO8's `fs::canonicalize`, which fails on a dangling link, and on Windows answers a `\\?\` path and fails on some RAM-disk and network drivers.
    (Declared in the proposal.)
    Loop: `fs::symlink_metadata(path)`; NotFound or not a symlink -> return `path`; else `target = fs::read_link(path)`, a relative one joined to the link's parent. After `LINKS_MAX` hops: `io::Error::new(InvalidInput, "too many links")`. Any other error is returned. `AtomicFile::new` starts with `let destination = link_target(destination.as_ref())?;`, so the temporary, the permissions, the rename and the synced folder are the target's.
    Test (behind `FileSystem::symlinks_allowed`): `real/state.bin` = `old`, `link.bin` -> `real/state.bin` (relative); `publish_bytes(link, b"new", Durable)`: `link.bin` is still a symlink, `real/state.bin` reads `new`, no temporary in either folder. A dangling link: the target is created with the bytes. Two links that name each other: Err(InvalidInput), both links still there.

- [ ] **COM1: On a macOS share that refuses `F_FULLFSYNC` every durable save fails, and a folder that cannot be synced reports a failed save after the file is in place.** *bug, data loss*
  - **Where:** crates/common/src/fs/mod.rs:173; crates/common/src/platform/unix.rs:70-72; crates/common/src/platform/{mod,linux/mod,macos,windows}.rs (new `sync`)
  - **Defect:** std 1.100.1 `sys/fs/unix.rs:1266-1273` is `fcntl(F_FULLFSYNC)` alone on Apple, no fallback. Go falls back to `fsync` on ENOTSUP, naming SMB mounts (https://github.com/golang/go/blob/master/src/internal/poll/fd_fsync_darwin.go). PostgreSQL ignores EACCES on the open and EBADF/EINVAL on a directory's fsync (`fsync_fname`, https://github.com/postgres/postgres/blob/master/src/common/file_utils.c). `commit` calls `sync_parent(parent)?` after `replace` succeeded. No share was mounted: the exact errno list beyond ENOTSUP is not measured.
  - **Who meets it:** any person on a Mac who saves a project, a stack or an image to such a share (SMB is the reported case); a stack of hours fails at its last step
  - **Target:** one `sync` per OS behind `platform`, used by the file and by its folder.
    (Declared in the proposal.)
    `Publication::seal` calls `platform::sync(&file)?`. `sync_parent`'s doc: the file is in place already and the system offers no more. An EIO stays an error in both.
    Tests: macos.rs table: ENOTSUP, ENOTTY, EINVAL -> true; EIO, ENOSPC, EACCES -> false. fs/tests.rs (Unix, not as root, as `Unreadable` skips): parent of mode 0o300, `publish_bytes(path, b"new", Durable)` is Ok, and after the mode is restored the file reads `new` with no temporary beside it.

- [ ] **COM7: The temporary's suffix pushes a legal file name past the 255-byte limit.** *bug, wrong behavior*
  - **Where:** crates/common/src/fs/mod.rs:256-266
  - **Defect:** `.{pid}.{sequence}.tmp` is 12 to 20 bytes. `temporary_destination` is read only for the disk store's and decode cache's short names, so a cut name loses nothing.
  - **Who meets it:** a person who saves under a name of about 242 to 255 bytes, some 80 CJK characters: the system takes the name and the save fails
  - **Target:** one rule for every OS, no Windows branch: 255 UTF-8 bytes are never more than 255 UTF-16 units. In `temporary_path`: `let suffix = format!(...)`; when `file_name.len() + suffix.len() <= NAME_BYTES_MAX` (255) push as today; else `let stem = file_name.to_string_lossy(); let cut = stem.floor_char_boundary(NAME_BYTES_MAX - suffix.len());` and the name is `stem[..cut]` + suffix. The lossy form is safe as the name is only a temporary. Uniqueness stays with the counter and `create_new`.
    Test: a 255-byte ASCII name, and one of 85 three-byte characters, each publish, read back, and leave no temporary.
  - **Needs:** COM2 (the name is the link target's)

- [ ] **COM4: On Windows a publication whose temporary passes 260 units is written and then cannot be renamed.** *bug, wrong behavior*
  - **Where:** crates/common/src/platform/windows.rs:103, 265-279, 284-316
  - **Defect:** std's `maybe_verbatim` (`sys/path/windows.rs:81-150`) prefixes `\\?\` from 248 units on and its own `rename` uses it, so create succeeds; `replace` hands `HSTRING::from(path)` bare. The error is not ACCESS_DENIED, so no fallback runs. No manifest sets `longPathAware`.
  - **Who meets it:** a person on Windows with a project or cache path of about 247 units or more, which opens but never saves
  - **Target:** `fn verbatim(path: &Path) -> io::Result<HSTRING>` in windows.rs: `std::path::absolute(path)?`, then by its first `Component::Prefix`: `Disk` -> `\\?\` + path; `UNC` -> `\\?\UNC\` + path without its leading `\\`; every other prefix (verbatim, device) kept. `replace` (both paths), `rename_posix`'s destination and `free_space` take it. Refused: `longPathAware`, which also needs a registry value; `std::fs::rename`, which has no write-through.
    Tests (Windows): `C:\a\b` -> `\\?\C:\a\b`; `C:/a/b` -> `\\?\C:\a\b`; `\\srv\share\f` -> `\\?\UNC\srv\share\f`; `\\?\C:\a` unchanged. A publication, Durable then Cache, into nested folders whose path passes 300 units, read back, and `free_space` of that folder is Some.

- [ ] **DCO2, XOW-2, DAS3, LEN3, LEN4, DCO17: No one owns what "this folder changed" means: the library scan hears its own reads and never stops on Linux, and each watcher dies with its folder.** *bug, wrong behavior*
  - **Where:** crates/common/src/fs/mod.rs:111-115; new crates/common/src/fs/folder_watch.rs and crates/common/src/lib.rs; crates/darkroom/src/core/shared_library/scanner.rs; crates/lens/src/fs_watch/{mod,tests}.rs; crates/{darkroom,lens}/Cargo.toml (`notify` goes); clippy.toml:215, 236 (reason: `common::FolderWatch`)
  - **Defect:** The loop: notify 9.0.1 config.rs:268-274 defaults to `CORE | ACCESS_OPEN | ACCESS_CLOSE`; inotify.rs:80-81 asks for `OPEN` and reports it as `Access(Open)`; the scanner sets `changed` on every Ok. Windows subscribes to no access time and FSEvents reports no opens, so only Linux loops.
    Lost events: all three back ends send `Other` + `Flag::Rescan` for lost events; `is_content_change(Other)` is false. notify's own mask lets `Other` through (`EventKindMask::matches`), so a mask alone, with no predicate, fixes both.
    A folder deleted and made again: inotify.rs:618-631, 802-840 and windows.rs `handle_event` drop the watch with the folder. A `FileId` alone does not tell the two folders apart: ext4 can hand a new folder the freed inode, so the creation time joins it. Rebuilding the state also replaces `signal`, while a manual run keeps the event loop (`EventLoopTransition::Preserve`), so the parked event future would wait on the old signal for good. And a subscriber that does not read the node's output never re-runs the node (schedule/mod.rs:312-330 seeds subscribers, not the emitter), so a check in the node's lambda alone does not heal it. The scanner has the same dead watch.
  - **Who meets it:** any person on Linux with a library folder set (endless scans, a thread, a read of every file and a frame each); any person whose watched folder is deleted and made again, unmounted or replugged (nothing fires until the path is edited or the app restarts); on Windows a bulk copy that overflows the buffer at its end
  - **Target:** one type in `common` owns the watch and its contract; both callers keep only their reaction.
    (Declared in the proposal.)
    Rules:
    1. The OS watcher is built with `Config::default().with_event_kinds(CONTENT)`. The handler calls `on_change` for every `Ok` event, so a rescan counts. An `Err` is logged with the folder; one that names no path or the folder itself also sets `broken`.
    2. A thread `folder-watch` holds the `Keeper` and every `CHECK_EVERY` (`recv_timeout`; disconnected ends it) reads `FolderId`. When it differs from the armed one, or `broken` is set, it drops the watcher and arms a new one if the folder is there. It calls `on_change` when a watch was lost or gained, after arming, so nothing between is missed. A refused arming is logged once (`refused`) and tried again.
    3. `new` reads the id before it arms, so a folder swapped in between is caught at the next check. Drop does not join: a dead share may hold the check.
    Why a check on a clock, one `stat` in 5 s off every frame: no back end reports a renamed parent or a mount over the path on Linux, or a renamed folder on Windows, and inotify and `ReadDirectoryChangesW` end with the folder. VS Code polls a missing path at the same rate, 5007 ms (https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/node/watcher/baseWatcher.ts). Refused: a watch of the parent folder, which misses a mount; a check only when a run comes, which heals nothing unattended.
    `LibraryScanner`: state per folder is one `Option`, and all I/O leaves the frame thread.
    `follow` only sets the state (`changed` true). `poll` starts a scan as today, moving `watch` into the scan thread, which makes it first when there is none (a failure is logged, and the folder is then read at start alone), scans, and posts both back. The header's decision reads: watched through `common::FolderWatch`; still refused, a poll of the files' times.
    Watch Directory: `WatchState { watch: FolderWatch, debounce: Duration, signal: Arc<Notify> }`. Every run with a path goes through `task::run_blocking` and stats the folder: `Inspect` or `NotDir` as a first run. With the same path and depth the state stays, failed stat or not, so the parked event hears the folder come back; with another, it is cleared and replaced. An empty path clears it. `is_content_change` and `WatchError::{Create, Register}` go for `FolderWatchError`.
    Tests:
    - common: `CONTENT.matches`: Create(File), Remove(File), Modify(Data(Content)), Modify(Name(Both)), Modify(Any), Other true; Modify(Metadata(AccessTime)), Access(Open(Any)), Access(Close(Write)) false.
    - common, raw events through the private watcher builder: a folder with one file; watch, list the folder, read the file, then create `sentinel`; collect until an event names `sentinel`: none is `Access`. inotify keeps order, so this fails on Linux today with no sleep.
    - common, through a private constructor that takes the interval (10 ms): delete the folder -> a call; make it again -> a call; then a file made in it -> a call. A folder missing at `new` -> Ok, and a call once it is made. Each wait bounded at 10 s on a channel.
    - scanner/tests.rs, `Wake` sending on a channel: `follow` moves generation 0 -> 1, the first landing -> 2; a file renamed into the folder is listed; `follow(None)` right after `follow(folder)` leaves an empty library at generation 2, and `poll` lands nothing after; a folder missing at `follow` lands with 1 failure.
    - lens: delete the folder, call -> `Inspect`, the state still there with the same `signal`; the existing replace, clear and retune tests stay on the new fields.

- [ ] **XOW-8: A folder written more often than the debounce never fires Watch Directory, and nothing says so.** *docs, wrong behavior*
  - **Where:** crates/lens/src/fs_watch/mod.rs (the "Debounce (ms)" input's description)
  - **Defect:** this is what a trailing quiet window means, and the input is described as one. A cap on the wait would harm the common case: a copy of frames that takes 40 s would fire at 10 s, 20 s and 30 s on half-written files, where it now fires once, when the copy ends. webpack's watchpack resets its timer on each change with no cap (https://github.com/webpack/watchpack/blob/main/lib/index.js), and lodash's `maxWait` is off unless asked for. The person has the way out: a smaller value, or 0.
  - **Who meets it:** a person who watches a folder with a file written at least once a second, at the default 1000 ms
  - **Target:** no cap. The description reads: "Quiet window after a change before firing, collapsing a burst into one event. A folder written more often than this never falls quiet and never fires: lower it there. 0 disables debouncing."

- [ ] **COM5: A program opened for a link inherits stdin, stdout and stderr, and under `--mcp` stdout is the protocol.** *bug, wrong behavior*
  - **Where:** crates/common/src/platform/unix.rs:27
  - **Defect:** `Command::spawn` inherits all three. The MCP connection is `io::stdin()`/`io::stdout()` (darkroom-app/src/mcp/connection.rs:41-46). Windows goes through `ShellExecuteW`, which hands no handles, so only Unix does it.
  - **Who meets it:** an agent or person who opens a link in an editor served over MCP on Linux or macOS; whether a line lands in the protocol depends on the opener or browser
  - **Target:** `Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()`. Doc: "its streams are null, as this process's stdout may be a protocol".
    Test in unix.rs: the test runs itself in a child through `process::output(current_exe, ["--exact", name, "--nocapture"], [(var, "1")])`; the child calls `failure_of("sh", &["-c", "echo leaked; echo leaked >&2"])` == None; the parent asserts the child succeeded and neither its stdout nor its stderr holds `leaked`. (A null-stdin assertion proves nothing here: `Command::output` already gives the child a null stdin.)

- [ ] **COM3: On Windows the memory a run is planned on ignores the commit limit.** *bug, crash*
  - **Where:** crates/common/src/platform/windows.rs:111-131
  - **Defect:** `ullAvailPageFile` is "the maximum amount of memory the current process can commit" (https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/ns-sysinfoapi-memorystatusex). Readers: scenarium executor/mod.rs:116, lumos ingest_run.rs:32, darkroom runtime_host/mod.rs:92. The page says a system-managed page file can grow later, so the figure can be low, never too high; low is the safe side.
  - **Who meets it:** a person on Windows with a small or no page file and other programs that committed much more than they touched: the allocation past the limit aborts the editor
  - **Target:** `fn allocatable(host: &MEMORYSTATUSEX) -> u64 { host.ullAvailPhys.min(host.ullAvailPageFile) }`, and `let mut available = allocatable(&host_memory());`. Doc of `available_memory`: "The host's free memory, or what the commit limit still allows when that is less, or less where the job object caps it". Test in windows.rs: phys 18 GiB, page file 6 GiB -> 6 GiB; 6 and 18 -> 6 GiB.

- [ ] **COM6: MacOS does have a tmpfs, and a scratch folder on one is taken for a disk.** *bug, cost*
  - **Where:** crates/common/src/platform/macos.rs:136-139; crates/common/src/platform/mod.rs:204-215 (doc and `expect`)
  - **Defect:** `/sbin/mount_tmpfs` is part of the system. The code's stated reason, "macOS has no tmpfs", is false, and the doc in mod.rs repeats it.
  - **Who meets it:** rare: a person who mounted a tmpfs as root and put the cache or scratch folder on it; the run then fills RAM where Linux refuses
  - **Target:** `memory_backed(path)`: `libc::statfs` on the path as a `CString` (None when it fails), then `fn memory_backed_type(name: &CStr) -> Option<String>`, `Some("tmpfs")` for `tmpfs`, else None. Docs: "`None` on a disk, on a RAM disk made as a disk image, and on Windows, which lists none". The `missing_const_for_fn` expectation becomes `cfg_attr(windows, ...)`. Test: `tmpfs` -> Some("tmpfs"), `apfs` and `smbfs` -> None.

- [ ] **COM11: `common::env::current_exe` has no caller.** *dead*
  - **Where:** crates/common/src/env.rs:15-17 (and its `io` and unused imports)
  - **Defect:** `rg current_exe` over crates without LibRaw: the definition and internals/alone.rs:27, which calls std's.
  - **Who meets it:** nobody
  - **Target:** delete the fn and `use std::io`. The ban at clippy.toml:221 stays.

- [ ] **COM10: Common-derive splits an identifier into words by two rules written twice.** *dup*
  - **Where:** crates/common-derive/src/lib.rs:182-197; crates/common-derive/src/type_identity/mod.rs:84-101
  - **Defect:** the rules differ only after `_` and on non-ASCII. `json_schema.rs:94` is serde's own rule and stays apart.
  - **Who meets it:** library authors only; the two rules agree on every ASCII PascalCase name, so no output is wrong today
  - **Target:** new `crates/common-derive/src/words.rs`: `pub(crate) fn words(ident: &str) -> Vec<&str>`, a word starting at an uppercase letter after a lowercase letter or a digit, or after an uppercase one when a lowercase follows. `snake_case` = words lowercased, joined by `_`; `type_label` = words joined by a space. Table test, both columns: `AutoStf` -> `auto_stf` / `Auto Stf`; `HTTPServer` -> `http_server` / `HTTP Server`; `Rgb8Bit` -> `rgb8_bit` / `Rgb8 Bit`; `A` -> `a` / `A`.

## Batch 6: What a save keeps

Files: `common`: `fs`; `darkroom`: `core/document`, `core/io`, `core/open_document`, `core/runtime_host`, `core/shared_library`, `driver`, `gui/app`, `gui/dialogs`.

DCO12 and DCO15 first, then DCO1 with DCO3, DCO4, DCO10, DCO11 and DCO13 as one rewrite.

- [ ] **DCO12: Two ways to put a file under its digest; one holds up to 4 GiB in RAM, the other can leave a partial copy on disk.** *dup, cost*
  - **Where:** crates/darkroom/src/core/io/document/resources/mod.rs:204-232; crates/darkroom/src/core/io/document/resources/pack/mod.rs:152-206; crates/common/src/fs/mod.rs:225
  - **Defect:** `read_to_end` into a `Vec` with no reserve, against a streamed copy into the fixed name `.{file_name}.packing`, which each error path leaves behind and two processes truncate for each other. The pack loop also fails on an interrupted read, which `io::copy` retries, and its rename skips the folder sync.
  - **Who meets it:** any open of an archive with a large resource; two windows packing one project; a pack onto a full disk
  - **Target:** `Staged` and `copy_hashed` of the proposal, split in two steps so each caller checks between them. Unpack: `Staged::read(&mut entry.take(size + 1), ..)`, then the length (`WrongLength`), then the digest (`DigestMismatch`), then `commit`; nothing is made under the digest before both hold. Pack: `Staged::read` over `take(MAX_RESOURCE_BYTES + 1)`, a file past the limit left where it is, then `commit` under `ResourceName::new(&copy.digest, file_name)`. `AtomicFile` removes the temporary on drop.
    Tests: a source that fails after 3 bytes: the root holds no file. The lying entry of resources/tests.rs leaves no folder of its digest. In common/fs/tests.rs, `commit_as` puts the bytes at the second name alone.
  - **Needs:** COM1 and COM2 touch the same `AtomicFile`; `commit_as` follows their shape

- [ ] **DCO15: An export of a file over 4 GiB fails at its end, and a full disk is blamed on the file being read.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/io/document/document_format.rs:79-92; crates/darkroom/src/core/io/document/resources/mod.rs:275-296; crates/darkroom/src/core/io/document/error.rs
  - **Defect:** zip 9.10 refuses past `ZIP64_BYTES_THR` with "Large file option has not been set" (write.rs:352-368); `packs` allows exactly 2^32 bytes; an `extra` is never measured. `io::copy(..).map_err(resource_error)` covers both sides of the copy.
  - **Who meets it:** a person who exports or packs a file of 4 GiB or more, or saves an archive to a full disk
  - **Target:** resource entries are written with `large_file(true)` always, 20 bytes an entry by zip's doc, in place of a size test. `bundle` refuses an `extra` over the limit before it hashes it: `DocumentSaveError::ResourceTooLarge { path, size }`, worded as `RefusedEntry::TooLarge`. `CopyError::Read` becomes `Resource`, `CopyError::Write` becomes `Io`, which `write` reports as `Publish`.
    Tests: a sparse `extra` of 2^32 + 1 bytes (`File::set_len`): `ResourceTooLarge { size: 4294967297 }`, no destination file, nothing read. `copy_hashed` with a sink that fails after 3 bytes gives `CopyError::Write`, with a source that fails gives `CopyError::Read`.
  - **Saved format:** resource entries carry the ZIP64 extra field; older archives still open
  - **Needs:** DCO12

- [ ] **DCO1: A save of an archive drops, for good, each bundled file the open could not unpack.** *bug, data loss*
  - **Where:** crates/darkroom/src/core/io/document/resources/mod.rs:99 (`unpack`), :152 (`unpacked_entry`), :263 (`bundle`); crates/darkroom/src/core/io/document/document_format.rs:67; crates/darkroom/src/core/io/document/mod.rs:67, :142-242; crates/darkroom/src/core/document/load_report.rs:35; crates/darkroom/src/core/open_document/mod.rs:438
  - **Defect:** traced: the refused value `resources/<d>/f` becomes `/p/resources/<d>/f` (saved_paths.rs `resolve`); the root `resources` fails `ends_with("-resources")`, so `bundle` lists nothing and the publish replaces the one archive that held the bytes. The status line only says "the archive holds 1 resource(s) that were not unpacked". No test saves after a refusal. zip 9.10 has `by_index_raw` and `raw_copy_file` (write.rs:1431), which sets ZIP64 from the sizes.
  - **Who meets it:** any person who opens a `.darkroomz` while its folder is full, read-only or blocked, then saves in place
  - **Target:** `unpack` maps every `ResourceName` of the document to `name.unpacked_in(&folder(archive))`, refused or not, so a refused path names the place a later open or a hand copy fills. `bundle` then finds it in the archive being replaced. Two rules:
    - Save As is handed no earlier archive: `archive_of(path)` finds the source, a library file's included.
    - A name no archive and no file holds does not fail the save. An archive that already lacks an entry could then never be saved, which today's code allows. The name is written as it is, `save` returns it in `SaveReport::missing`, and the app warns "saved; 1 bundled file is missing: <name>". This follows the decision to keep a foreign path rather than refuse the document. An unpacked file that exists and cannot be read stays `DocumentSaveError::Resource`; `NotFound` and `NotADirectory` are missing; an `extra` that is not there is an error, as the person picked it.

    (Declared in the proposal.)
    `write` takes `BundledFiles` by value, so the source archives are closed before the commit: Windows can refuse to replace an open file. Where the archive's folder is not Unicode, `unpack` leaves the values alone and `saved_paths::resolve` refuses the load with `NonUnicodeFolder`, as today.
    Tests, on the `blocked` fixture of resources/tests.rs: `path_of` after the refusal is `folder(&blocked)/<digest of "good">/a.fits` (today's assert says `good`); `save` to the same path; remove the blocking file; `load`: `refused == []` and the bytes read `b"good"`. Save As to `other.darkroomz` while blocked: `other` alone loads `b"good"`. Delete the resources folder of an open archive, save, load: the bytes are back. A document naming an entry held nowhere: the save is Ok, `missing` holds that one name, and the saved file still names it.
  - **Needs:** lands with DCO3, DCO4, DCO11, DCO12, DCO13, DCO15

- [ ] **DCO4: Opening or scanning an archive deletes unpacked files that other documents name.** *bug, data loss*
  - **Where:** crates/darkroom/src/core/io/document/resources/mod.rs:84-128, :234-249; crates/darkroom/src/core/io/document/resources/pack/mod.rs:59, :146; crates/darkroom/src/core/io/document/resources/tests.rs:97-148
  - **Defect:** the module doc says a placed compound names "the unpacked file's place in the library folder", and shared_library/mod.rs says a document's copy "opens anywhere"; `remove_unnamed` breaks both. A Publish or an edit can take the entry out of the library archive, and then the bytes are nowhere. The deletion is no recorded decision: it stands in `unpack`'s doc and one test assert.
  - **Who meets it:** a project that placed a library compound with a resource, once its author publishes a new version; a plain Save As from an archive
  - **Target:** delete `remove_unnamed` and the digest set. A load writes and never deletes. The cost, stale bytes in `-resources`, is what Go's module cache accepts, cleared by an explicit command alone (https://go.dev/ref/mod#go-clean-modcache); a person may delete the folder, as each open unpacks again and a save finds the entries in the archive (DCO1). Add that as a bullet of the module doc. Pack Resources then protects a project: `fn packs(path: &Path, root: &Path) -> bool` refuses only a file unpacked in the document's own `root`, so one in another document's resources folder is copied.
    Tests: `stale` still exists after the open. In pack/tests.rs a file at `other.darkroomz-resources/<digest of "aaaa">/a.png` packs to `doc.darkroom-resources/<same digest>/a.png`, and a second pack returns `[]`.
  - **Needs:** DCO1

- [ ] **DCO11: A bundled file changed after it was unpacked or hashed is archived under a digest it does not have, and the next open refuses it.** *bug, data loss*
  - **Where:** crates/darkroom/src/core/io/document/document_format.rs:84-92; crates/darkroom/src/core/io/document/resources/mod.rs:174, :279-296; crates/darkroom/src/core/io/document/error.rs
  - **Defect:** `unpacked_entry` takes the digest from the folder's name, an `extra`'s from an earlier read, and the copy compares neither. The author never sees it, as `is_file` skips the check on their side.
  - **Who meets it:** a person who edits an unpacked file in place, or exports a file still being written
  - **Target:** `write` copies a `ResourceSource::File` through `copy_hashed` and compares the digest with the name; a mismatch is `DocumentWriteError::ResourceChanged { path }`, carried as `DocumentSaveError::ResourceChanged { path }`, "{path} no longer holds the content it was bundled as", and the publish is dropped. An entry an archive holds is copied from there, so an edited unpacked copy cannot displace the original.
    Tests: unpack; make the file writable; change a byte; save in place: Ok, and the archive still holds `b"pixels"`. Then Save As with the source archive removed: `ResourceChanged`, and no file at the destination.
  - **Needs:** DCO1, DCO12

- [ ] **DCO3: Two unpacks of one archive at once: the loser reports a failure, and a library scan drops every refusal.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/io/document/resources/mod.rs:174, :228-231; crates/darkroom/src/core/shared_library/mod.rs:74-78, :102-107; crates/darkroom/src/gui/app/mod.rs:812
  - **Defect:** `prepare_destination` (crates/common/src/fs/mod.rs:289) opens an existing destination for writing, and the winner's is read-only, so the loser gets `RefusedEntry::Write`. `scan` reads `loaded.document` and `loaded.manifest` and never `loaded.refused`.
  - **Who meets it:** two windows following one library folder, or an Open of a library file during a scan; any read-only library folder for the silent half
  - **Target:** `Staged::commit` holds "already there is success" once, for unpack and pack. The scan keeps refusals:
    (Declared in the proposal.)
    `report_library_scan` logs each and counts files that did not load apart from resources not unpacked. Tests: two `Staged` of `b"good"` read before either commits, then both committed: both return the same path, the file is read-only and no `.tmp` is left in the root. A library archive with a lying entry: `scan` lists its compound and one `ScanProblem::Resource` with `DigestMismatch`.
  - **Needs:** DCO12

- [ ] **DCO13: A project with an ordinary `resources` folder beside it warns of refused entries at each open.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/io/document/resources/mod.rs:104-110, :166-170
  - **Defect:** the prefix test alone decides; `digest_of` then refuses `resources/logo.png`, while `resolve` makes the path right. The warning is false, and with DCO1 a false refusal would also be mapped to a wrong place.
  - **Who meets it:** any person whose archive names a file in a `resources` folder beside it
  - **Target:** only a value `ResourceName::parse` takes names an entry; any other is a relative path as in a plain document. `RefusedEntry::Unnamed` stays for `enclosed_name` alone.
    Test: `resources/../escape`, the upper-case digest and `resources/logo.png` give `refused == []` and leave the value as it was.
  - **Needs:** lands with DCO1

- [ ] **DCO10: Each save of an archive reads and deflates every bundled file again, on the UI thread.** *perf, cost*
  - **Where:** crates/darkroom/src/core/io/document/document_format.rs:84-92
  - **Defect:** the loop deflates every bundled file at each save with no reuse; `save_document` runs in the frame. No timing was taken.
  - **Who meets it:** any person who saves a `.darkroomz` that bundles large frames
  - **Target:** DCO1's raw copy. An entry in the archive being replaced, or in the one the file came from, is copied compressed; only a file new to both is deflated. The save itself stays on the frame: a save off the frame needs a dirty flag against a moving document and a quit that waits, on the path that must never lose work. Refused: `ZipWriter::new_append` into the live file, which is no atomic replace.
    Test: a resource stored uncompressed in the replaced archive is still `CompressionMethod::Stored` after a save, which a deflate from disk would change. M2 times it for the journal.
  - **Needs:** DCO1

- [ ] **DCO5: A save overwrites what someone else wrote to the file since it was opened, without a word.** *bug, data loss*
  - **Where:** crates/darkroom/src/core/open_document/mod.rs:59-62 (`path`), :342, :438; crates/darkroom/src/core/io/document/mod.rs:59, :180; crates/darkroom/src/core/io/document/error.rs:76; crates/darkroom/src/gui/app/mod.rs:568-639
  - **Defect:** darkroom has no use of `FileIdentity`, no compare before a publish, and no document that records the choice.
  - **Who meets it:** any person with one project or library file open in two windows, beside an agent's session, or in a synced or git folder
  - **Target:** compare length and modification time alone, not `FileIdentity`. Its change time moves on a metadata change (a Finder tag, a chmod, a sync client's attribute), and some network mounts give new file ids, so each would ask for nothing. VS Code compares the same two (`etag`, https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/common/files.ts). Cost, stated in the doc comment: a replacement of equal length and time goes unseen.
    (Declared in the proposal.)
    The compare runs at the end of the `fs::publish` closure, after a long archive write and just before the rename; a missing file is no conflict. Cmd+S passes `IfUnchanged`. Save As passes `Always`, as its dialog asked about the replace. On `ChangedOnDisk` the app raises `DocumentDialog::Conflict(ConflictPrompt)` (DAS2), in `gui/app/conflict_dialog.rs`: "“a.darkroom” changed on disk since it was opened", with Cancel, Overwrite and Save As…, the last the default: Return must not destroy the other version. A Save answered in the discard prompt that meets the conflict leaves the document dirty, so the quit or open stops and this modal shows.
    Tests: load, write other bytes of another length, save with `IfUnchanged`: `ChangedOnDisk`, the other bytes still there, `is_dirty()` true; `Always` writes ours; two saves in a row meet no conflict; a deleted file saves.
  - **Note:** Vim (https://vimhelp.org/editing.txt.html), VS Code and gedit all ask
  - **Needs:** DAS2 and XDU-8 (the dialog)

- [ ] **DCO14: A crash loses all work since the last save; nothing keeps a recovery copy.** *structure, data loss*
  - **Where:** Cargo.toml:200; crates/darkroom/src/core/runtime_host/mod.rs:342; new crates/darkroom/src/core/io/recovery/mod.rs; crates/darkroom/src/gui/app/mod.rs
  - **Defect:** `panic = "abort"` in release; no autosave, journal or recovery in the crate, docs/TODO.md or docs/ISSUES.md.
  - **Who meets it:** any person whose release build aborts on a panic, faults in a native library or is killed for memory while edits are unsaved
  - **Target:** (Declared in the proposal.)
    - `App` holds `recovery: Option<Recovery>`, over `platform::config_dir()/recovery`. `None` in a driven session, which neither reads nor writes a person's files, and where the folder is not there and cannot be made, which is logged.
    - A session owns `<id>.ron` and holds a lock on `<id>.lock` (std `File::try_lock`, behind `common::fs`) for its life, so a file whose lock is free is a crashed session's.
    - One rule: while the document is dirty and `content_revision` differs from the one written, write at most every 30 s, the document cloned on the frame, encoded and published on a thread named `recovery-write`; `Ui::request_repaint_after` wakes an idle window for it. One file a session, one write in flight.
    - A save, a discard, a document replaced and a clean quit remove it.
    - At launch, `DocumentDialog::Recover(RecoverPrompt)` (DAS2) over what `LeftBehind::claim_all` took: "Darkroom closed with unsaved changes to “x”", with Later, Discard and Restore, the last the default. Discard removes that copy and asks about the next. Restore opens it dirty, with its path and stamp, and hands the copy to `Recovery::restored`, so it goes only when this session's own copy is on disk. Later, Esc and Restore keep the rest for the next launch.
    - A copy that does not load is logged and left where it is.
    - Tests: written at 30 s on the stepped clock and not at 29; no second write with no edit; gone after a save; a copy whose lock is held is not offered, nor one a second launch has claimed; restore gives an equal document, dirty, with its path, and the old copy stands until the new one is written; of 11 copies the oldest goes.
  - **Saved format:** a new recovery file; documents unchanged
  - **Needs:** DCO5 for the stamp, DAS2 and XDU-8 for the dialog

- [ ] **DPW5: A save name with a dot loses what follows the dot.** *bug, wrong result*
  - **Where:** crates/darkroom/src/gui/dialogs/mod.rs:127-142
  - **Defect:** `"M31 2.5h"` has extension `5h`, so `set_extension("png")` gives `M31 2.png`. `unconfirmed_target` asks only when that file exists. Blender replaces only a known image extension and appends otherwise, as "Removing *any* extension may remove part of the user defined name" (`do_ensure_image_extension`, https://github.com/blender/blender/blob/main/source/blender/blenkernel/intern/image_format.cc).
  - **Who meets it:** any person who types "M31 2.5h" or "stack.r" in a save dialog that adds no extension (the Linux portal), and every queued answer of a driver on any system; three names can become one file
  - **Target:** `SavedFile::extended`, by the tail of the file name:
    1. one of this kind's extensions, without regard to case: kept;
    2. an extension the app itself writes (`DocumentFormat::ALL` and `png`, one `const WRITTEN: [&str; 3]` beside `SavedFile`), or an empty one ("scene."): replaced by the default type's;
    3. anything else: `.` and the default type's extension appended to the whole name.
    Doc: "in place of another the app writes, and after any other name, whose dot is the person's".
    Tests: PNG "M31 2.5h" -> "M31 2.5h.png"; a `fits` kind "stack.r" -> "stack.r.fits" and "stack.g" -> "stack.g.fits"; PNG "view.darkroom" -> "view.png" and "view.PNG" unchanged (both pinned today); PNG "view." -> "view.png"; project "scene.json" -> "scene.json.darkroom" (pinned today as "scene.darkroom"; the case changes).
  - **Note:** The doc states the replacement with no reason, and it loses typed text

- [ ] **DAS13: Pack Resources and a bundling Export copy whole files on the UI thread.** *io, cost*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:424-453, :589-619, :1026; crates/darkroom/src/core/io/document/resources/pack/mod.rs:59; new crates/darkroom/src/core/io/document/file_job.rs
  - **Defect:** both run from the frame's command path and read, hash and write every byte, with a file sync each. `App::is_busy` counts previews alone. The size reads of `ExportDialog::new` are one stat a path: leave them. No timing was taken; 100 files of 50 MiB are 5 GB read and 5 GB written, seconds on any disk.
  - **Who meets it:** any person who packs or exports a project with many or large frames
  - **Target:** a background job, not a modal. No port is skipped because its value changed meanwhile: the job maps files to copies, and the edits are read off the document as it stands when the job lands. Split `pack` in three:
    (Declared in the proposal.)
    `Copies` is a `BTreeMap<String, String>` in a named struct. An export builds its document and manifest on the frame and hands them over owned. `App` holds `job: Option<FileJob>`, one at a time; a second command while it runs warns. The thread is `resource-job` and wakes the window through `Wake`; `is_busy` counts the job, so a driver settles on it. The status bar reads "Packing 12 of 100" or "Exporting 1 of 3"; the File row reads "Cancel Pack" while a pack runs. New and Open cancel a pack and leave an export. A quit cancels a pack and lets an export finish: `Drop` cancels or not by `kind`, then joins.
    Tests: `pack_resources_points_the_paths_at_the_copies_as_one_edit` frames until the app is idle, then holds its asserts. An input repointed while the job runs keeps its new path, and the others move as one undo entry. A cancelled token gives `PackError::Cancelled` and no temporary file.
  - **Needs:** DCO12, DCO15; M2 (a frame under 100 ms refutes the need)

- [ ] **DCO9: A project opened by `darkroom ../p/a.darkroom` saves the files picked in its own folder as absolute paths.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/open_document/mod.rs:377; crates/darkroom/src/driver/mod.rs:147; crates/darkroom/src/gui/dialogs/mod.rs:265
  - **Defect:** POSIX `std::path::absolute` keeps `..`; `relative_to` (saved_paths.rs:87) strips the folder by its parts, so `/p/m31.fits` against `/w/../p` stays absolute. Folding `..` as text is refused in that fn's doc, rightly, so the file system must resolve it once, at entry.
  - **Who meets it:** any person on Linux or macOS who launches with a path through `..`, and an agent's open with one
  - **Target:** one fn beside `load`, used at all three sites in place of `path::absolute`:
    (Declared in the proposal.)
    It is `path::absolute`, then, when a component is `ParentDir` and there is a file name, `fs::canonicalize(parent)?.join(file_name)`. Windows folds `..` in `absolute`, so it never meets a `\\?\` path. dialogs keeps its fallback to the path as given.
    Test: launch with `<dir>/sub/../a.darkroom`, `sub` made: `open.path()` is `<canonical dir>/a.darkroom`, and `<canonical dir>/x.fits` on an input is saved as `x.fits`. With `sub` missing, the launch reports `load failed`.

- [ ] **DCO16: One path that is not Unicode stops every preference from being saved.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/io/preferences/mod.rs (`save_to`)
  - **Defect:** serde refuses such a `Path`, so `save_to` returns `Serialize` at each change. Four fields can hold one: `document_path`, `recent`, `library_folder` and `ml_models`. A guard on the first two is not enough.
  - **Who meets it:** a person on Linux with a document, a library folder or a model under a name that is not UTF-8; rare
  - **Target:** one place no setter can miss: `fn storable(&self) -> Cow<'_, Self>` in preferences/mod.rs, called by `save_to`, is `self` without each path whose `to_str()` is `None`, logged by name once left out. The session keeps them in memory, so File ▸ Recent still lists the document. `RecentDocuments` gains `fn retain(&mut self, keep: impl FnMut(&Path) -> bool)`. Refused: a lossy or byte form in a file a person edits.
    Test: preferences with `platform::internals::non_unicode_name(0)` in all four fields, `"a.darkroom"` noted too, and `load_last_document: false` save, and load back with those paths gone, `recent` = `["a.darkroom"]` and `load_last_document` false.

- [ ] **XTE2: No test fails a document save, so nothing holds "the edits stay unsaved, and a quit stops".** *test*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:1161; crates/darkroom/src/core/open_document/tests.rs
  - **Defect:** "save failed" occurs in tests only as sample text of the status log and the status bar. `save_to` sets `path` and `dirty` after the `?`, so the code is right today.
  - **Who meets it:** a regression here would lose a person's work at a quit on a full disk
  - **Target:** one more case in `a_handed_in_document_waits_on_the_prompt_and_its_answer`: the open document's path is `dir/gone/scene.darkroom`, a folder that does not exist, and it is dirty; the prompt holds the open of `handed`; the answer is Save. Expect the path still `dir/gone/scene.darkroom`, `is_dirty()` true, `handed` not opened, and a status line starting `save failed: `. Then `save_document(&dir.join("gone2/b.darkroom"))` keeps the old path. With DCO5, one more: the file changed on disk, the answer Save: still dirty, not replaced, the conflict modal up.
  - **Needs:** DCO5 for the last case

- [ ] **XTE5: `every_field_but_the_window_is_a_choice` leaves out four fields.** *test*
  - **Where:** crates/darkroom/src/core/io/preferences/tests.rs:172-189
  - **Defect:** `same_choices` compares 12 fields and the table edits 8; `recent`, `run_mode`, `memory_headroom` and `library_folder` are missing.
  - **Who meets it:** a setting that silently stops being saved
  - **Target:** an array of 12, with `|p| p.recent.note(Path::new("c.darkroom"))`, `|p| p.run_mode = RunMode::Manual`, `|p| p.memory_headroom = MemoryHeadroom::Gib(3)` and `|p| p.library_folder = Some(PathBuf::from("lib"))`.

## Batch 7: Compounds and the shared library

Files: `darkroom`: `core/clip`, `core/document`, `core/edit`, `core/io`, `core/shared_library`, `gui/app`, `gui/command`, `gui/frame`, `gui/pane`, `sample/sample.darkroom`; `scenarium`: `graph`, `library`.

- [ ] **SCD-2: An interface's enum default outside its enum passes the retype and the load, then aborts the app when the port is drawn or the compound placed.** *bug, crash*
  - **Where:** crates/darkroom/src/core/edit/port_edit.rs:118-131 (`Retype`), 91 (`apply`); crates/scenarium/src/library/mod.rs:248-271; crates/scenarium/src/graph/graph_set/mod.rs:541; crates/scenarium/src/graph/reconciled.rs; crates/darkroom/src/core/document/load_report.rs; callers crates/darkroom/src/gui/pane/interface_card.rs:179 and crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:277
  - **Defect:** the retype reaches the panic today, with no damaged file. In the card, type `Blend Mode`, default "set" gives its first variant. Retype to `Clamp`: `Interface::checked` accepts any enum literal (`|_, _| true` in `Ports::check`), so the default stays. The next draw reaches `const_editor/mod.rs:182`, `.expect("an admitted enum literal names a registered variant")`. Both enums are registered (crates/lens/src/image/nodes/mod.rs:26, 30), and `Library::data_types` offers every enum in the combo.
  - **Who meets it:** any person who, in the inspector, gives an input of an enum type a default and retypes it to another enum; also a document whose enum lost a variant
  - **Target:** (Declared in the proposal.)
    `admits_default` is `accepts_const` at `Strictness::Declared` with the registry's variant check. `Retype` clears the default it refuses, in place of the trial `Interface::checked`; `Default` with a value it refuses changes nothing. `GraphSet::reconcile` starts with it: each interface input whose default it refuses loses the default, through `Interface::checked(ports)` and `with_event_ports`, so the derived boundary ports stay in step. The entry of a library definition and a publish go through `reconcile`, so both are covered.
    Tests: scenarium, enum E of ["New"], an input with default `Enum("Old")`: after the reconcile no default, and the report of that compound is exactly that repair; default "New": no repair; E unregistered: the default stays. darkroom: enums A ["x"] and B ["y"], an input of A with default "x" retyped to B has no default; A ["x"] to B ["x", "y"] keeps it.

- [ ] **DPW4: The path button of an interface input's default does nothing.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/node_ui/const_editor/mod.rs; crates/darkroom/src/gui/pane/graph_ui/node_ui/input_field/mod.rs:60-105; crates/darkroom/src/gui/pane/interface_card.rs:352-393; crates/darkroom/src/gui/frame/app_command.rs:136-151; crates/darkroom/src/gui/app/mod.rs:476-512
  - **Defect:** the editor draws the button and returns `None` for its click; the node's own field polls the button's id from outside to raise the dialog, and the card has no such poll.
  - **Who meets it:** any person who sets a default on a compound's directory or file input: "set" gives an empty path and the button is dead
  - **Target:** the editor answers its own click, so no host can miss it.
    (Declared in the proposal.)
    `App::pick_input_path` answers `InterfaceDefault` with `CompoundIntent::SetInterface` built by `PortEdit::Default { port, value: Some(value) }.apply(interface)`; a compound gone meanwhile gets nothing. The poll in input_field goes.
    Test: a compound with a Dir input, "set", press the button, answer "/data/in" → its default is `FsPath("/data/in")`; the same press on a node's Dir input still sends `PathPickTarget::Input`.

- [ ] **SCG-2, DED9: An Update from the library is not held to the nesting and size bounds, and the next compile panics.** *bug, crash*
  - **Where:** crates/scenarium/src/graph/graph_set/mod.rs:343-412 (`admit_nodes`), 675-685 (`would_recurse`), 706-722 (`walk`, `shapes`); crates/darkroom/src/core/edit/compound_intent/mod.rs (`Update` arm); crates/darkroom/src/core/edit/error.rs:30; crates/darkroom/src/gui/app/mod.rs:837-860
  - **Defect:** `admit_nodes` has three production callers (crates/darkroom/src/core/edit/graph_intent/mod.rs:336, 547, 814), none on the Update path. `replace_compound` checks the interface alone, and `Document::validate` has no bound. crates/scenarium/src/exec/compile/mod.rs:211 panics in every build, and release is `panic = "abort"` (Cargo.toml:200).
    The question comes before any step, so it needs no rollback: `bring_into` only reads the document.
  - **Who meets it:** any person whose document places a library compound near 8 levels or 2^16 nodes when the library's version grows; for a followed one a landing scan is enough, with no click
  - **Target:** (Declared in the proposal.)
    `admit` walks the union of held and incoming ids. A compound's children are those of its incoming graph, else its held one, less `removed`, plus `added` in the edited graph. A closing instance is `Recursive`. It then takes shapes in post order and asks `rejection` of `first`, the main graph, and the compounds in id order. `first` is the edited graph for the two node questions, which keeps today's order, and `Main` for definitions. `would_recurse` goes, as the walk answers it. `validate_with` and `reconcile` keep `walk` and `shapes`.
    The `Update` arm: parse and bring into (no write); `admit_definitions` with each brought compound and the definition under `id`; on refusal return `EditRefusal::Update` with no step and no learned type name; else land as today.
    `follow_library` counts the updates that landed, those whose `synced.library` is the entry's digest after the edits, and says "updated" only for a count above 0, so the refusal stays on the status bar.
    Tests. scenarium: compounds 2..=8 chained, 8 holding a `src`, the main graph placing 2 (8 levels); `admit_definitions` of 8 placing a new 9 that holds a `src` is `Err(TooDeep { graph: Main, levels: 9 })`; with the main graph placing 3, `Ok(())`. A definition that places the compound holding it is `Err(Recursive)`. darkroom: the same as an `Update`: document unchanged, no step, `facts.refused == Some(Update(TooDeep { graph: Main, levels: 9 }))`.
  - **Needs:** DED6 + DCO7 for `Entered` (or the same order over today's functions)

- [ ] **DED13: Replace and Make Unique are refused past half the size bound, because the node they replace is counted too.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/edit/graph_intent/mod.rs:544-548, 811-815
  - **Defect:** both call `admit_nodes(graph_id, [&with])` with the old node still in the graph. The recursion half is right either way.
  - **Who meets it:** a person who replaces, or makes unique, an instance that expands into more than half of 2^16 nodes; rare
  - **Target:** both call `graphs.admit_replacement(graph_id, node_id, &with)` (SCG-2 + DED9), an edit with `removed: Some(node_id)`. Test on the 2^16 fixture: the main graph at exactly `MAX_NODES` with instance `n(1)`; `admit_replacement(Main, n(1), &instance of an equal compound)` is `Ok(())`, while `admit_nodes(Main, [&the same])` is `Err(TooLarge { .. })`.
  - **Needs:** SCG-2 + DED9

- [ ] **SCG-7: The expansion bound counts func nodes only, so instances of func-less compounds expand without limit.** *bug, crash*
  - **Where:** crates/scenarium/src/graph/graph_set/program_shape.rs:14-53; crates/scenarium/src/graph/graph_set/mod.rs:17-22 (decision text); crates/scenarium/src/graph/error.rs:58, 178
  - **Defect:** an instance weighs `inner.node_count`, which is 0 for a compound with no func, while the compile and `GraphSet::instances` visit each instance. `reconcile` and `admit_nodes` accept 32 instances a level over 7 levels: 32^7 = 3.4e10 visits. A document file is another person's data, so the bound has to hold for it.
  - **Who meets it:** a person who opens a crafted file, or one with empty compounds nested about 7 deep with many instances each; contrived by hand
  - **Target:** `NodeKind::Instance` weighs `inner.node_count.saturating_add(1)`; `node_count` is documented as "the program nodes and the instances it expands into, all a compile visits". Boundary nodes stay 0, at most a small number a compound. Texts: "would expand into {node_count} nodes and instances, past {max}" and "it makes the program larger than {max} nodes and instances".
    Tests, 32 instances a level: compounds 1..=4 weigh 0, 32, 32 x 33 = 1 056, 32 x 1 057 = 33 824; a fifth compound takes one instance of 4 (33 825) and refuses a second, `TooLarge { node_count: 67 650 }`.
    Two fixtures move. `a_program_past_the_node_bound...`: 255 `src`s in 1, 255 instances of it in 2 (255 x 256 = 65 280), the main graph with `src`s n(1)..=n(256) and an instance n(1000) (65 281), 65 537 in all, and the instance goes. `an_add_inside_a_compound...`: 254 `src`s in place of 255 in compound 1 and in the main graph: 256 x 255 = 65 280 in 2, 65 280 + 1 + 254 = 65 535 in the main graph, so one more is admitted and two give 65 537; two more in 1 give 256 x 257 + 255 = 66 047, the number asserted today.

- [ ] **DED7: A definition from a clip or a library file enters with a view nobody repaired.** *bug, crash*
  - **Where:** crates/darkroom/src/core/edit/bring_in.rs:59-80; crates/darkroom/src/core/document/mod.rs:595-612, 772-860 (`repair_view`, `repair_ties`); crates/darkroom/src/core/document/graph_view.rs
  - **Defect:** `Document::reconcile` repairs the graphs, then each view; `bring_in::reconcile` repairs the graphs alone. The set's reconcile can add a boundary node (`add_missing_boundaries`), which no carried view places, move ports by a redirect, and drop impossible ghosts. A scan loads with no reconcile by decision. `OpenDocument::land` checks views in debug only.
  - **Who meets it:** latent: a hand-edited or damaged library file or clip, or the first func redirect a build ships, which moves a wire off its saved route
  - **Target:** `repair_view` and `repair_ties` become `impl GraphView { pub(crate) fn repair(&mut self, held: &CoreGraph, push: &mut impl FnMut(ViewRepair)) }` in graph_view.rs, beside `validate`. `Document::reconcile` calls it for each graph, and `Entered::parse` for each definition after the set's reconcile, logging each repair at info as it logs graph repairs. Test: a carried definition whose view lacks one placement and holds a route to a wire its graph lacks enters with that node at `NodePlacement::default()`, no such route, and a document that validates.
  - **Needs:** one function with DED6 + DCO7

- [ ] **SCG-3: A compound's digest leaves out its events and its trigger.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/graph/graph_set/digest.rs:68; crates/darkroom/sample/sample.darkroom:902
  - **Defect:** `Interface::eq` and `InterfaceRepr` (crates/scenarium/src/graph/interface.rs) hold `ports` and `event_ports`; the digest writes `ports()` alone. `bring_in` and `SharedLibrary::add_file` read the digest as equality too.
  - **Who meets it:** any person who renames, adds or removes an unwired event or the trigger of a shared compound: the pane says "in sync" and offers no Publish, and followers never get it
  - **Target:** replace the line by `write(&encode(&compound.decl.interface));`. `Interface` serializes exactly its saved fields, so a field added later is covered without an edit here. Test, in `a_digest_names_the_definition_and_not_its_ids`: five definitions (base, an added event, that event renamed, a trigger, that trigger renamed) give five pairwise different digests; a second base equals the first.
  - **Saved format:** every `synced` digest changes; the sample's two values are rewritten, or `the_sample_project_opens_clean` fails
  - **Needs:** land with DED6 + DCO7, one rewrite of the sample

- [ ] **DED6, DCO7: A copy nobody edited reads "changed here", so a follower silently stops following and a second place copies the definition again.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/shared_library/mod.rs:176-222, 268-290; crates/darkroom/src/core/edit/bring_in.rs:35-145; crates/darkroom/src/core/document/compound_side.rs:35, 44; crates/darkroom/src/core/edit/compound_intent/mod.rs (`Synced`, `NewCompound`, `Add`, `Update` arms); crates/darkroom/src/core/document/mod.rs (`reconcile`); crates/darkroom/src/core/io/document/mod.rs (`load`, `write`); crates/darkroom/src/core/io/document/saved_paths.rs:27; crates/darkroom/src/gui/pane/graph_ui/pane_header.rs:153-175, 313-333; crates/darkroom/src/core/clip/mod.rs:150; crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/node_palette.rs:128; crates/darkroom/sample/sample.darkroom:902
  - **Defect:** `synced` is the library's digest and is compared with the local one, though entry (`strip_output_paths`, `take_path_defaults`, the reconcile's seeding and ghosting) and a reload (`resources::unpack`, `saved_paths::resolve`, `Document::reconcile` seeding a gained port) change bindings, which the digest covers. The header prints only "follows the library" for a follower (`side.follows` branch), so the stop is silent.
    A pair of digests alone still breaks at the next load, when paths move or a func gained a port. A digest taken with its paths mapped does not cover the seeding, and moves on Save As into another folder.
    Also, Follow is offered on `InSync`, which holds by equality with `synced: None` (a compound pasted from another document, clip/mod.rs `synced: None`). The next library change then reads `ChangedInBoth`, and that follower never updates either.
  - **Who meets it:** any person who places a library compound that holds a save path, or follows one that reads a bundled file and reopens a `.darkroomz`, or follows one whose func gained a defaulted input in a later build
  - **Target:** (Declared in the proposal.)
    Rules:
    1. `SyncState::of`: `local == library` is `InSync`. With `None`, `ChangedInBoth`. Else `(local == synced.local, library == synced.library)`: (true, true) `InSync`, (true, false) `UpdateAvailable`, (false, true) `ChangedHere`, (false, false) `ChangedInBoth`.
    2. **A change of form that is no edit settles the copy.** Three places run `let ids = doc.untouched(); ..change..; doc.settle(&ids)`: `io::document::load` around unpack and resolve; `Document::reconcile` around its whole body; `io::document::write`, where the ids come from the document in memory and the settle runs on the copy it encodes. So a file holds the digest of the form it writes. `SavedPaths::of` becomes `apply(self, document: &mut Document, path: &Path)` on the copy `Bundle` owns (DCO1), which drops a second clone. The library's half stays the digest of the entry as loaded.
    3. `Add` lands the insertion, then, when `library` is some, a `SetSide` step with `Synced { library, local: document.graphs.digest(id) }`. `Update` ends in the same step. The local digest is always taken from the document, as a nested definition may resolve to a held one of another digest.
    4. `bring_into` takes the held definition for the incoming one when the held digest equals the entered digest, or when `library` is some and `SyncState::of(held.synced, held digest, library) == InSync`.
    5. The header's Follow click queues what brings the copy level, then `SetFollows { follows: true }`: `Synced { id, library: entry.digest }` on `InSync`, `Update` on `UpdateAvailable`.
    6. After a publish the library half is the digest the next scan will read (see DCO6).
    `node_palette` and `Clip::paste` call `Entered::parse(..).bring_into(document)`; a clip passes `library: None`. `bring_in::reconcile` and the free `bring_in` go.
    Tests:
    - the table of `a_copys_standing_reads_off_three_digests` with pairs, plus: pair (L, M) with local M, library L is `InSync`; library L2 is `UpdateAvailable`; local X, library L is `ChangedHere`; local X, library L2 is `ChangedInBoth`; pair (L, M) with local L2 and library L2 is `InSync`.
    - `Export`, a library compound with a Save input holding a constant and no default: after a place the state is `InSync`; a second place adds no compound (`compounds().len()` stays 1); a follower takes two library changes in a row.
    - a follower whose definition reads `resources/<d>/f`, saved to `.darkroomz` and reopened: `InSync`, and `follower_updates` names it once the library moves.
    - a follower saved against func F with input {1}, opened with F {1, 2 default 9}: input 2 holds 9 and the state is still `InSync`.
    - a pasted copy equal to the library, followed: a library change gives `UpdateAvailable`.
    - `the_sample_project_opens_clean` compares `synced.local`.
  - **Saved format:** `synced` in a compound's side goes from `Some("<hex>")` to `Some((library: "<hex>", local: "<hex>"))`; an older file with a synced compound does not load. crates/darkroom/sample/sample.darkroom:902 is rewritten with the digests of SCG-3 in both fields
  - **Needs:** SCG-3 (one rewrite of the sample's digest), DED7 (same function)

- [ ] **DED10: Make Unique of a followed compound makes a read-only copy that follows nothing.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/edit/make_unique.rs:38-39
  - **Defect:** the side is cloned whole but for `through`, so `follows`, `shared` and `synced` go under a fresh id no library entry has. `follower_updates` finds no entry, and `read_only` answers `Follows`. The header offers Make Unique wherever a compound has more than one use.
  - **Who meets it:** any person who gives an instance of a followed compound a copy of its own, in order to edit it
  - **Target:** `CompoundSide { view: held.view.clone(), through: None, shared: false, synced: None, follows: false, locked: held.locked }`, written out, so a new field asks the question again. The lock travels: its tooltip says "in every copy", and a place keeps it. Test: extend `make_unique_gives_the_picked_instance_a_copy_of_its_own` with an original marked shared, synced and following: the copy's marks are `SideMarks { shared: false, synced: None, follows: false, locked: false }`, an `AddNode` in it lands, and the original keeps its marks; a locked original gives a locked copy.

- [ ] **SCG-5: A library update that adds an input leaves every existing instance without its default.** *bug, wrong result*
  - **Where:** crates/scenarium/src/graph/interface_change.rs:5-23 (decisions), 43-60, 124-291, 299-380; crates/darkroom/src/core/edit/step/set_interface.rs (`facts`)
  - **Defect:** `plan_interface` records refused wiring and named ghosts alone. No later load seeds an instance, as `Before::of` needs a func (`node.declared_func()?`). The module's own text says an update acts "as a func update does", and a func update seeds and drops defaults (crates/scenarium/src/graph/mod.rs, the two "default" bullets).
    Doing it for `RefusedFate::Ghost` alone would leave the same hole in a person's own edit: exposing an inner input that held 0.7 turns the constant into a wire from a new port no existing instance holds, so each stops running or changes result.
  - **Who meets it:** any person whose followed or updated library compound gains an input with a default: the document stops running, or runs with another result than a new instance gives
  - **Target:** one rule for both fates: **an input the edit gains takes its default on each instance, and a constant that was the old default is no wiring of yours.**
    (Declared in the proposal.)
    For each node of a graph that places `id`: an input of the new interface the old one lacks, `Unbound` and with a default, gives `{ None, Some(default) }`. A refused constant equal to the old port's default goes here and not into `refused`: `{ Some(old), the port's new default if the interface still has it }`. `write_interface` asserts one side and writes the other, `InputState::Live(Const)` or `Unbound`. `is_empty` and serde (`serialize_pairs`) take the new map in; `SetInterface::facts` sets `binding_kind` when any graph has one; the dropped and ghosted counts leave it out. A kept ghost on a returning port stays, as the input is not `Unbound`.
    The first decision gains: "and the defaults of the ports it gains or takes". The third (SCG-9) reads "The plan reads the graphs under a copy of the declarations".
    Test: interface {1: default 5} to {2: default 0.5}, instance A holding 5 on 1, B holding 7. With `Ghost`: A has nothing on 1 and 0.5 on 2; B has a ghost 7 on 1 and 0.5 on 2. With `Drop`: B has nothing on 1 and 0.5 on 2. `ChangeSide::Before` gives back an equal set under both.

- [ ] **DED4, SCD-3: Exposing or collapsing an input loses its default, picker, span and need, and Expand then panics on a constant the inner input refuses.** *bug, crash*
  - **Where:** crates/darkroom/src/core/edit/port_edit.rs:69-75, 91-96, 160-173; crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:237-279; crates/darkroom/src/core/edit/collapse/mod.rs:165-200, 296-392; crates/darkroom/src/gui/pane/interface_card.rs:95-110, 350-397; crates/darkroom/src/gui/command/mod.rs:463-469
  - **Defect:** both sites build `InputDecl::optional(name, type)`, against crates/scenarium/src/decl/ports/mod.rs:4-6, the `Interface` doc and port_edit.rs:5-7. Expand binds the instance's constant onto the inner input; `validate::seed_bindings` asks `admit_onto`, gets `ConstMismatch`, and `commit` panics on `Malformed`.
    Only constants can fail there: a wire fits two steps exactly when it fits one (`DataType::compatible_with` is transitive over scalars and file kinds, and `Any` feeds `Any` alone). A `Null` on an optional interface input over a required inner one fails the same way.
    The interface card also edits a default with `domain: &ValueDomain::Any`, so once ports keep a domain a `Custom` picker default has no editor. An `Int` constant on a `Float` input is authored but no declared default, and `PortEdit::apply` answers a refused interface with the old one, so the wire queued beside it would name a port that is not there and panic.
  - **Who meets it:** any person who exposes or collapses a spanned or picker input, sets the instance's plain field outside it, and expands the instance (panic); or exposes a preset picker such as `Detection`, which then cannot be set on the instance at all
  - **Target:** (Declared in the proposal.)
    `exposed_input`: when every consumer has type `data_type` and one same domain, it is the first consumer's declaration whole (name, description, `const_only`, default, domain), with `required` and `const_only` each true if any consumer's is. Otherwise `optional(first name, data_type)` with those same two. A path input's default is left out: it is the machine's, and `Document::map_paths` visits no interface default.
    - The gesture calls it with the one input. When that input holds a constant that is no path and `library.admits_default` (SCD-2) takes it as the port's default, the constant replaces the default. With SCG-5 (a) every existing instance then runs as before. A const-only input stays refused by the drag. An exposed output takes `output.port.clone()`, description included.
    - `collapse` calls it with the consumers of each crossing and the source's type. Its outputs take the declaration whole. A const-only consumer can only be fed by a const-only `Inputs` port, so the new port and its two wires are admitted; today's plain port panics there with `WiredConstOnly`.
    - `interface_card`: `RowDefault::Input(&InputDecl)`; the editor gets `&input.domain`, and "set" seeds `library.default_const(input)`.
    - The constant Expand cannot place stays as a ghost (DED5's `KeepInput`), so nothing is lost and nothing panics.
    Tests: exposing an optional `Float` in [0.5, 4.0] with default 1.0 and no constant gives an interface input equal to that declaration; holding 2.0, the same with default 2.0. The `Detection` case gives an instance input for which `takes_const` is true and whose domain is the picker. Two consumers with spans [0, 1] and [0, 10] give domain `Any` and no default. DED5's test holds the constant that does not fit.
  - **Needs:** SCD-1 (`default_const` inside the domain), SCD-2 (`admits_default`), SCG-5; Expand's other half is DED5

- [ ] **SCG-6: Publish reads the author's definition against the library file's older manifest and changes it.** *bug, wrong result*
  - **Where:** crates/darkroom/src/core/shared_library/mod.rs:227-254
  - **Defect:** `Before::of` (crates/scenarium/src/graph/load.rs:37) reads the file's manifest for every node of the set, the author's included; `seed_defaults` (load.rs:597) seeds a port that manifest lacks. With `Manifest::default()` in the second pass, a ghost it makes takes no saved name (`note_ghosts` reads `before`). `file.graphs.manifest(library)` lists every port as it is now, so nothing counts as gained and ghosts keep their names. The file's own instances of the compound get neither the names nor the defaults an Update gives them, as `put_compound` skips the interface edit.
  - **Who meets it:** an author who cleared an input that its func gained after the library file was last saved, then publishes; every follower then gets the default back
  - **Target:** the merge inside `publish` (DCO6), `fn merged(file: Loaded, document: &Document, id: CompoundId, library: &Library) -> Result<Document, PlacementRejection>`:
    1. `file.document.reconcile(library, &file.manifest)`: the file's own content against its own manifest.
    2. `file.graphs.admit_definitions(..)` with every definition of `document.graphs.placed_first(id)`; a refusal writes nothing.
    3. for each of them in that order: when the file holds the id, `plan_interface(id, new interface, library, RefusedFate::Ghost)` and `write_interface(.., ChangeSide::After)`, as an Update does; then `put_compound` and its side.
    4. `let manifest = file.graphs.manifest(library); file.reconcile(library, &manifest)`.
    Test: the file is saved with F {1}; F is now {1, 2 default 9}; the author's copy has 2 cleared. The written compound equals the author's, input 2 is `Unbound`; another node of F in the file holds 9; the file's main-graph instance of a compound whose interface lost input 1 keeps its 7 there as a ghost named as the old port.
  - **Needs:** SCG-2 (`admit_definitions`), SCG-5 (instances take new defaults)

- [ ] **DCO6: Publish writes the library file as the last scan read it, so it undoes a change the scan has not seen.** *bug, data loss*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:685-725; crates/darkroom/src/core/shared_library/mod.rs:222-255; crates/darkroom/src/core/shared_library/scanner.rs; crates/darkroom/src/core/io/document/resources/mod.rs:155-175
  - **Defect:** `published` clones `library.document(entry)`, the scan's copy, and `document::save` replaces the whole file. `LibraryScanner::watch` returns `None` on failure and the folder is then read at start alone. Also: the app marks only the published compound as synced, while the compounds it places are written over the library's too and keep a stale `synced`.
  - **Who meets it:** two people who share a library folder on a network share, or one person whose system gives no watch, publishing after the file changed
  - **Target:** (Declared in the proposal.)
    `publish` loads `path`; when the fresh document lacks `id`, or its digest is not `expected`, it writes nothing and answers `Moved`. The question the header asked is then always about what the write replaces. The returned digests are of the merged document after `relocate` for a `.darkroomz` and as it is for a `.darkroom`, so nothing is read back. `App::publish` queues one `CompoundIntent::Synced` per returned pair, in one batch, and calls `rescan` on success and on `Moved`. The write passes `Replace::Unchanged` with the stamp of that load (DCO5), so a change between the read and the write answers `Moved` too.
    Tests (TempDir): scan, then write the file with a second shared compound, publish the first: the file holds both. Change the first on disk after the scan: `Moved`, file bytes unchanged. Publish a definition reading an unpacked resource into a `.darkroomz`, scan: the entry's digest equals the returned one and the state is `InSync`. Publish C, which places D: both sides hold `synced`.
  - **Needs:** DED6 + DCO7, SCG-6

## Batch 8: Runs, events and the cache

Files: `darkroom`: `core/runtime_host`, `core/status_log`, `core/worker_bridge`, `gui/app`; `scenarium`: `builtin/worker_events_library`, `decl/func`, `exec/cache`, `exec/compile`, `exec/executor`, `internals`, `library`, `worker`.

SCE-1, SCE-2, SCE-7, DAS6 and DAS8 edit the same three functions of the worker and land as one change.

- [ ] **SCE-1: A cancel that lands in the run that starts an event loop ends the loop, or leaves it with only some of its sources.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/worker/worker_task/mod.rs:19-38, :86-96, :118-140, :142-206, :260-345; crates/scenarium/src/worker/active_event_loop/mod.rs (test constructor); tests: crates/scenarium/src/worker/worker_task/tests.rs, crates/scenarium/src/worker/tests/event_loop.rs, crates/scenarium/src/worker/tests/live_progress.rs:140-144
  - **Defect:** `apply_intent` empties `event_loop` before the run; `execute` arms whatever `armed_events` holds without reading `outcome.cancelled`; the next batch sees no loop and gives `Preserve`. `App::spend_run` sends Cancel then Previews on each edit. `void_runs` states that a loop command is not a run, and a cancel before the take keeps the start, so a cancel after it must too: which is why a cancel does not turn the loop off. A smaller form, reposting a start into the mailbox, fails: a Stop merged with it would find no loop and report no `Idle`.
  - **Who meets it:** any person with Events on in Run On Change who edits twice while a slow preview runs (the second edit's cancel ends the loop); or who presses Cancel Run during such a run
  - **Target:** (Declared in the proposal.)
    Rules. `for_intent`: Start gives Rebuild, Stop gives Stop, neither gives Rebuild when `Owed`, or when `Running` with a batch that clears or installs (DAS8), else Preserve. `next_batch`: while `Owed` it takes without waiting and returns `Batch` even for an empty take, so a cancel with nothing behind it runs the sources alone. After a rebuild's run: cancelled or `Err` drops `armed_events` and leaves `Owed`; nothing armed, or no run because the engine is empty, leaves `Off`; else `Running`. `Idle` is reported when the loop was on, the transition ended it, and no run followed. `executing_activity` answers `ExecutingEventLoop` for a rebuild or a running loop; `resting_activity` answers `EventLoop` when `is_on()`. So the Events toggle stays on through a rebuild and offers Stop Events. Each repeat needs a new cancel, so it is bounded; a retry after `Err` carries no node seed, the only cause of `ExecError`.
    Tests. The transition table takes `EventLoop` values (`ActiveEventLoop` gets a `#[cfg(test)]` constructor over an empty `JoinSet`) and gains `Owed` rows: none gives Rebuild, Stop gives Stop. `activity_is_reported_absolutely_and_in_order` becomes `[ExecutingEventLoop, EventLoop]`. event_loop.rs, one graph: `source` (counted body, event on a `Notify`), `subscriber` sink, `gate` sink declared last (the later-declared root runs first) that signals entry and waits. Settle the loop (source body 1), send `[update, sinks]`, wait for `gate`, `cancel()`, then per row send `[update]`, nothing, or `[StopEventLoop]`, and release: body count 2, 2, 1; a fire then runs `subscriber` in the first two; the third reports `Idle`. A second test: two sources, the cancel between their bodies: after the retry a fire of each runs the subscriber.
  - **Needs:** SCE-2, SCE-7 (same functions, one change)

- [ ] **SCE-2: Opening a document while the worker is busy starts the new document's event loop.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/worker/batch_intent/mod.rs (`push`, the `Clear` arm); crates/scenarium/src/worker/batch_intent/tests.rs; crates/scenarium/src/worker/worker_task/tests.rs (rows with `GraphOp::Clear`)
  - **Defect:** `adopt_document` posts Clear and SetDiskStore, `spend_run` posts Cancel, Update and RunNodes; behind a busy worker they merge, Update overwrites the Clear slot, and an active loop with a graph op gives Rebuild. With an idle worker the Clear is its own batch and the loop ends.
  - **Who meets it:** any person with Events on who opens or creates a document in Run On Change while a run is in flight: the new document's Watch Directory or Frame Event starts unasked
  - **Target:** the `Clear` arm also sets `self.loop_request = Some(LoopCommand::Stop)`, with the reason in one comment: a loop belongs to the program it was armed over, and an `Update` merged after would hide the clear. A `StartEventLoop` after it still wins; one before it does not.
    Tests: batch_intent rows `[Clear, Update]` gives Stop, `[Clear, Update, Start]` gives Start, `[Start, Clear, Update]` gives Stop. event_loop.rs: settle a running `frames()` loop, `settle([Clear, update()])`: the drained reports hold `Activity(Idle)`, then `assert_no_run`. In the transition table the row `Clear` with a loop active and no loop request goes, as `push` no longer makes it.
  - **Needs:** SCE-1

- [ ] **SCE-7: A cancel between an event's fire and the worker's take stops that event source until some other batch runs.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/worker/worker_task/mod.rs:134 (`Taken::Nothing => {}`); crates/scenarium/src/worker/run_epoch.rs:1-9 (docs)
  - **Defect:** a source waits on `epoch.changed()` after its fire (active_event_loop/mod.rs:42-53); only `run` advances the epoch, after a batch; `cancel` clears the pending event and leaves the wake permit, so the take finds an empty batch and loops. `run_previews` posts nothing when no preview is seeded, so nothing follows. A spare advance is harmless, as a second fire of an event merges with the first.
  - **Who meets it:** any person with Events on who cancels, or edits in Run On Change with no preview to run, in the moment between a fire and its take: rare for a timer, likelier for a source that fires back to back; the toggle stays on while nothing fires
  - **Target:** `Taken::Nothing => self.epoch.advance()` (behind SCE-1's `Owed` case); `RunEpoch`'s docs say it counts the takes a worker has answered, a batch run or a wake with nothing left in it.
    Test in worker_task/tests.rs: subscribe to `task.epoch`; `mailbox.fire(event)`; `mailbox.cancel()`; `tokio::select! { biased; _ = task.next_batch() => panic!(), () = task::yield_now() => {} }`; assert `epoch.has_changed().unwrap()`. Today it is false.
  - **Needs:** SCE-1

- [ ] **DAS8: A document swap leaves the old document's run going in Manual, and its run and edit messages on the status bar.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/core/runtime_host/mod.rs:128-136; crates/darkroom/src/gui/app/mod.rs:523-549; crates/darkroom/src/core/status_log/mod.rs:12-27; crates/scenarium/src/worker/batch_intent/mod.rs:15-19, 71-85; crates/scenarium/src/worker/worker_task/mod.rs:29-36, 156-176
  - **Defect:** `clear_program` posts `Clear`, which waits for the run in flight; only `spend_run`'s cancel stops it, and Manual returns before that. `adopt_document` clears the Document family alone. Also, a `Clear` merged with the new document's `Update` is lost (`GraphOp` holds one), so no `Cleared` arrives, and the old run's `Completed` leaves "Run cancelled." on the new document until its first run ends.
  - **Who meets it:** any person in Manual who opens or starts a document during a run: Run stays grey, the old run keeps its memory and may still write its files; in either mode "Run failed" or "the compound is locked" of the old document stays up
  - **Target:** one call for the host's half of a swap, which `adopt_document` makes in place of `clear_program` and `set_document_cache`:
    (Declared in the proposal.)
    In the worker, a clear is a fact of the batch and no slot an update overwrites: `GraphOp` goes; `BatchIntent` holds `cleared: bool` and `install: Option<Arc<CompiledGraph>>`. `Clear` sets `cleared`, drops `install`, the seeds and the fired events, and sets `loop_request = Some(LoopCommand::Stop)` (SCE-2); a `StartEventLoop` after it still wins. `apply_intent` clears the engine and reports `Cleared`, then installs and reports `Installed`.
    Tests: runtime_host/tests.rs, a `TestGraph` program installed through `host.worker`, whose first sink waits on `ctx.cancel_flag()` and whose second reads it and counts: run, wait for the first to enter, `swap_document(None)`: the reports end in `Completed` with `cancelled`, then `Cleared`; the count is 0. batch_intent: `[Clear, Update(b)]` gives `cleared` true, `install` b, `loop_request` Stop. worker: that batch reports `Cleared`, then `Installed`. status_log: a table of the six families over `document_replaced`.
  - **Needs:** one change with SCE-2, which edits the same `Clear` arm

- [ ] **DAS6: In Run on Change, an edit cancels a run the person asked for, and nothing runs it again.** *bug, data loss*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:765-775; crates/darkroom/src/core/runtime_host/mod.rs:196-211; crates/darkroom/src/core/worker_bridge/mod.rs:126-160; crates/scenarium/src/worker/protocol.rs:63-71; crates/scenarium/src/worker/batch_intent/mod.rs; crates/scenarium/src/worker/mailbox/mod.rs:33-135; crates/scenarium/src/worker/mod.rs:46-52; crates/scenarium/src/worker/worker_task/mod.rs (`apply_intent`)
  - **Defect:** `spend_run` sends `Cancel`, then `Previews`. The cancel voids every pending run and stops the one in flight; the previews' cones reach no Save Image. `RunMode`'s own decision says a sink that is not a preview "runs on Run alone", so the previews' run cannot stand in for the cancelled one. An edit and a Run on one frame lose the Run at once, as `spend_run` follows the command drain. Refused: a run's origin kept in `RunState`: the editor hears of a run after it started, so between two reports it would name the wrong run.
  - **Who meets it:** any person in the default mode who presses Run or Run to Selected Node and changes a value before it ends: the sinks never finish and Save Image writes no file
  - **Target:** the mailbox tells the two kinds of run apart, under the lock that already orders a cancel against a take. An edit replaces only the refresh before it. The refresh it starts waits in the mailbox behind an asked run, merged with later edits, so the editor holds no debt.
    (Declared in the proposal.)
    `Mailbox::cancel_refresh` locks, calls `void_refresh`, and cancels the token when `refreshing`. `void_runs` also clears `refresh`, so Cancel Run voids both. The worker merges `refresh` into `seeds.program_ids` as it applies the batch. A batch holding a fired event is no refresh, so an edit no longer stops a run a Watch Directory fired, which nothing would fire again. In darkroom: `WorkerBridge::{refresh_nodes, cancel_refresh}`, `RuntimeHost::cancel_refresh`; `run_previews` sends `RefreshNodes`; `spend_run` calls `self.runtime.cancel_refresh()` in place of `RunCommand::Cancel`.
    Tests, mailbox (post, take, `cancel_refresh`, then the token): `RefreshNodes` cancelled; `RunSinks` not; `RunSinks` and `RefreshNodes` not; a fired event and `RefreshNodes` not. Pending `RunSinks` and `RefreshNodes`, `cancel_refresh`, take: `seeds.sinks` true, `refresh` empty. Pending `RefreshNodes` alone, `cancel_refresh`, take: `Nothing`. Worker: a sink that waits on a gate and a second sink reading it; `RunSinks`, entered, `cancel_refresh`, `[Update, RefreshNodes([p])]`, release: the first `Completed` has `cancelled == false` and the second sink's count is 1, the next run executes `p`.
  - **Needs:** with SCE-1, as a refresh that rebuilds the event loop can still be cancelled mid-bootstrap

- [ ] **XTE3: Nothing tests that Cancel Run stops a run from the editor.** *test*
  - **Where:** crates/darkroom/src/core/worker_bridge/tests.rs; crates/darkroom/src/core/worker_bridge/mod.rs:156-160
  - **Defect:** in darkroom, `cancelled: true` comes from hand-built summaries alone; an empty `WorkerBridge::cancel_run` passes the suite.
  - **Who meets it:** whoever changes the bridge
  - **Target:** `a_cancel_stops_the_run_in_flight_and_what_follows_it`: a `TestGraph` with sink `held`, which signals entry, waits on `ctx.cancel_flag()` and returns `InvokeError::Cancelled`, and a counted sink `after` that reads its output. Install, `run_sinks`, wait for the signal, `cancel_run`, drain until `Completed`, within 5 s: `cancelled` is true, `after`'s count is 0. With DAS6 a second row on the same fixture: `cancel_refresh` in place of the cancel, then release `held` by a gate: `cancelled` is false, the count is 1.
  - **Needs:** second row with DAS6

- [ ] **SCE-3: A disabled instance still passes events and values through itself, and the test that denies it cannot fail.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/exec/compile/mod.rs (`collect_triggered` and `lower`, the `NodeKind::Instance` arms); crates/scenarium/src/exec/compile/tests/flatten.rs:440-510 and :297-350
  - **Defect:** neither walk reads `node.disabled`; graph/node/mod.rs:59-62 says a binding from a disabled node acts as unbound. In `an_event_crosses_boundaries_on_the_interface` the enabled instance 2 reaches the same sink 3 as the disabled 4, and `dedup` hides the second route.
  - **Who meets it:** latent in the editor: its toggle shows on sinks alone, and `NodeCtx::sink` is false for an instance; a document that holds `disabled: true` on an instance, or the library API, meets it
  - **Target:** `collect_triggered`: an arm `NodeKind::Instance { .. } if node.disabled => {}` ahead of the present one. `lower`: a local `disabled_in: Option<InstancePath>`, set to the inside path of the first disabled instance the walk enters. When set, a constant lowers to `None`, and a body node lowers to `Wire` only if its program id starts with that path (the test `join_instance_caches` already makes), else `None`. So a node inside stays wired, the planner reads its own flag, and a node seed still overrides it; a passthrough and a constant are unbound. A walk that starts inside a disabled instance and goes out is unchanged.
    Tests: the event test gets `sink` 5 on `EventPort(4, OUT)` alone; the ticker's subscribers are `["sink"]`, without 5 (today it lists both). `adder_doc` with instance 2 disabled: `pass sink` lowers to `none`, `sum sink` to `wire add in 2#0`; with the compound's `SUM` output bound to a constant, `sum sink` lowers to `none`.

- [ ] **SCA1: A disk blob outlives a change of its func's algorithm, as nothing in the key says the algorithm moved and the two written rules on func ids contradict each other.** *bug, wrong result*
  - **Where:** crates/scenarium/src/exec/cache/digest/mod.rs:16-21 and :50 (`DOMAIN`); crates/scenarium/src/exec/cache/runtime_cache/mod.rs:414-419; crates/scenarium/src/decl/func/func_signature/mod.rs (`FuncRef`); crates/scenarium/src/decl/func/func_decl.rs; crates/scenarium/src/decl/func/func_builder.rs; crates/scenarium/src/decl/func/mod.rs:134; crates/scenarium/src/library/func_redirect.rs:12-13; AGENTS.md ("New ids come from"); test callers of `FuncRef::new`: crates/scenarium/src/internals/mod.rs:54, crates/scenarium/src/internals/program/node_builder.rs:173, crates/scenarium/src/exec/cache/digest/tests.rs:112
  - **Defect:** `node_digest` folds `DOMAIN`, id and port signature only. `git show --stat 0eafa04a2` changes scnr.rs, ml_denoise.rs and the ML backend and no lens file; both nodes are `.pure()` under unchanged ids. f765a24f4, 40 minutes later, raised the image codec version, which masked that one case. `FuncRedirect` has no use outside scenarium. AGENTS.md says "A shipped id never changes"; digest/mod.rs says "Give a changed implementation a new id".
  - **Who meets it:** any person with a node saved to disk who opens the project after an update that changed that node's (or an upstream node's) algorithm; no sign that the picture is old
  - **Target:** the revision is a fact of its own in `FuncRef`, not mixed into `FuncSignature` (which stays what its doc says, a digest of the ports).
    (Declared in the proposal.)
    `node_digest` writes id, revision, signature; `DOMAIN` becomes `scenarium-cache-v9` and the pinned digest in digest/tests.rs is written anew. `NodeRuntime::reown` compares `FuncRef`, so node state follows with no change.
    Documents: the trust-boundary bullet reads "a func's id and revision are the implementation contract: a func whose result changes keeps its id and raises its revision"; AGENTS.md's id rule gains the same clause; func_redirect.rs keeps its refusal, limited to "as the way to move a document's ports". ML Denoise and SCNR (the astro processing node holding the preset) start at revision 1.
    Guard against forgetting: one lens test over every pure func `lens` registers, on a small fixed fixture through `FuncInvoker`, compares `(func id, revision, blake3 of the output bytes)` with a committed `crates/lens/snapshots/func_outputs.ron`; a moved hash under an unmoved revision fails with "raise the revision". lumos's characterization already demands the same bits on every system, so a hash is a sound comparison. The two ONNX funcs need a model file: they are named in the test as unguarded, with that reason, and a func in neither list fails the test. Do not reuse lumos's snapshots for this, as they cover neither SCNR nor the ML ops.
    Tests: digest/tests.rs: same id and signature, revisions 0 and 1, digests differ, and so does the consumer's. Engine: disk-backed node, revision 0: calls 1; reopen over the same folder: calls 1; reopen at revision 1: calls 2.
  - **Saved format:** documents none. Every existing cache blob misses once (`DOMAIN` v9) and is rewritten.

- [ ] **SCA3, SCE-4: A reader of a wired path is keyed as "handed a non-path" when its producer is resident but that output was skipped, so its key holds no file identity.** *bug, wrong result*
  - **Where:** crates/scenarium/src/exec/cache/runtime_cache/mod.rs:475-492 (`hash_bound_fs_path`)
  - **Defect:** `DynamicValue::as_fs_paths` answers `None` for `Unbound` (data/dynamic_value.rs:92), which falls to `BoundMistyped`, so the node is `Keyed` and `needs_invoke` never stamps it again. No loop or stuck node from the fix: at the node's turn the port is demanded, so the producer delivered it, or failed and cleared its slot, which skips the reader.
  - **Who meets it:** latent: no shipped pure func has a path output (Watch Directory is impure); a library author's would serve an edited file's old content after a reopen
  - **Target:** in `hash_bound_fs_path`, after `delivered` is read: `if matches!(delivered, DynamicValue::Unbound) { return None; }`, and its doc says "a producer not resident, or an output it skipped". A delivered non-path keeps the marker.
    Tests: digest/tests.rs `bound_fs_path_folds_delivered_file_identity`: `digests_with(Some(DynamicValue::Unbound)).typed == Stamp::Deferred`. engine/tests/resource_binds.rs: pure producer `P` (outputs number, path; `ALWAYS`), `A` a sink on port 0, `C` the file loader on port 1 saved to disk, then `capture`. Run `A`, run sinks: loads 1; write `v2-longer`; reopen; run `A`, run sinks: loads 2, captured `v2-longer`. Today loads stays 1 and the text is `v1`.

- [ ] **SCA5: Editing the file behind a symlink inside a stamped folder does not move the folder's identity.** *bug, wrong result*
  - **Where:** crates/scenarium/src/exec/cache/stamp_job/mod.rs:166-215 (`collect_files` and its doc)
  - **Defect:** `fs::entry_metadata` is the link's own metadata. The stated reason for not following, that the walk ends, holds for links to folders only. stamp_job/tests.rs has no symlink case at all.
  - **Who meets it:** latent: the only shipped folder input is Watch Directory's, which is impure; a pure func taking a folder of linked frames would be served stale
  - **Target:** in `collect_files`, for an entry whose `file_type().is_symlink()`: `fs::metadata(entry.path())`; if it is `Ok` and not a folder, that metadata makes the identity; in every other case (a folder, a dangling or looping link, a target that will not read) the link's own metadata does, as now. An unreadable target needs no error: once it reads, the identity changes. The doc becomes "a link to a file is that file; a link to a folder is a leaf". No walk enters a link.
    Test in stamp_job/tests.rs, skipped where `fs::symlink` fails (Windows without Developer Mode): folder with `a` linked to a file outside it; 1 byte, stamp; 3 bytes, stamp; digests differ; unchanged, equal; add a link to the folder itself: the walk ends; delete the target: it still stamps.

- [ ] **SCA4, SCE-5: An event source whose key waits on a wired path can be served from cache at its turn, so its events are never armed.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/exec/executor/mod.rs:553-606 (`needs_invoke`); crates/scenarium/src/exec/cache/runtime_cache/mod.rs:120-133 (`Restamp`), :545-570 (`restamp_and_hydrate`)
  - **Defect:** the sweep guards reuse with `!flags.is_event_source()`; `needs_invoke` has no such guard, and `collect_armed_events` runs only in `invoke_node`. `RootFlags::EVENT_SOURCE` states the rule broken: "must execute ... so it bypasses cache reuse".
  - **Who meets it:** latent: both shipped event funcs (Watch Directory, Frame Event) are impure; a pure event source with a wired path input is needed
  - **Target:** `restamp_and_hydrate` becomes `pub(crate) async fn restamp(&mut self, restamp: Restamp<'_>) -> Result<(), StampError>` (identify, then `stamp_digest`), and `Restamp` loses `demand`. `needs_invoke` calls it, handles its two errors as now, then returns `true` if `self.schedule.root_flags(node_idx).is_event_source()`, then calls the existing `hydrate_reuse` for the `Served` and `Missed` arms. The stamp comes first, so the value is stored under its key.
    Test: `bootstrap_prepares_events_and_bypasses_source_cache` gains a second graph, `emit` with a path input wired from a pure `make_path` kept `NEVER`: two bootstraps give calls 1 then 2 and `armed_events == [tick]` both times. Today the second gives calls 1 and no event.

- [ ] **SCE-6: Values that no later run can reuse are held to the end of the run: every output at or below an impure node.** *ram, cost*
  - **Where:** crates/scenarium/src/exec/executor/mod.rs: `serve_twin`, `collect_inputs`, `release_drained_outputs`, `complete_planned_read`; crates/scenarium/src/internals/program/runs.rs (`go`); crates/scenarium/src/exec/executor/tests.rs
  - **Defect:** all four sites test `cache.caches_in_ram()` alone, true for the default `AUTO`. An `Unkeyed` value is never current, so `release_dead_outputs` drops it right after the run and nothing outside sees it; previews keep their own handle. `Image::take_interleaved` and `take_planar` (lens/src/image/mod.rs:60-75) copy when a second holder exists. `relieve` orders by last run used, so under pressure it drops good values of earlier runs before these. Six 24 MP RGBA f32 images are 2.3 GB (24e6 x 16 B x 6) against 0.77 GB for two.
  - **Who meets it:** any person with a graph fed by Watch Directory, Frame Event or Random: a chain of N image nodes in the default cache mode holds N images where 2 are live, and each step copies pixels it could have taken
  - **Target:** one answer on the frame, used by all four sites:
    (Declared in the proposal.)
    `read_planned` replaces the two copies of the last-read block. It is `Keyed`, not `RuntimeSlot::may_hit` (SCA2): after its turn a node still `Deferred` ran uncached, so its value is stored under no key.
    Tests: `chain_peak` with an impure head and four `ALWAYS` relays: peak 2 (today one per stage); the all-pure `ALWAYS` row stays 4. `probe_run` below an impure relay kept `ALWAYS`: `unique_reads == [true]`, `live_after == 0`. `Runs::go` stamps its nodes when not `resolved()`, and the executor tests that read a kept value after the run (`runs_in_order_...`, `upstream_error_...`, `an_invoke_lets_its_inputs_go_...`, `unbound_output_...`, `ram_retention_...`) mark those nodes `.pure()`; the last gains an impure `ALWAYS` row that is released.

- [ ] **SCA2: A cancelled run drops valid kept values whose key was not worked out yet, and everything downstream of them.** *bug, cost*
  - **Where:** crates/scenarium/src/exec/cache/runtime_cache/mod.rs:774-795 (`release_dead_outputs`); crates/scenarium/src/exec/cache/runtime_slot.rs (new method beside `cur_snapshot`)
  - **Defect:** `begin_run` empties the memo; a cancelled walk leaves paths unidentified; `sweep` stamps those nodes and their consumers `Deferred`; `Executor::run` breaks at the first node; `release_dead_outputs` keeps only `is_resident_cur`, which is false for `Deferred`. Skipping the sweep when the path pass was cancelled would miss the same loss after a finished pass: a node whose path comes over a wire from a producer kept `Never` is `Deferred` until its own turn, so any cancel before that turn drops it. The cause is one line: "key not known yet" is treated as "superseded", against the function's own doc ("values that cannot be a future RAM hit").
  - **Who meets it:** any person in Run On Change (each edit cancels the run in flight) or pressing Cancel Run, with Stack Lights or another file-reading node held in RAM, when the cancel lands between the batch take and the end of the `stat` pass; the stack is computed again from the start
  - **Target:** no `PathPass`, no new exit from `execute`. One rule in the slot:
    ```rust
    // exec/cache/runtime_slot.rs
    /// Whether the resident value can still be a hit: made under the node's key, or, while that key
    /// waits on a path, under some key. A value made under none never is.
    pub(crate) fn may_hit(&self) -> bool {
        let ValueState::Resident { produced_under: Some(produced), .. } = &self.value else { return false };
        match self.stamp {
            Stamp::Keyed(digest) => digest == *produced,
            Stamp::Deferred => true,
            Stamp::Unkeyed => false,
        }
    }
    ```
    `release_dead_outputs` uses `self.slots[node_idx].may_hit()` in place of `is_resident_cur`; its length, mode and behavior checks stay. `cur_snapshot` and every reuse check are unchanged, so a value is served only once its key is known. A node that ran uncached has `produced_under == None` and is still dropped; a failed or cancelled invoke clears its slot as now. Cost: a superseded value of a cancelled run stays until the next run settles its key.
    Tests: two rows in `releases_every_resident_value_that_cannot_be_a_future_ram_hit` (its `resident_slot` takes a `Stamp`): Deferred with `produced_under Some(cur)` stays, Deferred with `None` goes. In engine/tests/resource_binds.rs, a two-row table, (i) const `FsPath` loader kept `ALWAYS` into `capture`, (ii) `path_graph` with `make_path` set to `NEVER`, the rest `ALWAYS`: run, loads 1; run with a pre-cancelled token: `cancelled`, `ran()` empty, `holds_output("load_text")`; `reinstall()`, still held; run: loads still 1 and `load_text` in `cached()`. Today `holds_output` is false and loads becomes 2.

- [ ] **SCD-5: The FPS event runs slow, as each fire starts its period at the late wake-up.** *bug, wrong behavior*
  - **Where:** crates/scenarium/src/builtin/worker_events_library/mod.rs:46-101
  - **Defect:** walked at 400 Hz: due 2.5 ms, woken at 3, the next due 5.5, woken at 6. The real rate depends on the timer.
  - **Who meets it:** any person who drives a graph from Frame Event: 400 Hz on a 1 ms timer fires every 3 ms, 333 a second
  - **Target:** in the event, `let due = last_fps_emit + period; let now = Instant::now(); if now < due { continue } last_fps_emit = if now - due < period { due } else { now };`; in the body, `delta = now.duration_since(prev.last_exec).as_secs_f64()`. A late fire keeps the schedule and a missed period is skipped, not caught up in a burst, near tokio's `MissedTickBehavior::Skip` (https://docs.rs/tokio/latest/tokio/time/enum.MissedTickBehavior.html). Test on paused time: 400 fires at 400 Hz take 1000 ms (today 1200); existing numbers stay.

## Batch 9: The canvas and its gestures

Files: `darkroom`: `gui/graph_ctx`, `gui/main_window`, `gui/pane`, `gui/widgets`.

- [ ] **DGE1, DND1: The canvas cull drops the node or tie whose widget holds the pointer, which ends its drag as a release.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/node_ui/mod.rs:85-93; crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs:165; crates/darkroom/src/gui/pane/graph_ui/gesture/group_drag/mod.rs:34-46, 170-185; crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs:213-231; crates/darkroom/src/gui/pane/graph_ui/gesture/preview_drag/mod.rs:58-70; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs; crates/darkroom/src/gui/pane/graph_ui/mod.rs:283-345
  - **Defect:** node_ui/mod.rs:85 exempts the keyboard focus only. palantir/src/input/mod.rs `on_scroll` routes by hover target, not by capture, so the camera moves under a held press; `settle` abandons the press of a widget gone from the cascade. Next frame `replay_cached` writes `dragging: false`, which wire_ui/mod.rs:79 reads as the release: over an input it commits, over bare canvas it opens the palette. Cascade membership is by record, not by visibility, so recording the node is enough, as the focus exemption shows. A const editor scrubbed in a node is already safe: the chip is focusable, a press focuses it, and the focus exemption holds.
  - **Who meets it:** any person who scrolls or zooms the canvas with a wire, event wire, node, tie or knob held until its source leaves the view, or drags a node wholly past the pane's edge (pointer over the inspector)
  - **Target:** the record keeps the item that owns the widget a gesture is driven by. It must be the owner of the handle, not `Grab::item`: a preview spawn's handle is the source node's port circle.
    (Declared in the proposal.)
    `held_item` is, in order: the wire's or subscription's `from.node()`, the group drag's `held_by`, the knob's tie. At most one is latched. `held_by` equals `item` in `node_grab` and `tie_widget::grab`, and is the source node in `preview_drag::start`. `record_canvas` reads it before the probes borrow the controllers. `draw_all` skips the cull when `held == Some(ItemId::Node(id))`, `TiePass::record` when `held == Some(ItemId::Tie(tie))`, and there it also records the knob. No one-frame hysteresis: the input stage reads the release ahead of the record.
    Tests (`CanvasHarness`): press an output, drag 40 px over bare canvas, set `viewport.pan` to (-5000, -5000), run 3 frames: each returns no intent, `wire_ui.in_flight()` is true, `new_node_ui.in_flight()` is false; release: the palette is open and no intent was raised. The same table for an event glyph (nothing raised on release), a body drag (each frame still a `MoveSelection`), a preview spawn, a tie, and a knob (`tie_widgets.in_flight()` stays true).
  - **Needs:** DGE2 is what keeps the kept node under the pointer; land them together

- [ ] **DGE2: A node, tie or preview drag leaves the pointer when the camera pans or zooms during it.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/group_drag/mod.rs:49-52, 78-87, 97-136; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs:139-143; crates/darkroom/src/gui/pane/graph_ui/gesture/pan_zoom/camera_gesture/mod.rs:48-79; crates/darkroom/src/gui/graph_ctx/mod.rs:55-107; crates/darkroom/src/gui/pane/graph_ui/mod.rs:129-147
  - **Defect:** palantir/src/input/capture.rs `delta = transform.inverse_vector(press.travel)`: screen travel over the zoom of now, blind to a pan. Grab at (40, 40), drag (50, 0), pan 100 px: offset stays (50, 0). The camera's `SetViewport` drains after the input stage, so every gesture also reads the camera one frame behind the record. The comment at group_drag/mod.rs:128 is wrong: travel is kept when the pointer leaves the surface, and `None` is the release alone.
  - **Who meets it:** any person who scrolls the canvas while dragging a node, the one way to carry it further than the window
  - **Target:** `GraphCtx` already carries the camera, so it is replaced there and no reader changes.
    (Declared in the proposal.)
    `GraphUi::input` runs the camera first, then composes `graph_ctx.with_camera(v.landed(ui.display()))` and builds the `UnsettledCtx` for all later controllers from it (group drag, knob, band, strokes, palette). `view().viewport` stays the stored one. `latch` takes the `GraphCtx`: `pressed_at = camera.to_world(pointer_local) - delta`, with `pointer_local` of the outer canvas. Each frame: handle's delta `None` ends the drag; else, with a pointer, `offset = camera.to_world(pointer_local) - pressed_at`; without a pointer push nothing. React Flow measures so ([XYDrag](https://github.com/xyflow/xyflow/blob/main/packages/system/src/xydrag/XYDrag.ts)). Correct the comment.
    Tests: grab at a whole-pixel point, drag (50, 0), then a scroll that pans the camera by (0, -100): that same frame's `MoveSelection.offset == (50, 100)`. Drag (50, 0) at zoom 1, then zoom to 2 about the pointer with it still: the offset stays (50, 0) (today (25, 0)); 50 px more travel to the right makes it (75, 0). Existing exact tests hold with a still camera; press them on whole pixels, as the subtraction now runs in world units.
  - **Needs:** DGE1

- [ ] **DGE3: The breaker and the tie line start where the drag latched, not at the press, so a fast stroke misses what it crossed first.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/button_stroke.rs:16-24, 41-60; crates/darkroom/src/gui/pane/graph_ui/gesture/breaker_ui/mod.rs:52-54; crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/mod.rs (its `StrokeStep` match, :56 on)
  - **Defect:** button_stroke.rs:46-51 hands out `to_world(pointer_local)` of the latch frame. selection_ui/mod.rs:81-85 already opens at `p - travel` and says why. `Scribble::add_point` (scribble/mod.rs:71) drops a sample within 4 px, so the press point plus the latch point is two points whenever the travel passes the threshold.
  - **Who meets it:** any person who flicks a cut across a wire; every drag loses at least the 4 px threshold, 18 px by touch
  - **Target:** (Declared in the proposal.)
    `from = camera.to_world(local - travel)`, `travel = resp.button(button).drag.delta()`; a latch needs button, pointer and travel. `BreakerUi`: `scribble.restart(from); scribble.add_point(at, zoom)`. `TieUi`: `line.restart(from, zoom); line.reach(at, zoom)`. Fix the doc of `tie_line` in tie_ui/tests.rs ("The line latches where the drag first moves").
    Tests: one wire; right-press 40 px above its middle, one `drag_to` 40 px below, one frame, release, one frame: exactly `[SetInput { input, to: None }]`. The same with Shift over a wire in no tie: `[TieWires { .. }, SetSelection { .. }]`.

- [ ] **DGE5: A tie knob's drag turns nothing on its latch frame, and a drag of one move is lost.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs:74-117, 119-148; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs:193
  - **Defect:** `act_on_knob` on `DragStarted` stores the drag only, and `input` runs ahead of it in `before_geometry`. A release in the next frame gives `delta() == None`, which clears the knob with no intent. `GroupDrag::latch` moves on its latch frame and its doc gives the reason.
  - **Who meets it:** any person who flicks a selected tie's knob; a driver step of one move
  - **Target:** (Declared in the proposal.)
    Both `input` and the latch push `turn`. `turn` holds the Shift read and `knob_angle`.
    Test, in `the_knob_of_a_selected_tie_pins_and_frees_its_angle` on a fresh fixture: press the knob, one `drag_to` (470, 310) straight below the center, one frame: exactly one `SetTieAngle { angle: Pinned(90.0), gesture: Some(_) }`; release and frame: no further one.

- [ ] **DGE6: Scrolling or zooming during a middle-drag pan jumps back on the next frame, on the canvas and in the image viewer.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/widgets/pan_drag.rs; crates/darkroom/src/gui/pane/graph_ui/gesture/pan_zoom/camera_gesture/mod.rs:66-67; crates/darkroom/src/gui/pane/image_viewer/mod.rs:530-538
  - **Defect:** each frame sets `pan = anchor + delta` and only then folds the scroll, so the next frame drops the scroll's pan but keeps its zoom. By hand: pan (100, 0), zoom 1.05 about (500, 400) gives (500 - 400*1.05, 400 - 400*1.05) = (80, -20); 1 px more gives (101, 0) today.
  - **Who meets it:** any person who turns the wheel while holding it down, or pinches during a pan
  - **Target:** one fold for both surfaces, which rebases the anchor by what the scroll added:
    (Declared in the proposal.)
    Esc then takes back the pointer's travel and keeps the scroll, at the zoom of now.
    Tests: anchor (0, 0), delta (100, 0), zoom 1.05 about (500, 400): pan (80, -20) within 1e-4 (1.05 is not an f32); then delta (101, 0) with no scroll: (81, -20). A 40 px scroll during a pan stays in the next frame. The two pan tests take the new signature with an empty scroll.

- [ ] **DGE4: With two graph panes in view, one Esc acts in both and can change the active graph.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/main_window/mod.rs:80-98; crates/darkroom/src/gui/pane/graph_ui/mod.rs:129-147; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs:122-145
  - **Defect:** each pane's `read_input` reads the key and its own `in_flight` alone. crates/darkroom/src/core/open_document/mod.rs:259 sets `document.active` for each graph intent, so the last pane to clear its selection becomes active. core/document/mod.rs:27-32 states one active graph, the pane that last took input. The active graph can have no visible tab (a viewer focused in its group); then Esc deselects nothing, as no selection on screen is the active one.
  - **Who meets it:** any person with a compound beside its parent who presses Esc
  - **Target:** the window decides once.
    ```rust
    // gui/main_window/mod.rs, before the loop of `input`
    let gesture_held = /* any graph in active_tabs whose pane exists and pane.gestures.in_flight() */;
    // gu/gesture/gestures.rs
    pub(crate) fn read_input(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, gesture_held: bool) -> CanvasInput;
    ```
    Pass the fact as `enum EscapeScope { Gestures, Selection }` rather than a bare bool: `Gestures` when one is held. `Escape::Cancels` when this pane is in flight; `Escape::Deselects` only under `Selection` and when `graph_ctx.graph() == graph_ctx.document().active`. Both keys are still read each frame. `CanvasHarness` passes its own pane's state.
    Tests on the two-pane fixture of gui/app/session/tests.rs:431: (1) `shared` selected in both, left active, Esc: left's selection empty, right's `== {shared}`, `active == left`; (2) right selected, a node drag held in left, Esc: the node is at its start, right's selection kept, `active == left`.

- [ ] **DGE7: Zoom to Selection ignores ties: with a tie alone selected it is enabled and does nothing.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/pan_zoom/mod.rs:71-77, 124-156
  - **Defect:** `node_bounds` walks `graph_ctx.nodes()` alone and returns `None`, while gui/command/mod.rs:318 offers the command for any selected item. `fit_target` of a zero-size box gives zoom 1, centered.
  - **Who meets it:** any person who selects a tie and frames the selection
  - **Target:** rename to `item_bounds`, same signature; after the nodes fold each `(tie, placed)` of `view().ties` as a point at `placed.pos`, under `Bounded::Selected` only when `is_selected(ItemId::Tie(tie))`, and always under `Bounded::All`. `None` is left for an empty graph.
    Test beside the cached-size one: node at (0, 0) of 150x80, tie at (1000, 500). Tie alone selected: min (1000, 500), size (0, 0). Both: (0, 0) to (1000, 500). `All`: the same as both.

- [ ] **DGE8: The palette's three openers repeat each other, and Replace drops its ask when there is no pointer.** *dup, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/mod.rs:90-139 and the fields `source`, `replacing`; crates/darkroom/src/gui/pane/graph_ui/mod.rs:148-164; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs (the `open` call)
  - **Defect:** all three set the same five fields and place the popup by three rules. `open_replacing` returns on `pointer_pos() == None`, and `answer_ask` clears the ask after it. `source` and `replacing` can both be `Some` by type.
  - **Who meets it:** a person who picks Replace by touch, or by keyboard with the pointer off the window; else maintenance
  - **Target:** (Declared in the proposal.)
    `pub(crate)` on `Purpose` as its callers need. Placement for all is today's `open_at_pointer`: under the pointer inside the pane, else the pane's center; `world_pos` the same point. The `CanvasGesture::NewNode` check moves up to `Gestures::input`, which calls `open` with `Wire(port)` for a dropped wire or `Add` for the gesture.
    Test: pointer off the surface, `ask(PaneAsk::Replace(node))`, one frame: `new_node_ui.in_flight()`.

- [ ] **DGE9: The palette's empty line and key hint are wrong for a dropped wire and for a replace.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/node_palette.rs:276-280, 556-570
  - **Defect:** `no_match` quotes the query whatever it is, so an empty one reads `No function matches “”. Try another word.` The hint says `add` in a replace.
  - **Who meets it:** any person who drops a wire no function takes, or replaces a node; text only
  - **Target:** `no_match` takes the dropped end beside the query. Empty query with a dropped wire: one line, `No function takes this wire.`, and no second line. Else as today. The hint reads `↵ replace · ↑↓ move` when the purpose is `Replace`.
    Test: a library with no func that outputs a `String`, palette dropped from a `String` input: the recorded texts hold the wire line, none holds `“”`; opened with `Replace`, one text holds `replace`.
  - **Needs:** DGE8 (reads `Purpose`)

- [ ] **DND2: A node that comes into view at the title level shows a blank card until some later frame.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/node_ui/mod.rs:124-127, 155-159, 173, 206-210
  - **Defect:** `rows_size` reads last frame's response, which a culled node has none of, and `has_unmeasured` is false as `node_sizes` outlives the cull. A `FILL` child of the hugging body was considered and does not serve: palantir's zstack reports a fill child's content at measure (layout/drivers/zstack/mod.rs), so a long title would widen the node.
  - **Who meets it:** any person who uses Zoom to Fit or zooms out on a graph large enough to pass the title level
  - **Target:** one lookup answers three questions in `draw_node`: `let world = draw_ctx.geometry().node_world_rect(node);` for `broken`, for `visibility`, and for the title. The title draws when `world` is `Some`, in a box of `Size::new(w - 2.0 * border_width, h - 2.0 * border_width)`. `rows_size` goes, and the `rows` id with it if nothing else reads it.
    Test (node_ui/tests.rs): `probes(1)`, `prime(2)` at zoom 1; pan (-6000, 0), `prime(2)`; pan (0, 0) and zoom 0.25, exactly one `frame()`: the widget texts under the body hold `"probe"`.

- [ ] **DND3: A ghost row's name takes no right-click or double-click, only its dot does.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/node_ui/port_row/mod.rs:707-713, 744, 751
  - **Defect:** the cell has no sense, and palantir/src/cascade/engine.rs:138 gives a hit row only to a node with a sense or focus, so `cell.response.right.clicked()` is never true and the press opens the node's menu. The declared input's cell senses `CLICK` (:270).
  - **Who meets it:** any person who opens the row menu of a ghost port, the one way to move a ghost
  - **Target:** on the cell `.sense(if held.is_some() { Sense::CLICK } else { Sense::NONE })`, so a row with no action still lets the press reach the body; and `if cell.response.left.double_clicked() || cell.inner.left.double_clicked()`.
    Test with the `Held::WireFromA` fixture: right-click 30 px right of the ghost dot's center: `node_menu.in_flight()` is false and the menu lists `Clear` and one `Move to …`; a double-click there raises exactly `[SetInput { input, to: None }]`.

- [ ] **DND4: After the window changes size in one step, every pane draws for the old size until another frame records.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/main_window/mod.rs:120 (`record`) and the struct; the readers it repairs are crates/darkroom/src/gui/pane/graph_ui/mod.rs:276-281, crates/darkroom/src/gui/pane/graph_ui/canvas_bg.rs:52-58, crates/darkroom/src/gui/pane/graph_ui/pane_header.rs:412-415 and the image viewer's `ViewerPane::size`
  - **Defect:** palantir/src/ui/window_frames/mod.rs gives a second pass for an action, a requested relayout or an overlay cancel, and a resize is none. palantir/src/host/winit/mod.rs:367-378 asks one frame per changed `Resized`, so nothing follows a maximize. The viewer gets its size from last frame's content rect too (palantir dock_view.rs:476), so its fit, checker and hint are stale as well; a fix inside `GraphUi` would leave that.
  - **Who meets it:** any person who maximizes, tiles or restores the window, or changes the interface scale
  - **Target:** once per window. `MainWindow` gains `recorded_size: Option<Size>`, the logical size its last pass recorded at. At the top of `record`:
    ```rust
    // A pane reads its size off the last arranged pass, so a pass at a new window size draws for the
    // old one: record again, as palantir's relayout is for.
    let size = ui.display().logical_size();
    if self.recorded_size.replace(size).is_some_and(|last| last != size) { stage.out.owe_relayout(); }
    ```
    The size, not the whole `Display`, whose refresh rate may vary without moving anything. Cost: two passes in each frame of a live resize. Refused: culling by the window surface, which leaves the dots, the header and the viewer stale.
    Tests (`SessionHarness`): surface 600x800, a second node at world x = 1000, `prime(2)`; resize to 1400x800, one frame: `ui.rect(wid::body(main, second))` is `Some`. A viewer in fit after the same step has the view it has two frames later. A frame at an unchanged size owes no relayout.

- [ ] **DND5: A slanted tie's press target is the upright box around it, up to about 3.5 times its area.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/draw/tie/band.rs:104-111; crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs:172, 186-192, 211-231; crates/darkroom/src/gui/pane/graph_ui/wid.rs:133, 170-176; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs:180-186
  - **Defect:** ten strands: reach 102 long, grow 10: 122x20 = 2440 upright, (102/√2 + 20)² = 92.1² = 8490 at 45°. A geometric check in `act_on` cannot repair it, as the press is already captured by the tie. `Ui::is_hover_within` and `Response::hovered` both read `Pointer::hovered`, so they agree during a held press.
  - **Who meets it:** any person with a tie on a bundle that runs at a slant, who presses bare canvas beside it
  - **Target:** (Declared in the proposal.)
    `TiePass::record` records an unsensed `tie_body` panel at the tiles' bounding box, and the tiles inside it, each `Sense::CLICK | Sense::DRAG`. Hover is `ui.is_hover_within(tie_body)` in tie_widget.rs and `wid::lit_by_tie`. `act_on` finds the tie by any of its tiles and passes `action.id` as the handle. The tile count depends on the strand count alone, so an id holds while the band turns; it can change only when a wire joins or leaves. Coverage at 45° between two centers is 14.1 - 5 = 9.1 units off the axis, past the band's own half width; overreach is at most 10√2 = 14.1.
    Tests: `hit_tiles` for ten strands has ceil(102 / 10) + 1 = 12 squares, first and last centered on the reach's ends. Ten strands pinned at 45°: a drag from a free corner of the old box starts the band selection and moves no tie; one from the center gives a `MoveSelection` of the tie.
  - **Needs:** DGE1 (`held_by`)

- [ ] **DND8: Four loops repeat one committed-wire body, and two of them find a wire's ends another way than the ties do.** *dup*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/draw/wire/mod.rs:189-330; crates/darkroom/src/gui/pane/graph_ui/scene/canvas_geometry/mod.rs
  - **Defect:** scene/tie_layout/mod.rs:102-116 `Span::of` resolves both ends of any `WireKey`, ghost-aware, and `TieLayout` uses it; the live loops read `ports.center` and `events.center`. For a live wire the two agree, as a declared port is in the live layer.
  - **Who meets it:** none; readers of the code
  - **Target:** (Declared in the proposal.)
    `draw_committed` resolves `Span::of`, ORs `wire_end_hovered`, `lit` and `wid::lit_by_tie`, takes `ties.pieces(key)` or the one straight piece, calls `draw_wire`, and marks `mark_broken_input` for a data key or `mark_broken_subscription` for an event key. The four loops become a key and a tint each, in today's order: ghosts, data, events. draw/wire/tests.rs and the breaker tests hold the behavior.

- [ ] **DND6, DND9: `CanvasGeometry` stores each port's center, derived from two values it can read, and keeps a `drag_started` nobody reads.** *perf, cost*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/scene/canvas_geometry/mod.rs:22-27, 103-110, 129-261; crates/darkroom/src/gui/pane/graph_ui/scene/canvas_geometry/port_layer.rs:22-32, 53-91, 107-127, 172-188; crates/darkroom/src/gui/pane/graph_ui/scene/tie_layout/mod.rs:102-116; the callers of `center`
  - **Defect:** `rebuild` writes `layout_center` and `reposition` writes it again after the drain. A culled node still pays an offset read, an insert, and the two again in `reposition`, per port. `drag_started` is read only in `PortLayer::record`, on the value just built.
  - **Who meets it:** any person with a large graph, on every recorded frame; the time is not measured
  - **Target:** bench first. Add to the session bench a synthetic document of 1,000 nodes and 2,000 wires, with `cpu/pan` and `cpu/cached` (10 nodes on screen) as `integration` cases. Then:
    (Declared in the proposal.)
    `reposition`, `replay` and `replay_cached` go; `rebuild` skips a node with no body rect after its `has_unmeasured` check. Changed: how an end picks its layer. An offset outlives its port's declaration, so "live layer, else ghost layer" would put a ghost wire on a port that is gone. A live wire's ends read `ports`, `events` and `triggers` alone, as a committed wire joins two declared ports. A ghost wire's ends ask the node whether it declares the port (`NodeCtx::input` / `output` and the event and trigger forms) and read the live layer if so, else the ghost one. `Span::of` takes the `GraphCtx` and the `WireForm` for it. `started` becomes a local in `record`, the field goes, and the doc at canvas_geometry/mod.rs:22-27 is corrected.
    Tests: keep `a_culled_nodes_ports_stay_anchored…` and `a_dragged_nodes_ports_follow_it…`. New: record a node, drop one of its ports from its declaration leaving a ghost wire, one frame: the ghost end is at the ghost dot's center, not at the old offset. If the bench shows under 0.1 ms saved, drop the change but for `drag_started`.
  - **Needs:** DND8 (one place that resolves a wire's ends)

- [ ] **DND7: The node sweep resolves every node's declaration and run state before it asks whether the node is on screen.** *perf, cost*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/node_ui/mod.rs:81-100; crates/darkroom/src/gui/pane/graph_ui/scene/canvas_geometry/mod.rs:79-85 and the callers of `node_world_rect`
  - **Defect:** `graph_ctx.node(id)` looks up the graph, the library and the run state; the cull reads the id and the position only.
  - **Who meets it:** any person with a large graph, on every recorded frame; the time is not measured
  - **Target:** `pub(crate) fn node_world_rect(&self, node_id: NodeId, pos: Vec2) -> Option<Rect>`. `draw_all` takes `pos` from `view().node_placements`, tests focus, `held` (DGE1) and the cull, probes the breaker for a culled one, and calls `graph_ctx.node` only for a node it draws. Measure with DND6's `cpu/cached` case, before and after. No new behavior test; the cull and breaker tests hold it.
  - **Needs:** DND6 (its bench), DGE1

- [ ] **DGE10: The const-only checks of the wire drag guard a state that cannot occur.** *dead*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:137-143, 152-156, 257-259
  - **Defect:** node_ui/port_row/mod.rs:281-284 records no circle for a const-only input, so it is in no `PortLayer` response and starts no drag. As a target it is held by `Graph::admit_bind`, which goes through `Library::admit_wire` (crates/scenarium/src/library/mod.rs:289). palette_rows/tests.rs:313 covers the palette's own check, which stays.
  - **Who meets it:** none; readers of the code
  - **Target:** delete `input_const_only`, its early return with the comment, and the `const_only` check in `exposed_on_boundary`. State the invariant once at the latch: `debug_assert!` that the port a drag started on is not a const-only input. No new test.

- [ ] **DGE11: Three arms of the click test assert nothing.** *test*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/mod.rs:501-523
  - **Defect:** the title click, body drag and band drag drop their intents. gesture/group_drag/tests.rs `a_body_drag_moves_the_node_by_the_pointers_travel` and gesture/selection_ui/tests.rs hold the two drags with exact values.
  - **Who meets it:** none; a regression there would pass
  - **Target:** the title click asserts its intents are empty (`act_on_node` acts on a left click only `if on_body`); say so in the test's doc. Delete the body-drag and band-drag arms.

## Batch 10: Inspector, viewer and interface card

Files: `darkroom`: `gui/pane`.

- [ ] **DPW1, DPW2: Inspector and interface-card widget ids name neither the tab nor the node, so two inspectors collide and a half-typed value commits onto another node.** *bug, wrong result*
  - **Where:** crates/darkroom/src/gui/pane/inspector.rs:184, 205, 293-323, 489; crates/darkroom/src/gui/pane/interface_card.rs:147, 288, 403-422 and `InterfaceCard`
  - **Defect:** `.id()` is global: palantir/src/scene/forest.rs:169 logs, outlines and re-ids the second widget. The ids are constants or a row index. A buffered field's draft lives under its widget id (palantir/src/widgets/text_edit/mod.rs:357-386), so after Duplicate selects the copy, the id stands for the copy's input. The interface card has the same leak between two compounds.
  - **Who meets it:** any person who types in an inspector field and presses Ctrl+D then Enter; any person who splits a pinned inspector beside the Selection one
  - **Target:** (Declared in the proposal.)
    Every other id is `base.with("title")` and so on. A port is keyed by its side and `PortId`, never its row. The card's base is the inspector's base `.with(compound)`; its own parts derive from it. A field whose node leaves the tab drops its draft, as palantir gives a vanished field no blur; a click elsewhere still commits first.
    Tests: a Selection and a pinned inspector split side by side, on an instance and on a func node: `ui.explicit_id_collision_count() == 0` (palantir's `internals`). Node A's Int input at 3: focus it, type 7, Ctrl+D, Enter: A is `Int(3)` and the copy is `Int(3)`. The tests that call the wid fns take the base.

- [ ] **DPW3: The following viewer and a viewer pinned on the same preview share their widget ids.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/pane/image_viewer/mod.rs:273, 366, 388, 410, 423, 515, 649-664; crates/darkroom/src/gui/pane/image_viewer/toolbar.rs:44, 99; `MainWindow::image_viewers`
  - **Defect:** all five wid fns take `ProgramId`, and `ViewTarget::Active` and `ViewTarget::Node(p)` both show `p`. The map that owns the viewers is keyed by `ViewTarget`. The comment on `pane_wid` claims what the key does not give.
  - **Who meets it:** any person who pins a viewer and splits it beside the following one: a drag or scroll over one moves both
  - **Target:** `ImageViewer { target: ViewTarget, program_id: ProgramId, .. }`, `ImageViewer::new(target, program_id)`, and `Controls { target, .. }`; `header_wid`, `probe_wid`, `top_row_wid`, `pane_wid` and `controls_wid` take a `ViewTarget`. The comment on `pane_wid`: "Keyed by the tab's target, as two tabs can show one preview."
    Test: `Active` and `Node(p)` split side by side: `explicit_id_collision_count() == 0`; a middle drag of (30, -20) over the first changes its `view` and the second's stays `None`.

- [ ] **DPW8: The viewer's hint panics in a pane under 32 px wide.** *bug, crash*
  - **Where:** crates/darkroom/src/gui/pane/image_viewer/mod.rs:313-315
  - **Defect:** `space.lg` is 16, and `max_size` asserts an extent at or above 0 in release. Reachable by reading: crates/darkroom/src/lib.rs:61-70 sets no minimum window size, and `MIN_PANE` (main_window/mod.rs:33) holds a divider drag and fixed splits only, while palantir's `Ratio` tracks carry no floor. A 0.2 split falls under 32 px in a dock under 160 px. Not run.
  - **Who meets it:** a person with an empty viewer in a narrow split who shrinks the window until that pane is under 32 px
  - **Target:** `(pane.x - 2.0 * theme.space.lg).max(0.0)`. Test: an empty viewer recorded with `size: Some(Vec2::new(20.0, 200.0))` records its frame.

- [ ] **DPW9: The interface card collects three vectors every frame.** *perf, cost*
  - **Where:** crates/darkroom/src/gui/pane/interface_card.rs:95-135
  - **Defect:** inputs, outputs and events are each collected per pass to fit one array, against the project's rule on hot-path allocation.
  - **Who meets it:** any person with an interface card on screen; small, and not measured
  - **Target:** a private `fn section<'a>(ui: &mut Ui, …, side: InterfaceSide, caption: &'static str, rows: impl ExactSizeIterator<Item = PortRow<'a>>) -> Option<PortEdit>`, called three times, the count from `rows.len()`. The card's existing tests hold it.
  - **Needs:** DPW1 (same edit)

## Batch 11: The driver, the MCP server and the packages

Files: `common`: `json_schema`; `common-derive`: `json_schema.rs`; `darkroom`: `AGENTS.md`, `core/io`, `core/runtime_host`, `driver`, `gui/app`, `gui/dialogs`; `darkroom-app`: `build.rs`, `mcp`, `packaging/linux`, `packaging/macos`; `scenarium`: `decl/value_domain`.

- [ ] **DAP-1: A second `darkroom_open` with `copy` deletes the open copy's folder before the new project is known to open.** *bug, data loss*
  - **Where:** crates/darkroom/src/driver/mod.rs:145-166, :270-302
  - **Defect:** `copy_project` clears `<session>/project` (mod.rs:296-299) before `reopen`; `App::open_driven` can still refuse (gui/app/mod.rs:1051-1069), against tool.rs's "leaves the open document as it was". Own-path case: the file names are read, the folder is deleted, `files.copy` fails with NotFound. The originals are never touched. Removing the new folder on every `Err` would be wrong too: `reopen` also fails when the settle after a successful open fails (Hidden, Unsettled), and palantir's query "given up on never runs later, unless it had begun" (remote/mod.rs:158), so after `NoFrame` or `NativeDialog` the new project may be open.
  - **Who meets it:** an agent that opens a second copy while the first has unsaved edits (window), or whose second project does not load, or that reopens the copy by its own path (`state.document`)
  - **Target:** a folder a copy, removed only on a definite answer of the app.
    (Declared in the proposal.)
    `reopen` matches on `self.backend.open(document)` alone, before the settle: `Ok` removes every folder in `copied` and keeps the new one (an in-place open and a new document remove the last copy too); `Err(NotOpened | Unsaved)` removes the new folder; any other error keeps both. A removal that fails logs a warning and stays for the session directory's end, as the open itself succeeded. Then the settle.
    Tests, extending `a_copied_session_leaves_the_source_alone`: open A as a copy; write B with the text `(`; open B as a copy → `NotOpened`, `state.document` is still A's copy, its bytes are unchanged, and `session_dir` holds one `project-*` folder; open A's copy by its own path with `Copy` → Ok, and one `project-*` folder is left; `new_document` → none.
  - **Needs:** lands with DAP-21 (`Backend::open`'s result) and DAP-18 (`ProjectFiles::of`)

- [ ] **DAP-18: The copy walks the whole folder before it can say the folder is too large.** *io, cost*
  - **Where:** crates/darkroom/src/driver/mod.rs:39-41, :288-295, :314-340; crates/darkroom/src/driver/error.rs:64-73; tests.rs:474-490
  - **Defect:** `ProjectFiles::of` has no bound; `fs::metadata` follows links, so a dangling one is NotFound.
  - **Who meets it:** an agent that asks `copy` for a project saved in a home or downloads folder: every file below is read twice for its metadata, and the first dangling link ends the walk with an error that names neither limit nor way out
  - **Target:** (Declared in the proposal.)
    A link to nothing is skipped: the document cannot read through it either. Tests: the sparse filler gives `FolderTooLarge` with that limit; `ProjectFiles::of` on three empty files with `entries: 2` refuses and with 3 holds them; a dangling link beside the document copies and is absent from the copy.
  - **Needs:** with DAP-1

- [ ] **DAP-21: In the window, an open reads the run count one event after it opened.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/driver/mod.rs:161-166; backend.rs:109-115; window_backend.rs:92-98; offscreen.rs:138-151
  - **Defect:** `backend.open` and `backend.read` are two queued events. An open asks its run in a frame (`owe_run`, spent in `App::record`), so counts read inside the open's own closure come before it.
  - **Who meets it:** latent: a window under load, where two frames and a short run fit between two events; `wait_run` then waits its whole timeout for a run that is over
  - **Target:** `pub(crate) fn open(&mut self, document: Option<PathBuf>) -> Result<RunCounts, DriverError>` on `Backend` and both backends, `app.run_counts()` read in the closure that opened; `reopen` sets `self.runs = RunWatch::new(counts)`. No test of its own: offscreen has no gap, and `an_edit_runs_the_previews_on_change_and_nothing_in_manual` holds that an open's run is waited for.
  - **Needs:** with DAP-1 and DAP-8

- [ ] **DAP-7: `darkroom_wait_run` cannot be cancelled, outlives its client, and a huge timeout panics the session.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/driver/mod.rs:225-246; crates/darkroom-app/src/mcp/tool.rs:166-205, :245-255; connection.rs:229-241, :289-296; session_thread.rs:28-30, :84-90, :195; params.rs:84-88
  - **Defect:** `cancel` only marks the id, read before the work and after it. `SessionThread::drop` posts `Stop` behind the running job and joins. `try_from_secs_f32` takes up to u64 seconds and `Instant + Duration` panics past i64.
  - **Who meets it:** any agent that cancels a long wait or leaves during one; `timeout_s: 1e19` on Linux and macOS
  - **Target:** (Declared in the proposal.)
    The loop reads `given_up` first in each turn. `timeout_s` outside 0 to 3600, NaN included, is a tool error that names the range, and the schema doc states it.
    Tests: driver: `ctrl+r`, `wait_run(30 s, &|| true)` → `GivenUp`, then `wait_run(30 s, &|| false)` → Ok; connection.rs's cancel test reads `given_up` false, cancels, reads true, and true after `close`; tests.rs: `timeout_s` of `1e19`, `-1` and `3601` are errors that name 3600, and `darkroom_state` still answers.
  - **Needs:** with DAP-8 (same loop)

- [ ] **DAP-8: Waiting for a run that already ended, or that nobody started, takes the whole timeout and then says the run did not finish.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/driver/mod.rs:90-91, :161-176, :225-246; error.rs:45-50; crates/darkroom/src/core/runtime_host/mod.rs:188-240, :323-329; crates/darkroom/src/driver/tests.rs:1274-1277
  - **Defect:** `act` moves `runs_before` up whether or not it starts a run. An early end at `asked == ended + superseded` cannot work: run_state/mod.rs:204-207 says the worker merges a batch's run commands into one run, and a cancel voids posted runs with no report (mailbox/mod.rs `void_runs`). Counting asks only to tell which act asked is sound.
  - **Who meets it:** any agent that runs, looks, clicks, then waits; or that waits after an edit in Manual or an open with no preview: 60 s, then a false report of a hang
  - **Target:** keep the mark of the last act that asked for a run, not of the last act.
    (Declared in the proposal.)
    `act` notes the counts as it begins; `wait_run` settles, notes, and with `awaited == None` returns `DriverError::NoRun` at once: "no run was started since the last wait; start one in a darkroom_act, as with ctrl+r". Else it waits for `ended_since(awaited)`, and an Ok clears `awaited`; a timeout or a give-up keeps it. `RunTimeout` reads "no run ended within {seconds} s; darkroom_state says what runs". The answer no longer depends on whether a run ended before or after the next act.
    Tests: `RunWatch` as a table (no ask → None; ask in act 1, act 2 asks nothing → act 1's mark; asks in both → act 2's); `an_edit_runs_the_previews_on_change_and_nothing_in_manual` ends in `NoRun`, with no real wait; run, let it end, hover in a second act, `wait_run` → Ok, a second `wait_run` → `NoRun`.
    Left as it is: in On Change an edit cancels a run and asks another, and a frame between the two reads as ended and idle, so a wait can return one run early.
  - **Needs:** with DAP-7 and DAP-21. XTE6 reads its answer

- [ ] **DAS10: Turning Run on Change on leaves the edits made in Manual unrun.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:769-772
  - **Defect:** `!self.requests.take_run() || mode != OnChange` spends the debt before it reads the mode. `run_mode.rs`: "A change shows by itself."
  - **Who meets it:** any person who edits in Manual, or launches in it, then turns Run on Change on: the previews stay old until one more edit
  - **Target:** `if self.preferences.run_mode != RunMode::OnChange || !self.requests.take_run() { return; }`. The debt stands through Manual and is spent on the frame the mode turns; a Run between costs one more run, served from cache. Test: XTE6's, continued: turn Run on Change on, `wait_run`, `Spare` reads `Executed` and `Shown` `Cached`.
  - **Needs:** test with XTE6

- [ ] **XTE6: The slowest darkroom test proves "nothing ran" by waiting half a second.** *test, cost*
  - **Where:** crates/darkroom/src/driver/tests.rs:1259-1277
  - **Defect:** a wrong run that reports after 500 ms passes. The delete's run dropped `Spare`'s status (`replace_results`, `drop_empty_nodes`), so after the undo it has none, and a status there can come only from a run the undo started.
  - **Who meets it:** every run of the gate: 0.56 s of the crate's 0.94 s
  - **Target:** no wait at all. DAP-8 counts the runs asked for, so after `ctrl+z` a `wait_run` answers `DriverError::NoRun` at once, and a run the undo asked for would make it wait and return Ok. The rows then read as today. Then DAS10's step: turn Run on Change on, `wait_run`: `Spare Executed`, `Shown Cached`.
  - **Needs:** last step with DAS10

- [ ] **DAP-3: An answer no dialog took stays queued, and a later dialog, the person's own included, takes it silently.** *bug, data loss*
  - **Where:** crates/darkroom/src/gui/dialogs/mod.rs:155-157; crates/darkroom/src/driver/mod.rs:96-103, :170-192, :259-264; crates/darkroom-app/src/mcp/params.rs:131-132; crates/darkroom/AGENTS.md ("A dialog takes a queued answer")
  - **Defect:** `queue` pushes, only an ask pops (dialogs/mod.rs:185, :227, :236), nothing clears. `save_as` skips `unconfirmed_target` for a queued answer. No test or doc queues an answer in one act for the next.
  - **Who meets it:** `darkroom --mcp` with a window: an act that queues an answer and fails before its dialog opens; the person's next Save As writes over that path with no prompt
  - **Target:** an answer lives for the act that queued it.
    (Declared in the proposal.)
    `Driver::act` runs it through `with_app` as the batch ends, on success and on failure, only when the batch holds an `Action::Answer` (a query asks the window for a frame). On the failure path its own error is dropped: `NativeDialog` means a native dialog opened, which happens only with the queue empty, and `WindowClosed` means the app is gone. Param doc: "The answer the next file dialog this act opens gets". AGENTS.md: "for the act that queued it".
    Tests: `act([Answer(p), click(text "missing")])` fails at `ran: 1`, then `act([key("ctrl+o")])` logs "a dialog asked to open a project, and no queued answer was left"; `act([Answer(p)])` reports `unused_answers == 1`; a Save As that takes its answer reports 0.
  - **Needs:** the log half of the test goes in XTE9's test

- [ ] **DAP-4: With `--mcp` and a window, a session that does not start, or that panics, leaves the client waiting with no answer.** *bug, wrong behavior*
  - **Where:** crates/darkroom-app/src/mcp/mod.rs:63-91; connection.rs:62-92; session_thread.rs:77-82, :126-157, :192-236; crates/darkroom/src/driver/mod.rs:121-136; crates/darkroom/src/driver/window_backend.rs:38-42; crates/darkroom/AGENTS.md ("The process is the session")
  - **Defect:** `Driver::over` settles, and a hidden window gives `WindowHidden` at once (palantir remote/mod.rs `check_waiting`); mod.rs:73-77 then returns with stdin unread while the window keeps stdout open. After a panic `serve` closes and returns the same way. A panic in a closure run on the window's own thread is not this case: palantir has no `catch_unwind` there, so the process ends and the client sees it, which makes `WindowBackend::with_app`'s doc ("the window stays, and the session ends") false.
  - **Who meets it:** who runs `darkroom --mcp` with its window (the shipped `.mcp.json` is headless): a window that starts minimized or covered, or a panic on the driver's thread in a build that unwinds
  - **Target:** three parts.
    1. A hidden window is no failed start: `Driver::window` accepts `Err(DriverError::WindowHidden)` from the launch settle, as each later call settles again or says it is hidden.
    2. Any other failed start is an ended session: `Ended::NotStarted(String)`, and `SessionThread::not_started(error: &DriverError) -> Self`, which spawns the same thread over `Session::Ended(..)`, so `initialize` and `tools/list` answer and each call says why.
    3. `enum ServeUntil { SessionOrClient, Client }`, a parameter of `Connection::serve`; `serve_window` passes `Client`, whose wait on `receiver` skips `ServerEnd::Session(_)`. The window's end still ends the process.
    The texts lose "the server is ending" and "the server ends with it": the cause alone is true in both modes. Fix `with_app`'s doc.
    Tests over pipes: `ServeUntil::Client`, a job that panics "boom", then `darkroom_state` is `isError` and starts "the session ended when the editor panicked: boom", a second call too, and closing the input ends the server with `ClientLeft`; a `not_started` session answers `tools/list` with six tools and a call with its reason. The pinned strings of tests.rs change.

- [ ] **XOW-4: The MCP server's panic answer loses the worker's own panic, and its process-wide map is not needed.** *ownership, wrong behavior*
  - **Where:** crates/darkroom-app/src/mcp/session_thread.rs:21-23, 113, 176-195, 228-326
  - **Defect:** the hook records registered threads alone, and the worker panics on `darkroom-worker`. The next command then panics in `RuntimeHost::dispatch`, which is what the call answers; `drop(driver)` re-raises the worker's payload by `resume_unwind`, which runs no hook, and `end` discards it: `why` stays as it was for `Ended::Panic`, and `dropped.is_err()` drops the payload for the others. The first of the two routes is the common one.
  - **Who meets it:** an agent whose node lambda panics, in a build that unwinds (`mcp`, dev): it reads "worker exited while the host was still running", or "a panic the hook did not see", not the cause
  - **Target:** one file.
    (Declared in the proposal.)
    `PANICS`, `PanicRecord` and `take_panic` go. `Session::run` clears `LAST_PANIC` ahead of the job, so an older caught panic cannot answer for it; on `Err(payload)` it ends the session first and answers from the reason `end` returns. In `end`, a drop that panics gives `Ended::Panic(text)` for Quit and Closed, and for `Ended::Panic(first)` gives `Ended::Panic(format!("{first}, after {text}"))` when the two differ. The `thread_local!` carries `#[expect(clippy::disallowed_types, reason = "a panic hook takes no user data")]`.
    Tests: a job that calls `resume_unwind(Box::new("worker".to_owned()))` answers with `worker`; `panic!("here")` answers with `here` and `session_thread.rs`; `panic_text` of a `Box<u8>` is "a panic with no message"; a session whose worker lambda panicked and whose next command fails answers with the lambda's own message.

- [ ] **DAP-2: A misspelt tool argument is dropped, and the call does something else and reports success.** *bug, wrong behavior*
  - **Where:** crates/darkroom-app/src/mcp/params.rs:26-216; crates/common-derive/src/json_schema.rs:28, :90-108, :160-172, :206-211, tests :279-330; crates/common/src/json_schema/schema.rs:38-42, :79-87, :163-179; crates/common/src/json_schema/tests.rs
  - **Defect:** no type of params.rs has the attribute, serde ignores unknown fields by default ([container attributes](https://serde.rs/container-attrs.html#deny_unknown_fields)), `object()` writes `closed: false`. `_meta` sits beside `arguments`, not in it (protocol.rs:300-310), so a closed object refuses nothing a client adds. params.rs is the derive's only user outside its tests.
  - **Who meets it:** any agent that misspells an optional argument; `darkroom_open {"path": ..}` replaces the open document with a new one, offscreen with its unsaved edits
  - **Target:** make the omission impossible instead of adding a switch. The derive REQUIRES `#[serde(deny_unknown_fields)]` on a struct, and on an enum with a named-field variant, else the compile error "JsonSchema takes `#[serde(deny_unknown_fields)]` on a type with named fields, as its schema refuses other properties". Every object is then closed: `ObjectShape::closed` goes, and `serialize_constraints` always writes `additionalProperties: false`. `Case::of` becomes `Container::of(attrs) -> syn::Result<Container>`, `struct Container { case: Case, closed: bool }`; a struct still refuses `rename_all`. Put the attribute on `OpenParams`, `ActParams`, `StateParams`, `UiParams`, `ShotParams`, `WaitRunParams`, `ActionParam`, `LocatorParam`; `AnswerParam`, `RegionParam` and the unit enums have no named field, and serde already refuses a second key there.
    Tests: the first case of `what_the_schema_cannot_state_is_refused` becomes `struct A { a: u32 }` with the new message, and a struct with the attribute expands; `Every`, `Place` and `Both` take the attribute, and the expected JSON gains `"additionalProperties": false` on the root and on `moved_by`'s object. In the "bad" table of `an_opened_project_is_driven_through_the_tools`: `{"click": {"at": {"screen": [1,1]}, "modifiers": ["ctrl"]}}` starts with "the arguments do not read: unknown field `modifiers`"; `darkroom_open {"path": project}` is an error and `document` stays.

- [ ] **DAP-5: A node, title or port locator presses whatever covers it, and a canvas point off the canvas presses the neighbouring pane, both reported as done.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/driver/locator.rs:43-107; crates/darkroom/src/driver/shot.rs:75-100
  - **Defect:** palantir's `reached()` guards text and id targets only (palantir/src/driver/locator.rs:249-257, :296-318), and `point_for` checks only for a disabled widget. No new palantir API is needed: `Ui::inspect` is public and lists the hit table itself, in paint order with rect and sense (inspected_widget.rs `collect` over `cascade.hit_rows()`). `Region::Node` resolves through the same locator: a cover check in `find_all` would refuse a picture of a node whose footer is covered, which `a_shot_is_the_frame_with_a_legend_of_what_it_shows` takes.
  - **Who meets it:** any agent on a graph with overlapping nodes, or that names a world point panned out of view
  - **Target:** (Declared in the proposal.)
    `World` is `LocateMiss::OffScreen` unless `canvas.contains(at)`; `Region::World` maps both corners by `canvas_point` with no such check, so its `EmptyRegion` cases stay; `Region::Node` uses `NodeFrame`. `Node` tries the footer's middle, then the body's, and takes the first whose topmost press widget is its `wid::body` or `wid::rename`; `NodeHeader` needs `wid::rename`; `Port` needs its `wid::port_circle`. A covered match is left out and `nth` counts the reachable ones, as palantir's text rule does; when none is left, `LocateMiss::Refused { reason: "another widget covers it; move that one, or press a screen point" }`.
    Tests: drag one node's title so its body covers the other's: `click(node(covered))` is `LocateError::Refused` and the selection stays, and `click(node(covering))` selects it; `click(World(1e4, 1e4))` is `OffScreen`; both `Region::World` cases and the node shot are unchanged.
  - **Needs:** with DAP-6 (same functions)

- [ ] **DAP-6: Ghost nodes are missing from the locators, the selection and the shot's legend.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/driver/locator.rs:63-68, :109-140; state.rs:58-74, :263-280; shot.rs:209-247
  - **Defect:** `Graph::iter` walks `nodes` alone (scenarium graph/mod.rs:199), `find` is `None` for a ghost; the card draws a ghost with the same `wid::body` and `wid::rename` (header/mod.rs:343, read-only title). A ghost's ports use `wid::ghost_port`, "no end a wire drag starts on", so refusing them is right. At 1600×1000 the sample's Denoise opens at (98, 257) of the canvas, in view.
  - **Who meets it:** any agent on a document with a ghost node, the shipped sample's `Denoise` among them; `selection` reads `[]` with one selected, so a Delete surprises
  - **Target:** in driver/state.rs, `pub(crate) fn cards<'a>(graph: &'a Graph, scope: Scope<'a>) -> impl Iterator<Item = (NodeId, &'a str)>`, live nodes by `scope.title` then ghosts by `GhostNode::title`. `node_ids`, the not-found list and the legend walk it, a ghost's legend ports empty; `find_port` returns `LocateMiss::Refused { reason: "it is a ghost node, whose ports take no wire" }` in place of its `expect`. `GhostNodeSummary` gains `screen: Option<[f32; 4]>` (so it loses `Eq`); `selection` names each selected node by `node_title`; `GraphSummary` gains `ties_selected: usize`.
    Test in `the_sample_project_runs_to_its_previews`: `act([click(node("Denoise"))])` → `selection == ["Denoise"]`; a port of it is `Refused`; the `GhostNodeSummary` equality compares the three old fields.
  - **Needs:** DAP-5

- [ ] **DAP-10: `darkroom_state` reports a node's run as the `Debug` text of a private enum, and an instance's as none.** *api, wrong behavior*
  - **Where:** crates/darkroom/src/driver/state.rs:88-91, :256-258; crates/darkroom/src/driver/tests.rs:1112-1125, :1203-1222
  - **Defect:** `nodes` holds program nodes alone; an instance's fold is `RunState::instance(path)` (run_state/mod.rs:365), which state.rs never asks, against the field's own doc.
  - **Who meets it:** any agent reading a detailed state after a run: a time with no unit, a raw clock value, input numbers in place of names, `null` for an instance that ran
  - **Target:** (Declared in the proposal.)
    An instance (`node.compound().is_some()`) reads `run_state().instance(path.child(node_id))`, any other node `node(..)`; neither held, or a graph no pane shows an instance of, is `NotRun`. An instance's missing inputs name no port, as its fold holds none.
    Tests: the two string matches become variants, `Off` and `Save Image` read `NotRun`; in the sample `Adjust A`, `Adjust B` and `Stretch` leave the idle list and read `Executed` or `Cached`; a table over `NodeRun::of` with `MissingInputs(vec![0])` on a func whose first input is `Image` → `["Image"]`, serialized `{"missing_inputs":{"ports":["Image"]}}`.
  - **Needs:** with DAP-11

- [ ] **DAP-11: A concise report writes the detailed fields as empty, which reads as "no inputs".** *structure, cost*
  - **Where:** crates/darkroom/src/driver/state.rs:57, :79-92, :221-262
  - **Defect:** the four fields are filled only `if detailed`; `GraphSummary::details` beside them is the right shape. No reader needs the empty form.
  - **Who meets it:** every `darkroom_state`, `darkroom_open` and `darkroom_wait_run` answer: 46 bytes a node, and a node with five inputs says `"inputs":[]`
  - **Target:** `pub struct NodeSummary { pub name: String, pub func: String, pub screen: Option<[f32; 4]>, #[serde(skip_serializing_if = "Option::is_none")] pub details: Option<NodeDetails> }`, `pub struct NodeDetails { pub id: String, pub inputs: Vec<PortSummary>, pub outputs: Vec<String>, pub run: NodeRun }`; `Details` becomes `GraphDetails`, with the same `skip_serializing_if` on `GraphSummary::details`. Test: a concise node's JSON has exactly the keys `func`, `name`, `screen`, and its graph no `details`; the detailed one has both.
  - **Needs:** DAP-10

- [ ] **DAP-12: `Driver::state` empties the log before the read that can fail.** *bug, wrong behavior*
  - **Where:** crates/darkroom/src/driver/mod.rs:181-201; crates/darkroom/src/driver/state.rs:151-160, :190
  - **Defect:** the drained `Vec` moves into the closure and drops with it on `NativeDialog` and `NoFrame`. Offscreen the read cannot fail.
  - **Who meets it:** `darkroom --mcp` with a window: a `darkroom_state` that fails while a native dialog or a busy thread holds it loses the warnings that say why
  - **Target:** `State::of(app, ui, detail, nodes)` sets `log: Vec::new()`; `Driver::state` reads, then `state.log = self.log.drain()`. `act`'s argument and its comment go. No test: the failure needs a window, and the order is one line.

- [ ] **DAP-17: A quit editor can be launched again only by its own test, and the error advises it.** *dead*
  - **Where:** crates/darkroom/src/driver/offscreen.rs:63, :138-151, :190-199; mod.rs:159-160; error.rs:22-26; tests.rs:1280-1352
  - **Defect:** darkroom-app is `Driver`'s only user; a quit surfaces from `act` alone, and AGENTS.md says a quit ends the server. The window's backend has no such branch.
  - **Who meets it:** no shipped caller: `tool::act` turns `DriverError::Quit` into `session.quit()`, which drops the driver
  - **Target:** `Offscreen::open` starts with `self.running()?`; `launch` folds into `Offscreen::new`; the message ends at "and the session ended"; the docs lose the relaunch. `a_quit_ends_the_session` asserts that an open after the quit is `DriverError::Quit`; its discard check moves to a fresh driver in the same test.

- [ ] **DAP-19: Nothing tests how a call's JSON becomes an action, nor `darkroom_wait_run` through the server.** *test*
  - **Where:** crates/darkroom-app/src/mcp/params.rs:223-344; crates/darkroom-app/src/mcp/tests.rs
  - **Defect:** tests.rs plays `hover`, `click` (node, screen, nth), `key`, a bad pinch and `lose_device`; the driver's tests build `Action` by hand. `Action`, `Locator` and `Region` derive `PartialEq`.
  - **Who meets it:** latent: a swapped `from` and `to`, or a wrong modifier, in `TryFrom<ActionParam>` passes the gate
  - **Target:** one table in params.rs, no editor, through `serde_json::from_value`: each `ActionParam`, `LocatorParam` and `RegionParam` variant against its driver value. Among them `{"drag": {"from": {"screen": [1,2]}, "to": {"screen": [3,4]}, "button": "right", "mods": ["shift","meta"], "steps": 3}}` → `Play::Drag` with point (1,2), point (3,4), `Right`, `SHIFT | META`, 3; the same with the last three left out → `Left`, `NONE`, `DRAG_STEPS`; `{"scroll": {"at": .., "delta": [5,7]}}` → `WheelDelta::pixels((5,7))`. In tests.rs, `darkroom_wait_run` after an open of `fixture::previews_beside_a_save` answers a state, and a second call says no run was started.
  - **Needs:** DAP-2, DAP-7, DAP-8

- [ ] **DAP-9: The app states macOS 11 and links ONNX Runtime objects built for macOS 13.4.** *bug, crash*
  - **Where:** crates/darkroom-app/packaging/macos/Info.plist:24-25; .cargo/config.toml; crates/darkroom-app/packaging/macos/bundle.sh:58-67
  - **Defect:** read with `otool -l`: all 1177 objects of the prebuilt `libonnxruntime.a` say `minos 13.4`, `target/debug/darkroom` and `target/mcp/darkroom` say 11.0. Nothing in the repository states a supported version. cargo's `[env]` reaches build scripts and rustc, and yields to a value already set ([config](https://doc.rust-lang.org/cargo/reference/config.html#env)).
  - **Who meets it:** a person on macOS 11 to 13.3 who opens the bundle; the mismatch is a fact, the crash was not seen
  - **Target:** `LSMinimumSystemVersion` 13.4; `[env] MACOSX_DEPLOYMENT_TARGET = "13.4"` in .cargo/config.toml, with a comment naming ONNX Runtime as the reason, so rustc and LibRaw's C++ agree; bundle.sh fails unless the copied binary's `minos` (`otool -l`, `LC_BUILD_VERSION`) equals the plist's value. The first build after it needs a clean of the macOS target.
    What would confirm the crash: open Darkroom.app on macOS 12 or 13.0, "Symbol not found" from dyld.
  - **Needs:** with DAP-16 (same script lines)

- [ ] **DAP-16: A binary that cannot report its version ends both macOS scripts with no message.** *bug, wrong behavior*
  - **Where:** crates/darkroom-app/packaging/macos/bundle.sh:60-67; crates/darkroom-app/packaging/macos/install.sh:50-57; crates/darkroom-app/packaging/linux/flatpak.sh:130-133
  - **Defect:** under `set -euo pipefail` a failed pipeline fails the assignment and ends the script, stderr sent to /dev/null, so the `else` warning is reached only by a binary that runs and prints nothing. flatpak.sh has `|| true` and ships a bundle that does not run with a warning.
  - **Who meets it:** a person who bundles or installs a binary that does not start, as one dyld refuses
  - **Target:** one rule: a bundle that does not run is no result, an install over a binary the person can rebuild is. bundle.sh and flatpak.sh drop `2>/dev/null` and end with `error: the bundled binary does not run` and status 1 on a failure or an empty version; install.sh takes `|| true` and keeps its warning, with the binary's stderr shown.
  - **Needs:** with DAP-9

- [ ] **DAP-13: The Linux install.sh's own system-wide command installs into a home folder.** *bug, wrong behavior*
  - **Where:** crates/darkroom-app/packaging/linux/install.sh:6
  - **Defect:** `PREFIX=.. sudo cmd` sets it for sudo, whose default `env_reset` drops it ([sudoers](https://man7.org/linux/man-pages/man5/sudoers.5.html)); line 17 then takes `$HOME/.local/share`. macOS's install.sh:6 has the right order.
  - **Who meets it:** any person who follows the script's header
  - **Target:** `sudo PREFIX=/usr/local crates/darkroom-app/packaging/linux/install.sh`.

- [ ] **DAP-14: The Linux launcher entry breaks when the checkout's path holds a space or a reserved character.** *bug, wrong behavior*
  - **Where:** crates/darkroom-app/packaging/linux/install.sh:46-47
  - **Defect:** line 46 pastes `$BIN` bare, and `&` or `|` change the sed program. One escape is not enough: a string value is unescaped before the quoting rule, so a literal backslash is four and a dollar `\\$`; `%` is `%%`, and the program's path may hold no `=` ([Exec key](https://specifications.freedesktop.org/desktop-entry/latest/exec-variables.html)).
  - **Who meets it:** a person whose checkout sits under such a path and has no `darkroom` on PATH
  - **Target:** a bare `darkroom` stays as it is. For an absolute path:
    ```sh
    case "$BIN" in *=*) echo "error: a desktop entry cannot name a path with '=': $BIN" >&2; exit 1 ;; esac
    # The quoting rule, then the string's own escape, then the field codes'.
    EXEC=\"$(printf '%s' "$BIN" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')\"
    EXEC="$EXEC" awk '/^Exec=darkroom /{print "Exec=" ENVIRON["EXEC"] " %f"; next} {print}' "$APP_ID.desktop" | install ..
    ```
    Checked by hand: `/a b/x` → `Exec="/a b/x" %f`; `/a$b` → `"/a\\$b"`; `/a\b` → `"/a\\\\b"`.

- [ ] **DAP-15: The macOS install.sh ends by saying Finder opens are lost, which the app fixed.** *docs, wrong behavior*
  - **Where:** crates/darkroom-app/packaging/macos/install.sh:82-85
  - **Defect:** `platform::route_opened_documents` runs in every windowed start (darkroom/src/lib.rs), and open_files.rs installs `application:openURLs:`; Info.plist says nothing of a swallowed event.
  - **Who meets it:** any person who runs the script
  - **Target:** delete the comment and the three `echo`s.

- [ ] **DAP-20: Build.rs's `git status` may write and lock the index it watches.** *io, cost*
  - **Where:** crates/darkroom-app/build.rs:59
  - **Defect:** git writes the index only when a refresh changed a cached stat, which an edit that leaves the file modified does not. git's manual names this very case and the flag ([background refresh](https://git-scm.com/docs/git-status#_background_refresh)).
  - **Who meets it:** a build during a commit in another shell can make the commit fail on `index.lock`; a build after a file's time changed with its content the same reruns the script and relinks once
  - **Target:** `git(&["--no-optional-locks", "status", "--porcelain"])`.

- [ ] **XTE7: Four window tests open the checked-in sample by a relative path and pin its wire count.** *test*
  - **Where:** crates/darkroom/src/gui/app/mod.rs:1481-1500, :1505-1545, :1736-1756, :1846-1950
  - **Defect:** no assert reads anything only the sample has, except the name "Auto Stretch" and the counts.
  - **Who meets it:** whoever edits the sample: tests about passes and wire geometry break; one doc already says 5 of 7 where the asserts say 11 and 13
  - **Target:** no file at all: `app.adopt_document(OpenDocument::over(fixture.document))`, as session/tests.rs does. A helper in the test module, `fn chained(ui: &mut Ui) -> Chained`, `struct Chained { counted: CountedPasses, node: NodeId }`, builds a `DocumentFixture` from the editor library's `Brightness / Contrast` and three `Convert` nodes, wired a → b, b → c, a → d, and names b. The four nodes stand in a row 300 apart at zoom 1, in view at 1600×1000. Counts: 3 wires, 1 while b is hidden (a → d); the doc says so. The four openings and the search by name go. The zoom note at :1880 goes with the sample's zoom.

- [ ] **XTE8: Two refusal asserts accept any error, and one would pass with the refusal gone.** *test*
  - **Where:** crates/darkroom/src/core/io/document/resources/tests.rs:93-94; crates/scenarium/src/decl/value_domain/tests.rs:155-174
  - **Defect:** the source is deleted at :79, so without the refusal the read of it fails. The hand-written RON is right today (all seven fields, `min:3,max:Some(3)` empty by `min < max`), and any rename makes it fail for another reason. The doc's "input with no domain stated" is stale: `domain` has no `serde(default)`, so such an input is refused, not "of no domain".
  - **Who meets it:** latent: the gate would not see `BundleInPlainText` dropped
  - **Target:** `matches!(save_bundling(&document, &library, &plain, &bundle), Err(DocumentSaveError::BundleInPlainText { path }) if path == plain)`, before the source is removed. In value_domain, one loop over a Float input spanning 0 to 1 and an Int input spanning 3 to 4, each serialized, its max replaced by its min (`max:Some(1.0)` → `max:Some(0.0)`, `max:Some(4)` → `max:Some(3)`), the text checked to differ, the original to round-trip and the edit to be refused with `SpanError::Empty`'s text in the message. The doc drops the no-domain half.

- [ ] **XTE9: The one test that reads the driver's log can still lose its line to another test thread.** *test*
  - **Where:** crates/darkroom/src/driver/tests.rs:497-530
  - **Defect:** read in tracing-core 0.1.37's callsite.rs: with one dispatcher registered, `Rebuilder::JustOne` asks the registering thread's own default, so a thread with none that hits the dialog's callsite first caches "never" for all. The rebuild helps only for callsites registered before it; one registered between it and the action still loses the line. dialogs/tests.rs hits the same callsite.
  - **Who meets it:** a rare red gate
  - **Target:** the body runs in `common::internals::alone::alone`, and the rebuild, its comment and the `callsite` import go. The doc says why: the log needs a process with no other thread's subscriber. It also takes DAP-3's log check. Cost: one child process.

- [ ] **XTE10: Two palette tests share one body, and the first is named for a click it never makes.** *dup*
  - **Where:** crates/darkroom/src/driver/tests.rs:274-335
  - **Defect:** the bodies differ in the text, the keys and the expected name; the first presses Enter.
  - **Who meets it:** a reader of the tests
  - **Target:** `the_new_node_palette_adds_the_match_enter_lands_on` over `[("Convert", &["enter"][..], CONVERT), ("con", &["down", "down", "up", "enter"][..], "Concat")]`, a fresh open per row, each asserting `[BRIGHTNESS, added]`; both docs' facts kept.

## Batch 12: Image nodes, codecs and vector ops

Files: `Cargo.toml`; `common`: `fs`, `libm_ext.rs`; `imaginarium`: `Cargo.toml`, `codec`, `error`, `examples`, `gpu`, `interleaved`, `internals`, `ops/affine_warp`, `ops/blend`, `ops/contrast_brightness`, `planar`; `lens`: `astro/nodes`, `image/nodes`; `lumos`: `image/cfa`, `image_ops/stretch`, `io`; `scenarium`: `builtin`, `graph`, `internals`, `runtime`; `simd`: `f32x8.rs`, `math.rs`, `tests.rs`.

The five functions whose result changes here (LEN1, IMG2, IMG3, SCD-4, SIM1) each raise their revision (SCA1).

- [ ] **LEN1, IMG1: `AffineWarp` applies its steps in reverse order, so Transform translates before it scales and rotates, and it scales about the top-left corner.** *bug, wrong result*
  - **Where:** crates/imaginarium/src/ops/affine_warp/mod.rs:54-79; crates/lens/src/image/nodes/processing.rs:220-235 (chain and refusal), :249-278 (port texts); crates/lens/src/image/nodes/tests.rs:211-241
  - **Defect:** `self.transform *= M` makes the last call act on the point first. crates/imaginarium/examples/affine_warp.rs:86-87, 95-96 writes `.scale(0.9)` then `.translate(center * 0.1)`, which recentres only if translate comes after scale, so the crate's own example expects the order below. Every imaginarium test and bench is single-step (or `rotate_around` alone), so nothing pinned changes. Python: the tables below.
  - **Who meets it:** any person who sets a Translate together with a Scale or Rotation on Transform, or a Scale alone (the image slides toward or off the top-left)
  - **Target:** (Declared in the proposal.)
    Node: `AffineWarp::new().scale_around(scale, center).rotate_around(angle, center).translate(shift)`. Scale X/Y port texts end "about the image center"; Translate texts say "after the scale and rotation". This is the order of CSS (matrix = origin, translate, rotate, scale, minus origin: https://drafts.csswg.org/css-transforms-2/#ctm) and the pivot the Rotation port already names.
    The refusal names the port at fault: the first non-finite input's index; else the zero scale's index (1 or 2); else 1. The existing four refusal rows then expect 1, 2, 3, 5.
    Tests. imaginarium: point (50,50), `rotate(π/2)` about (50,50) then `translate(10,0)` maps to (60,50). Node, mono 3×3 `10,20,…,90` row by row, bilinear: rotation π/2 + Translate X 1 = `[0,70,40, 0,80,50, 0,90,60]`; rotation π/2 + Translate Y 1 = `[0,0,0, 70,40,10, 80,50,20]`; scale 1/3 on both = the middle pixel 50, the rest 0; scale 2 on both + Translate X 1 = `[25,30,35, 40,45,50, 55,60,65]`. Compare rotation rows within 1e-4 on `f32` (sin/cos of π/2 are not exact); integer formats exactly.
  - **Decision:** one answer with SCA1: a raised `Func::revision` drops the stored results of the five funcs whose code changes here (LEN1, IMG2, IMG3, SCD-4, SIM1).
  - **Needs:** SCA1 (`revision`)

- [ ] **IMG2: The EXIF and TIFF orientation of a file is ignored.** *bug, wrong result*
  - **Where:** crates/imaginarium/src/codec/mod.rs:65-166; crates/lumos/src/io/raster.rs:38-47 (`decoded_beside`)
  - **Defect:** `DynamicImage::from_decoder` does not turn; `ImageDecoder::orientation()` answers for JPEG and PNG through `exif_metadata` (image 0.25.10 codecs/jpeg/decoder.rs, codecs/png.rs:185, metadata.rs:46), and nothing asks it. lumos stamps `RowOrder::TopDown` on every raster, true only of a turned one. The RAW path's `user_flip: 0` (unpacked_raw.rs:331) is about one sensor grid shared by calibration frames and does not cover rasters. Refused: turning only in `preview`; `linear` would then state a row order the pixels do not have.
  - **Who meets it:** any person who loads a portrait photo from a phone or camera with Load Image or as an astro preview
  - **Target:** in codec/mod.rs, private `fn oriented(image: InterleavedImage, orientation: Orientation) -> InterleavedImage`, shared by both loaders; a flip or half turn in place, a quarter turn into a second buffer. PNG/JPEG: `decoder.orientation()?` read before `from_decoder`. TIFF: `find_tag_unsigned::<u16>(Tag::Orientation)?`, then `Orientation::from_exif`; absent or out of 1..=8 is 1. Alpha is straightened (IMG3) before the turn. `decoded_beside` answers `desc.byte_len()` for one channel too, as a quarter turn holds two buffers.
    Tests: a 2×1 `[A, B]` TIFF, tag 274: 1 = 2×1 `[A,B]`; 2 and 3 = `[B,A]`; 4 = `[A,B]`; 6 = 1×2 `[A,B]`; 8 = 1×2 `[B,A]`; 9 = as 1. A 2×2 `[1,2,3,4]`: 5 = `[1,3,2,4]`, 7 = `[4,2,3,1]`. One PNG with an `eXIf` orientation of 6.
  - **Note:** The revision of the func goes up with this change (SCA1)
  - **Needs:** IMG3 with it

- [ ] **IMG3: A TIFF with premultiplied alpha is read as straight alpha, so its translucent pixels are too dark.** *bug, wrong result*
  - **Where:** crates/imaginarium/src/codec/mod.rs:126-166
  - **Defect:** tiff 0.11.3 decoder/image.rs:413-425 gives `RGBA` for associated and unassociated alike, and the codec never reads tag 338. The crate's formats and blend are straight alpha.
  - **Who meets it:** any person who loads a TIFF with associated alpha, a common export of compositing tools
  - **Target:** private `fn straighten<T: Sample>(pixels: &mut [[T; 4]])`, run when `find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)?` starts with 1 and the color type is RGBA: each color is `color · FULL_SCALE / alpha` under the crate's rounding (ties to even, an integer saturates, `f32` keeps its value), and alpha 0 makes color 0.
    Tests: 1×1 `[64,32,0,128]` with extra 1 = `[128,64,0,128]` (64·255/128 = 127.5, to even 128; 63.75 = 64); `[200,0,0,100]` = `[255,0,0,100]`; `[9,9,9,0]` = `[0,0,0,0]`; with extra 2 or none, unchanged.
  - **Note:** The revision of the func goes up with this change (SCA1)

- [ ] **IMG5: A JPEG cut short loads as a picture with a gray lower part and no error.** *bug, wrong result*
  - **Where:** crates/imaginarium/src/codec/mod.rs:65-125; crates/imaginarium/Cargo.toml
  - **Defect:** image 0.25.10 codecs/jpeg/decoder.rs fixes `set_strict_mode(false)` with no way to change it; zune-jpeg 0.5.17 mcu.rs fills the missing rows with 128 at the end of the scan, and with incremental mode on returns `ExhaustedData`, other leniency unchanged.
  - **Who meets it:** any person who loads a half-copied or half-downloaded JPEG
  - **Target:** the workspace names `zune-jpeg = { version = "0.5.17", default-features = false }`, `imaginarium` with the features `neon`, `std` and `x86`, its defaults. JPEG alone decodes through `zune_jpeg::JpegDecoder` with `set_strict_mode(false).set_incremental_mode(true)`, output `Luma` for a one-channel file, else `RGB`; size from `decode_headers` passes `check_stated` before the decode; EXIF through `decoder.exif()` to `Orientation::from_exif_chunk`. New case `CodecError::Jpeg(#[from] zune_jpeg::errors::DecodeErrors)`. `image` keeps PNG decoding and both encoders.
    Tests: a 64×64 RGB JPEG loads whole; cut to half its bytes it errors, baseline; the same for PNG and TIFF; the whole file without its last two bytes (no end marker) still loads. That last row is the one to watch in the first run.
  - **Needs:** IMG2 (orientation source)

- [ ] **IMG7: The byte count a TIFF header states can overflow and pass the size cap.** *bug, crash*
  - **Where:** crates/imaginarium/src/codec/mod.rs:148
  - **Defect:** 2^31 × 2^31 RGBA u8 states 2^64 bytes, which wraps to 0. AGENTS.md asks for one behavior in every build.
  - **Who meets it:** any person who opens a corrupt or hostile TIFF: a panic in a dev or MCP build; in a release build the cap is passed and the decoder's own overflow check refuses with an unrelated message
  - **Target:** `let stated = (size.pixel_count() as u64).saturating_mul(channel_count.count() as u64 * u64::from(bits / 8));`. The pixel count of two `u32` sides cannot overflow. Test: `raw_tiff([1 << 31; 2], &[8; 4], 2, &[&[0; 4]], Some(2))` with a cap of 2^30 gives `Oversized { stated: u64::MAX, max_bytes: 1 << 30 }`.

- [ ] **IMG8: Two shaders' end-of-buffer test wraps for an image within a few words of 4 GiB.** *bug, wrong result*
  - **Where:** crates/imaginarium/src/ops/blend/blend.wgsl (`if w * 4u >= params.byte_len`); crates/imaginarium/src/ops/contrast_brightness/contrast_brightness.wgsl (same line)
  - **Defect:** the dispatch rounds up to whole rows (gpu/compute_kernel.rs), so `w` passes 2^30 and `w * 4u` wraps to a small number. LEN12 rewrites that shader's bindings, so the two land together.
  - **Who meets it:** latent: no shipped caller runs a GPU op; library API only
  - **Target:** `if w >= arrayLength(&dst) { return; }`, `&data` in the contrast shader. The inner `offset >= params.byte_len` test then cannot wrap. No test at size; the parity tests hold the rest.
  - **Needs:** LEN12

- [ ] **LEN12: Blend allocates a full output image although it owns its destination.** *ram, cost*
  - **Where:** crates/lens/src/image/nodes/processing.rs:145-169; crates/imaginarium/src/ops/blend/mod.rs:118-139, cpu/mod.rs, cpu/blend_row.rs:55-92, blend.wgsl, gpu/mod.rs, bench.rs:112-121, cpu/tests.rs:17, gpu/tests.rs; crates/imaginarium/src/interleaved/row_groups.rs (`zip`); crates/imaginarium/examples/blend.rs:20, 39, examples/pipeline.rs:63
  - **Defect:** `ContrastBrightness::apply_cpu(&mut image)` is already in place and `Image::take_interleaved` copies only when the image is held elsewhere. `row_groups::zip` has no other user. Its overlapping last group is right for a separate output and wrong in place: it would blend some samples twice.
  - **Who meets it:** any person who blends: 24 MP RGB f32 is 288 MB more at the peak
  - **Target:** (Declared in the proposal.)
    `zip_in_place` runs a partial tail in `padded` scratch groups and copies back the live part, as `in_place` beside it does. The node checks alpha and descriptors on the borrows, then `Image::take_interleaved(mem::take(&mut inputs[1]))`.
    Tests: the scalar-against-tier table on rows of 1..=3·N+1 samples, which fails if a tail sample is blended twice (Add, alpha 1, src 0.25, dst 0.5 = 0.75 everywhere); a destination held elsewhere is unchanged after the node. Measure `cargo bench-all -- 'blend'`; keep unless a case is slower past the noise floor of docs/PERF.md.
  - **Needs:** IMG8 with it (same shader); before XTE1

- [ ] **SIM1: The asinh stretch turns pixels far below black white.** *bug, wrong result*
  - **Where:** crates/lumos/src/image_ops/stretch/simd/mod.rs:131-138; crates/lumos/src/image_ops/stretch/mod.rs:400-411 (the scalar eval); crates/simd/src/math.rs:243-250 (doc)
  - **Defect:** Python f32 model: for x under about -4096, `x²/(1+√(1+x²))` cancels `x` and `1 + u` rounds to a wrong positive number: asinh(-24_750_000) = +1.0986, asinh(-53_191_068) = +1.6094. With β = 1e-9 the sample -0.024_75 comes out 0.0513, and 847 of 19 999 samples on [-1, 0) come out bright. β this small comes from the auto solver alone, as the node offers no explicit β. The kernel's doc promises "not positive, or NaN". `MidtoneCurve`'s kernel already clamps its input first.
  - **Who meets it:** a person who runs Auto Stretch (Asinh, the default) on a mono image, or a color one Per Channel, whose sky is nearly noise-free (denoised or synthetic, σ about 1e-7 or less) and holds pixels well below black; an ordinary stack does not meet it, and Color Preserving is safe
  - **Target:** the kernel: `let x = v.max(isa.splat_f32(0.0)); (isa.asinh_f32(x * inv_beta) * inv_norm).max(0).min(1)`. The last `.max(0)` stays, as a subnormal β gives `0 · ∞ = NaN`. Scalar the same: `Self::unit(self.curved(if x > 0.0 { x } else { 0.0 }))`. `asinh_f32`'s doc: "For x < 0 the result is unspecified." Tests: `AsinhCurve::new(1e-9).eval(-0.024_75) == 0.0`; a plane of nine `-0.024_75`, black 0, is nine `0.0` on every tier; β = 1e-9 joins `asinh_and_identity_kernels_match_scalar`.
  - **Note:** The revision of the func goes up with this change (SCA1)

- [ ] **SCD-4: Logarithm at its default base answers 2.9999999999999996 for 1000, which an Int input reads as 2.** *bug, wrong result*
  - **Where:** crates/common/src/libm_ext.rs:180-182; crates/scenarium/src/builtin/math_library.rs:427-438
  - **Defect:** Python port of `libm` 0.2.16: ln/ln misses 10^n at n = 3, 6, 9, 12, 13, 15, 18, 21 and 2^n at n = 29, 31, 39, 47, 51, 55, 58, 59, 62; `log10` and `log2` are exact on all of them. One production caller.
  - **Who meets it:** any person who uses Logarithm on a power of ten or two
  - **Target:** `libm_log(self, base)`: base 10 is `self.libm_log10()`, base 2 is `self.libm_log2()`, else the quotient; doc: "exact on the powers of 10 and 2, where a quotient of two rounded logarithms is not". Tests: `1000.0_f64.libm_log(10.0) == 3.0`, `2f64.powi(29).libm_log(2.0) == 29.0`, `2.0_f64.libm_log(3.0) == 0.630_929_753_571_457_5` (unchanged); node row Logarithm(1000, 10) = 3.0.
  - **Note:** The revision of the func goes up with this change (SCA1)

- [ ] **IMG6: Nearest sampling rounds a half position to the even pixel, so a half-pixel shift doubles some pixels and drops others.** *bug, wrong result*
  - **Where:** crates/imaginarium/src/ops/affine_warp/cpu/packed_source.rs:48-54; crates/imaginarium/src/ops/affine_warp/shader.wgsl:50-52; crates/imaginarium/src/ops/affine_warp/cpu/tests.rs:57-79
  - **Defect:** `translate(0.5, 0)` on `[10,20,30,40]` samples -0.5, 0.5, 1.5, 2.5, which `round_ties_even` takes to 0, 0, 2, 2 = `[10,10,30,30]`. `(pos + 0.5).floor()` can itself round up for a position just under a half.
  - **Who meets it:** latent: only an example, tests and benches use `FilterMode::Nearest`; Transform is bilinear
  - **Target:** nearest takes the source point in pixel-area coordinates, before the 0.5 taken off for bilinear, and floors it, the rule of every GPU texture unit: `fn nearest<const N: usize>(self, point: Vec2)` reads `(point.x.floor() as i32, point.y.floor() as i32)`; the shader the same. The caller passes the unshifted point to nearest and `point - 0.5` to bilinear. Tests: `translate(0.5, 0)` keeps `[10,20,30,40]`; the 2× downscale of `[10,20,30,40]` is `[20,40]`, its test renamed to say that a tie takes the later pixel; the 2× upscale stays `[0,0,100,100]`.

- [ ] **IMG4: An RGBA TIFF is written without saying what its fourth sample is.** *bug, wrong behavior*
  - **Where:** crates/imaginarium/src/codec/mod.rs:255-269 (`write_tiff`)
  - **Defect:** tiff 0.11.3 encoder/mod.rs:718-732 writes 338 only through `extra_samples()`, which adds samples to the color type and so would make five.
  - **Who meets it:** any person who saves RGBA to TIFF and opens it in a program that follows TIFF 6.0, where a fourth sample needs `ExtraSamples`
  - **Target:** for the three RGBA formats, before `write_data`: `image.encoder().write_tag(Tag::ExtraSamples, &[ExtraSamples::UnassociatedAlpha][..])?`. Tests: tag 338 reads `[2]` for RGBA u8, u16 and f32 and is absent for the other six; all nine round trips keep their format.
  - **Saved format:** TIFF files gain tag 338 when RGBA

- [ ] **IMG10: A TIFF of more than 4 GiB is written almost to the end and then refused.** *bug, wrong behavior*
  - **Where:** crates/imaginarium/src/codec/mod.rs:255-269
  - **Defect:** tiff 0.11.3 `TiffEncoder::new` is classic; the strip offset after 4 GiB and the directory offset go through `K::convert_offset` to `u32` and error (encoder/mod.rs:781, 541). `new_big` writes BigTIFF, which this crate's decoder reads. The old file survives, as Save publishes.
  - **Who meets it:** any person who saves a very large mosaic: 20000×20000 RGB f32 is 4.8 GB, and no other format stores f32
  - **Target:** `const fn needs_big_tiff(byte_len: usize) -> bool { byte_len > u32::MAX as usize - (1 << 20) }`, the 1 MiB left for the header, directory and strip tables; `write_tiff::<C>` picks `TiffEncoder::new` or `new_big` and calls `fn write_strips<C, W, K: TiffKind>(encoder: TiffEncoder<W, K>, image: &InterleavedImage)`. Tests: 4_293_918_719 is false, 4_293_918_720 true; a 2×2 image written through `new_big` reads back equal.
  - **Saved format:** BigTIFF, for those files only
  - **Needs:** IMG4 with it (same function)

- [ ] **IMG9: A JPEG is always saved at quality 75, stated nowhere and out of reach.** *api, wrong behavior*
  - **Where:** crates/imaginarium/src/codec/mod.rs:53, 187-211; crates/imaginarium/src/codec/raster_format.rs:52-58; crates/lens/src/image/nodes/io.rs:45-54, 99-142; crates/lumos/src/io/raster.rs:157-167
  - **Defect:** image 0.25.10 codecs/jpeg/encoder.rs:391-392, `JpegEncoder::new` is `new_with_quality(w, 75)`.
  - **Who meets it:** any person who saves a JPEG with Save Image
  - **Target:** (Declared in the proposal.)
    `save_jpg` writes through `JpegEncoder::new_with_quality(out, quality.get()).write_image(..)`; `save_png` and `write_tiff` do not take the quality. Save Image gains `.input(4, InputDecl::required("Quality", DataType::Int).int_span(IntSpan::between(1, 100)).default(ConstValue::Int(85)))`, described "JPEG quality, 1 to 100: higher keeps more and writes a larger file. PNG and TIFF are lossless and do not read it.", and its lambda builds the quality with `JpegQuality::checked`, so a wired 0 or 101 fails the node with that error and writes no file. lumos's raster saver, the example and the bench pass `JpegQuality::default()`.
    A placed Save Image takes the default at the next load, as any func that gains an input.
    Tests: `JpegQuality::checked` of 0 and 101 is an error, of 1 and 100 is not; the first quantization table of a JPEG saved at 85 equals the one from `new_with_quality(.., 85)` and differs from that at 75; one PNG saved at 1 and at 100 has equal bytes; the node's default equals `JpegQuality::default()`; the node with a wired 0 fails and leaves the file that was there.
  - **Saved format:** documents: Save Image has a fourth input. JPEG files are larger at the default than before.

- [ ] **XDU-7: Saving an image file by its extension is written in lens and in lumos.** *dup*
  - **Where:** crates/imaginarium/src/codec/raster_format.rs:52-58; crates/imaginarium/src/error/mod.rs:50; crates/lens/src/image/nodes/io.rs:4, 45-54; crates/lumos/src/io/raster.rs:4, 157-167; crates/imaginarium/examples/shared/mod.rs:28-35; crates/imaginarium/src/codec/bench.rs:71-75
  - **Defect:** four copies of `BufWriter` + `encode` + `flush`, `BufWriter<W>` is `Seek` for a `Write + Seek` `W`, so the codecs' `&mut dyn WriteSeek` takes it. `CodecError` has no `io::Error` case: the encoders' write failures arrive inside `image::ImageError` and `tiff::TiffError`, so the flush needs one.
  - **Who meets it:** whoever adds a third caller: a missed `flush` publishes a cut file as a success. Both callers of today flush
  - **Target:** `encode` owns the buffering; callers pass the raw file:
    ```rust
    /// Encodes into `out` through a buffer of its own, flushed before it returns, so a write that
    /// fails at the end is this call's error.
    pub fn encode(self, image: &InterleavedImage, quality: JpegQuality, out: impl Write + Seek) -> Result<(), CodecError> {
        let mut out = BufWriter::new(out);
        codec::encode(image, self, quality, &mut out)?;
        Ok(out.flush()?)
    }
    ```
    ```rust
    // imaginarium/src/error/mod.rs, CodecError
    #[error("the encoded image does not write")]
    Write(#[from] io::Error),
    ```
    Both savers become `fs::publish(path, fs::PublicationMode::Durable, |file| Ok(format.encode(image, quality, file)?))`; the example and the bench drop their `BufWriter`. A failed flush so reads as lens's `RasterFileError::Codec` and lumos's `WriteError::Raster`, no longer as their I/O case. The extension lookup stays in each: each names its own error.
    Test in imaginarium/src/codec/tests.rs: a `Write + Seek` over a `Cursor` whose `write` errors once the sink holds 1 byte; a 1×1 `MONO_U8` PNG (under 100 bytes, so all of it sits in the buffer until the flush) makes `encode` return `Err(CodecError::Write(_))`, and the same image into a plain `Cursor` reads back equal.

- [ ] **XDU-9: `PlanarDesc::checked` and `InterleavedDesc::checked` are one check written twice, and their `new`s differ.** *dup*
  - **Where:** crates/imaginarium/src/planar/planar_desc.rs:24-52; crates/imaginarium/src/interleaved/interleaved_desc.rs:20-52; crates/imaginarium/src/error/mod.rs:10-24
  - **Defect:** the bodies differ in `pixel_byte_len` alone. One signature `new(size: USize2, _)` would break 204 of the 251 `PlanarDesc::new` calls, which pass a tuple. The other direction breaks none: a script found no `const` or `const fn` that calls `InterleavedDesc::new`, and `USize2` goes into `impl Into<USize2>`. `lumos::frame_desc::checked` calls `PlanarDesc::checked` in a `const fn`, so both `checked` stay `const`.
  - **Who meets it:** library API only
  - **Target:** (Declared in the proposal.)
    `checked` in a `const fn` matches on the result: `if let Err(error) = DescError::check_size(..) { return Err(error); }`. The restated panic texts go.
    Tests: both `checked_names_the_first_rule_broken` tables stay, one per `pixel_byte_len`, and hold the shared check; `InterleavedDesc::new((4, 0), MONO_U8)` panics "height must be positive" as its test asks now. A zero-size panic for a too large size now names the size.

- [ ] **XDU-10, SCG-10: Public items that only tests reach, not gated as AGENTS.md "Test code" asks.** *dead*
  - **Where:** crates/imaginarium/src/gpu/gpu_image.rs:3, 78-84, 130-168, 197-245; crates/imaginarium/Cargo.toml (`tokio`); crates/scenarium/src/runtime/any_state.rs:52-59, 97-119; crates/scenarium/src/graph/wiring.rs:83; crates/scenarium/src/graph/mod.rs:677-684, 749-755, 1086; crates/common/src/fs/mod.rs:122-125
  - **Defect:** each word searched over all crates, tests, benches, examples and both submodules. `Graph::subscribe` (graph/mod.rs:749) is one of them: its callers are `TestGraph`, darkroom's gated document fixture and tests; the edit steps go through `set_subscription_state`, and `remap` through `Wiring::subscribe`. With `to_image_async` gone nothing awaits the read-back, so imaginarium's optional `tokio` goes too.
  - **Who meets it:** library API only
  - **Target:** - gpu_image.rs: delete `to_image_async`. `Readback::mapped` is `std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>` from `sync_channel(1)`, `wait` reads `self.mapped.recv().expect("the map callback runs once")?`; `wgpu = ["dep:wgpu", "dep:pollster"]`, the `tokio` line removed. The test keeps its poll thread, as that is the race `wait`'s comment names, and reads through `copy.to_image(gpu).unwrap()`.
    - any_state.rs: delete `get_or_default`; its two tests call `get_or_insert_with(u32::default)`, and `seeding_with_a_closure_over_a_mismatch_panics` goes as the same test.
    - graph/mod.rs: `insert_seeded`, `subscribe`, `unsubscribe` move into the existing `internals` module's `impl Graph`; wiring.rs gains a last `#[cfg(feature = "internals")] pub(crate) mod internals` with `impl Wiring { pub fn is_subscribed(..) }`. darkroom's tests reach them through the `internals` feature it already turns on.
    - `common::fs::open_write` moves to `common::internals::open_write`, same signature; its four callers are tests (lumos loader/tests.rs:96, 103, decode_cache/mod.rs:430, scenarium worker/tests/cache.rs:105).
    No new test. `cargo gate-ship` and `gate-lint` over `--features internals` show a wrong gate.
  - **Needs:** none; `get_or_default` goes here alone

- [ ] **SIM2: `F32x8::min_positive`, kept for a measured NEON gain, lost both its callers.** *perf, cost*
  - **Where:** crates/imaginarium/src/ops/contrast_brightness/cpu/affine_row.rs:131; crates/imaginarium/src/ops/blend/cpu/blend_row.rs:182; else the op itself: crates/simd/src/f32x8.rs:47, backend/neon/f32x8.rs:114, backend/neon/mod.rs:6, backend/portable/f32x8.rs:87, tests.rs:121
  - **Defect:** a search finds only the simd test calling it; docs/PERF.md records it as kept, contrast f32 0.83-0.84 and blend f32 0.89-0.94. Both bounds are positive or +∞ in every lane (`Clamp::high`), which is its contract.
  - **Who meets it:** any person who runs contrast or blend on an f32 image on aarch64
  - **Target:** `self.low.max(values).min_positive(self.high)` at both sites, results bit-identical, held by the existing tier tests. Measure on aarch64: `cargo bench -p imaginarium --bench imaginarium --features internals -- 'atomic/(contrast_brightness|blend)/cpu/.*f32'`. If neither case gains more than 4 %, delete the op, its three impls and its test row instead, and correct docs/PERF.md. M6 says which.
  - **Needs:** LEN12 (same blend row)

- [ ] **SIM3: No test holds RCD's vector tiers to the scalar reference.** *test*
  - **Where:** crates/lumos/src/image/cfa/demosaic/bayer/rcd/tile.rs:684-696
  - **Defect:** rcd/tests.rs calls the dispatched `demosaic` alone, and `estimate_green` on the portable tier alone. The pattern is markesteijn/tile.rs:816-850.
  - **Who meets it:** maintainers; the rule "a test holds each tier the CPU has to it" (AGENTS.md) is broken for the default Bayer demosaic
  - **Target:** a test in tile.rs, for crops TILE×TILE and (TILE-21)×(TILE-13): `cfa` from `TestRng` in [-0.5, 0.5), with a NaN, +∞, -∞, -0.0 and a pair that cancels exactly placed in the interior; run `Stages` on `IsaTier::portable()` and on each of `IsaTier::supported()`; the crop's interior RGB is equal by bits, two NaNs being equal.

- [ ] **SIM4: `exp_f64`'s test allows five times the error its doc states and skips part of the range.** *test*
  - **Where:** crates/simd/src/math.rs:13, 110; crates/simd/src/tests.rs:700-731
  - **Defect:** the docs say "under 2e-13", the test asserts 1e-12 and lets any result under 1e-300 pass.
  - **Who meets it:** maintainers
  - **Target:** both docs "within 2ε relative"; the test sweeps -708 to 709 by 0.5, ends included, padded to whole lanes, and asserts `error <= 2.0 * f64::EPSILON` against `libm`; the 1e-300 escape goes. If a run shows up to 3ε, doc and test both say 3ε.

- [ ] **IMG12: No test holds a cut file, a big-endian or compressed TIFF, or a warp with a translation on the GPU.** *test*
  - **Where:** crates/imaginarium/src/codec/tests.rs:136-235; crates/imaginarium/src/ops/affine_warp/gpu/tests.rs:20-35; crates/imaginarium/src/ops/blend/gpu/tests.rs; crates/imaginarium/src/ops/contrast_brightness/gpu/tests.rs
  - **Defect:** read all three; the cases are absent. A row with `1e30, INF` cannot be asked of a GPU: gpu/packed.wgsl notes that WGSL lets an implementation assume no infinity, `1e30 · 1e30` is one, and `assert_matches_cpu` is an absolute 1e-6.
  - **Who meets it:** maintainers
  - **Target:** `raw_tiff` takes a byte order; a big-endian u16 pixel 0x0102 reads 258; photometric 0 (WhiteIsZero) `[0,255]` reads `[255,0]`; one LZW and one Deflate file made with the `tiff` encoder equal the uncompressed one; a PNG and a TIFF cut to half their bytes error (JPEG with IMG5). GPU warp rows: `translate(0.5, 0)` bilinear, `translate(1000, 1000)` all zero. One f32 row `[-1.0, 0.0, 1.0, 2.0]` through blend and contrast under each `Clamp`, GPU against CPU.

- [ ] **XTE1: Most node funcs are never run by a test that looks at their output.** *test*
  - **Where:** crates/lens/src/image/nodes/tests.rs:203-241; crates/lens/src/astro/nodes/tests.rs; crates/scenarium/src/internals/func_invoker.rs:33-55
  - **Defect:** Blend and Transform assert `is_ok()` alone; a lambda reads `inputs[n]` by position, so a swap passes. `channel_affine.rs` confirms the contrast formula (0.5·(1-c) + b + v·c).
  - **Who meets it:** maintainers; LEN1 is a bug this let through
  - **Target:** `pub async fn call_demanding(&mut self, func: &Func, inputs: impl IntoIterator<Item = DynamicValue>, demand: &[OutputDemand]) -> InvokeResult<Vec<DynamicValue>>`, which `call` delegates to with every output demanded. Table tests, mono f32 unless said:
    Brightness / Contrast 0.25, brightness 0.125, contrast 2 = 0.125. Blend Normal, alpha 0.25, source 0.75, destination 0.25 = 0.375; Subtract, alpha 1, source 0.25, destination 0.75 = 0.5. Convert RGB u8 (0,255,51) to RGBA u8 = (0,255,51,255); "As Is" = the same descriptor and bytes. Transform: LEN1's rows, and Translate X 1 alone = `[0,10,20, 0,40,50, 0,70,80]`, Translate Y 1 alone = `[0,0,0, 10,20,30, 40,50,60]`.
    Each lumos op node equals the op's own `apply` on a clone of the frame, for two configs whose outputs differ. Build Masters with one role wired at a time: `Masters`' `Display` names that role alone. Stack Lights with a dark wired logs a calibration. The ML nodes need a model: ml.rs's tests say that only `real-data` runs them.
  - **Needs:** LEN1, LEN12

- [ ] **XTE4: Imaginarium's GPU tests pass without running when no device opens.** *test*
  - **Where:** crates/imaginarium/src/internals/mod.rs:54-77; ops/contrast_brightness/gpu/tests.rs:15; ops/blend/gpu/tests.rs:16; ops/affine_warp/gpu/tests.rs:17; gpu/compute_kernel.rs:182; gpu/gpu_image.rs:218; gpu/mod.rs:167; .github/workflows/ci.yml:49
  - **Defect:** all six sites return early on `None`; libtest hides a passing test's stderr, so the "skipped" line is never seen. palantir's AGENTS.md rules "Every test needs a GPU adapter", and the same gate builds on it. A machine without `wgpu` still has `gate-lint-nogpu`.
  - **Who meets it:** maintainers; CI stays green if its software Vulkan driver stops installing
  - **Target:** `pub(crate) fn test_gpu() -> &'static Gpu` over `static TEST_GPU: LazyLock<Gpu>`, which panics with `"no GPU device, install a software Vulkan driver: {ErrorChain}"`; the six `let … else` become `let gpu = test_gpu();`. The CI comment: "imaginarium's GPU tests need a device, and a runner has no GPU." imaginarium's AGENTS.md: "The tests need a GPU adapter; a headless machine a software Vulkan driver."

## Batch 13: What nodes declare and report

Files: `common`: `introspect`; `common-derive`: `kind.rs`, `lib.rs`; `darkroom`: `core/document`, `core/preview_sink`, `core/worker_bridge`, `gui/pane`, `gui/state`, `gui/widgets`; `imaginarium`: `Cargo.toml`, `lib.rs`, `ops`; `lens`: `astro/config`, `astro/nodes`, `choice.rs`, `config_node.rs`, `image`, `lib.rs`; `lumos`: `image_ops/ml`, `progress/`; `scenarium`: `Cargo.toml`, `builtin`, `data`, `decl`, `exec`, `internals/program`, `internals/test_graph`, `lib.rs`, `library`, `runtime`, `worker`.

- [ ] **SCD-7: A NaN or an infinity on an Int input reads as 0 or as the largest integer.** *bug, wrong result*
  - **Where:** crates/scenarium/src/data/const_value.rs:56-63; crates/scenarium/src/data/data_type/mod.rs:148-170; crates/scenarium/src/exec/compile/compiled_graph.rs:40-46; crates/scenarium/src/exec/compile/mod.rs:275; crates/scenarium/src/exec/executor/mod.rs:774-791; crates/scenarium/src/exec/cache/runtime_cache/mod.rs:459, 534; crates/scenarium/src/internals/program/node_builder.rs:82, 92, 107; crates/scenarium/src/exec/compile/tests/mod.rs:207
  - **Defect:** `*value as i64` saturates. `as_i64` answering `None` alone is not enough: `DataType::accepts_const` admits any numeric scalar on an Int port, so an authored NaN would pass the gate and then panic in `required_i64`. A finite value past `i64` saturates just as quietly.
  - **Who meets it:** any person who wires a computed float into an Int input: Divide(0, 0) into Stack Lights' Reference aligns to frame 0 with no word
  - **Target:** (Declared in the proposal.)
    `foreign_path_input` becomes `fn refused_input(&self, node_idx: NodeIdx) -> Option<RunError>`, one pass over the resolved inputs for both refusals.
    Tests: NaN, +∞ and 1e300 wired into an Int input fail the node with `"<name>" must be an integer, got NaN` (`inf`, …) and the lambda does not run; 2.7 reads 2, -2.7 reads -2; an authored `Float(NaN)` on an Int port is refused by the gate.
  - **Needs:** LEN10, SCD-6 (the port name)

- [ ] **LEN10, SCD-6: A refused input is named by a 0-based index that the editor shows nowhere.** *api, wrong behavior*
  - **Where:** crates/scenarium/src/exec/error.rs:22-46; crates/scenarium/src/exec/executor/mod.rs:643-646, 774-791; crates/scenarium/src/exec/compile/compiled_graph.rs:40-46; crates/scenarium/src/exec/compile/mod.rs:270-287; crates/scenarium/src/exec/executor/tests.rs:226-240
  - **Defect:** crates/darkroom/src/gui/state/run_state/mod.rs:441-446 turns the error into text with only the program at hand, and an instance shows the message of a node inside it, so resolving the index against the drawn node names the wrong port for a failure inside a compound. The executor knows the node that failed, and logs, the MCP server and the editor all read its text.
  - **Who meets it:** any person whose node refuses a value: Quality Limit, the 13th row, reads "input 12 must be a finite limit above 0"
  - **Target:** (Declared in the proposal.)
    `CompiledGraph` gains the input names beside `inputs`, as one text buffer and a span per input (`input_names: String`, `input_name_spans: IdxVec`-aligned with `inputs`), filled in the same compile loop; `fn input_name(&self, node: NodeIdx, idx: usize) -> &str`. The executor's `map_err` turns `InvokeError::InvalidInput { idx, expected, actual }` into `RunError::InvalidInput`. A lambda still names its input by index, and `InvokeError`'s own text stays, so the `FuncInvoker` tests (lens stacking.rs:566, 570, 664, 709) do not change. Output-index errors stay: they are a node author's bug.
    Tests: a graph run of Blend with Alpha wired to 1.5 fails with `"Alpha" must be an alpha in [0, 1], got 1.5`; the same inside a compound shows that text on the instance; the foreign path text of executor/tests.rs reads the declared name.

- [ ] **LEN8: The knobs of every Build … Config node have no description and no range.** *api, wrong behavior*
  - **Where:** crates/lens/src/config_node.rs:106-119 (`declare_fields`); crates/common/src/introspect/mod.rs (`FieldDesc`); crates/common-derive/src/lib.rs; every `#[derive(Introspect)]` config of crates/lens/src/astro/config
  - **Defect:** `declare_fields` sets label, type and default alone; `FieldDesc` holds nothing more. crates/scenarium/src/decl/value_domain/mod.rs:3-13 refuses "the range in a port's description, which no gate read", so a span belongs in the domain. Reusing Rust doc comments is refused: they hold rustdoc links and code names.
  - **Who meets it:** any person who sets a config field: no help text, and an impossible value is refused only when the run starts
  - **Target:** (Declared in the proposal.)
    Written `#[config(help = "…", min = 0.0, max = 1.0)]`. The derive refuses a field with no `help`, a `min`/`max` on a non-number, and a `max` with no `min`. `declare_fields` maps `help` to `.description(..)` and `span` to `IntSpan`/`FloatSpan`. A range with an open end stays with the config's own `validate`.
    Tests: the derive on a struct with `min = 0.0, max = 1.0` gives `FieldSpan::Float { min: 0.0, max: Some(1.0) }`; Build Background Config's and Denoise's inputs: Denoise Strength admits 0.0 and 1.0, refuses 1.5 and -0.1; every config node's input has a description.
  - **Needs:** LEN6

- [ ] **LEN6: A config field's enum shows raw identifiers ("average_neutral") where the same enum elsewhere shows labels.** *structure, wrong behavior*
  - **Where:** crates/common/src/introspect/mod.rs:178-185 (`FieldKind::Enum`); crates/common-derive/src/kind.rs:120-128; crates/scenarium/src/data/data_type/enum_type.rs; crates/scenarium/src/library/mod.rs:225-245; crates/lens/src/config_node.rs:151-164 and its tests 215-260; crates/lens/src/astro/config/choice.rs:15-36; crates/darkroom/src/gui/pane/graph_ui/node_ui/const_editor/mod.rs:169-192
  - **Defect:** the derive already emits `LABELS` (crates/common-derive/src/lib.rs:119-139), and `Choice::input` zips them into `ValueVariant`s on each port. Labels on the port would repeat them per port and write them into a document whose compound exposes that port. The enum type is the one place every port of it reads.
  - **Who meets it:** any person who opens an enum dropdown on a Build … Config node
  - **Target:** (Declared in the proposal.)
    The derive fills `labels: <#ty as IntrospectEnum>::LABELS`. `register_field_enum` and `Choice::register` register name/label pairs; `Choice::input` drops its `.variants(..)`. The dropdown shows `label` and stores `name`. `Preset` keeps its `ValueVariant`s, as its port type is a Custom type. Other `EnumType::new` callers compile unchanged through `From<&str>`.
    Tests: the type of Build SCNR Config's Protection has variants (name, label) `average_neutral/Average Neutral`, `additive_mask/Additive Mask`, `maximum_neutral/Maximum Neutral`, `maximum_mask/Maximum Mask`; the const editor's options for it read the labels and a pick writes `average_neutral`; a repeated label panics.
  - **Needs:** LEN8 with it (same structs)

- [ ] **LEN5: Stack Lights starts on "Wide Field" detection, and lumos's own default cannot be picked.** *bug, wrong behavior*
  - **Where:** crates/lens/src/astro/config/stacking.rs:12-32; crates/lens/src/astro/config/preset/tests.rs (names list and `each_pick…`)
  - **Defect:** crates/lens/src/astro/config/preset/mod.rs:28-42 defaults to `VARIANTS[0]` = `WideField`. crates/lumos/src/star_detection/star_detection_config/mod.rs:62-78: default is fallback FWHM 4.0, min area 5, min stars 10; `wide_field()` is 6.0, 7, 15, "wide stars, FWHM 5-8 px". Registration already lists `Default` first. The name also misleads: a wide-field lens gives small stars. The effect on a real stack is not measured (M8). The sample project holds no detection pick.
  - **Who meets it:** any person who adds Stack Lights and leaves Detection alone
  - **Target:** `enum DetectionPreset { Default, #[config(label = "Wide Stars")] WideField, HighResolution, CrowdedField, PreciseGround }`, `Default => StarDetectionConfig::default()`. Tests: names are `["default","wide_field","high_resolution","crowded_field","precise_ground"]`; the per-pick table gains the Default row; for every preset family, the default pick's config equals the config of the matching Build node with untouched knobs (this holds the rule for the next family).
  - **Saved format:** a new variant string `default`; saved `wide_field` keeps its meaning

- [ ] **LEN7: Four nodes do not say they need a stretched image, and Blend's Alpha text is true of one mode only.** *docs, wrong behavior*
  - **Where:** crates/lens/src/astro/nodes/processing.rs:54, 74, 84; crates/lens/src/astro/nodes/ml.rs:108; crates/lens/src/image/nodes/processing.rs:195
  - **Defect:** lumos states it for all four: image_ops/color_calibration/scnr.rs:12, image_ops/hdr/mod.rs:31, image_ops/local_contrast/mod.rs:18, image_ops/ml/remove_stars.rs:4, 23. ML Denoise and Color Balance already say theirs. Alpha 1 in Multiply is the product, not "full source".
  - **Who meets it:** any person who reads a node's description while wiring an astro chain
  - **Target:** SCNR "Removes the residual green cast (SCNR) of a stretched image."; HDR "Compresses the large-scale dynamic range of a stretched image (multiscale HDR)."; Local Contrast "Enhances the local contrast of a stretched image (CLAHE)."; ML Star Removal "Splits a stretched image into starless and stars with a StarNet ONNX model."; Alpha "Share of the blended result over the destination: 0 keeps the destination, 1 is the full blend."

- [ ] **XDU-6: An enum picked on a node is declared two ways, by a derive and by hand.** *structure*
  - **Where:** crates/imaginarium/src/ops/blend/mod.rs:36-70, 173-190; crates/imaginarium/src/ops/clamp.rs:21-29, 62-78, 90-107; crates/imaginarium/src/lib.rs:28-29; crates/imaginarium/Cargo.toml; crates/lens/src/image/display_stretch.rs:5-11, 26-66, 78-94; crates/lens/src/lib.rs:16-19; crates/lens/src/image/nodes/mod.rs:14-31; crates/lens/src/image/nodes/processing.rs:41, 79-88, 147-149, 188-190; crates/lens/src/astro/config/choice.rs (moves to crates/lens/src/choice.rs); crates/lens/src/astro/config/preset/mod.rs:26-39; crates/common/src/introspect/mod.rs:311; crates/common-derive/src/lib.rs:134; crates/darkroom/src/core/preview_sink/mod.rs:52-62, 98-108; crates/darkroom/src/core/document/mod.rs:546-550; the sample documents below
  - **Defect:** four things decide the shape. (1) `ALL` is read by 9 test and bench sites of imaginarium, so deleting it needs a derived list. (2) `DisplayStretch` is registered by darkroom, and `Choice` is `pub(crate)` in lens. (3) `Choice::input` names the port as the enum and makes it required, where Blend's port is "Mode" and Preview's "Display" is optional and const-only. (4) the derive would label `BlackAndWhite` otherwise than today's "Black and White". lumos's `Framing` already carries the derive with its UUID, so an algorithm crate doing so is the precedent.
  - **Who meets it:** whoever adds a variant: one missed in a hand-written `ALL` cannot be picked, and nothing fails to compile
  - **Target:** (Declared in the proposal.)
    Uses: `InputDecl::required("Mode", BlendMode::DATA_TYPE).default(BlendMode::default_const())`; `Clamp::input(..)`; in darkroom `InputDecl::optional("Display", DisplayStretch::DATA_TYPE).const_only().default(DisplayStretch::default_const())`, `DisplayStretch::register(library)`, and `value.as_enum().and_then(DisplayStretch::from_variant)` in `preview_stretch`. Lambdas read `BlendMode::of(&inputs[2])`.
    Deleted: the three `ALL` arrays, `name()`, `FromStr` impls, `UnknownBlendMode`, `UnknownClamp`, `UnknownDisplayStretch`, `BLENDMODE_*`, `CLAMP_*`, `DISPLAY_STRETCH_*`. `ConversionFormat` stays on `FromStr` and `required_enum_as`: it is "As Is" and every `ColorFormat`, which no fieldless derive can state.
    Tests: the three round-trip tests assert `VARIANTS` and `LABELS`: `["normal","add","subtract","multiply","screen","overlay"]` / `["Normal","Add","Subtract","Multiply","Screen","Overlay"]`; `["none","black","black_and_white"]` / `["None","Black","Black and White"]`; `["linear","auto"]` / `["Linear","Auto"]`. common's derive test adds `ALL`. lens nodes/tests.rs:38, 46, 176, 178 take "normal" and "black"; preview_sink/tests.rs:29 takes "linear".
  - **Saved format:** documents: the saved pick of Blend `Mode`, `Clamp` and Preview `Display` goes from "Normal", "Black", "Linear" to "normal", "black", "linear". Edit crates/darkroom/sample/sample.darkroom (16 lines) and crates/darkroom/src/gui/app/session/bench.darkroom (12 lines), every `Enum("Add" | "Black" | "Linear" | "Normal")`; the other literals there are of enums already derived, or `ConversionFormat`. A project saved before keeps the old pick as a ghost constant the load reports; its Blend and Brightness / Contrast nodes need the pick made again, and a Preview shows Linear

- [ ] **SCD-10: Leftovers on scenarium's public surface.** *dead*
  - **Where:** crates/scenarium/src/runtime/any_state.rs:52-59, 98-119; crates/scenarium/src/library/mod.rs:148, 157, 239; crates/scenarium/src/decl/cache_mode.rs:69; crates/scenarium/src/lib.rs:99; crates/scenarium/src/library/library_builder.rs:110, 128, 157; crates/scenarium/src/library/func_redirect.rs:14, 21; crates/scenarium/src/runtime/ctx_manager.rs:35; crates/scenarium/Cargo.toml:11
  - **Defect:** a word search over every crate: the four are read inside scenarium only. Public docs link `MAX_REDIRECTS`: narrowed as is, `gate-doc` fails on a link to a private item.
  - **Who meets it:** maintainers
  - **Target:** `knows_type`, `registered_name`, `caches_in_ram` and `MAX_REDIRECTS` become `pub(crate)`, `has_type_default` private; the four public docs say "8 steps" in words; the panic text says `cur_program_id`; hashbrown's `serde` feature goes (a compile check settles it).

- [ ] **LOP5: `OnnxModel` opens a path and carries a public stride no one sets.** *api*
  - **Where:** crates/lumos/src/image_ops/ml/backend/mod.rs:34-95, :145-165; crates/lumos/src/image_ops/ml/backend/tests.rs:121, :148-174, :323; crates/lumos/src/image_ops/ml/tests/real_data_ml_denoise.rs:35; crates/lumos/src/image_ops/ml/tests/real_data_star_removal.rs:23; crates/lens/src/astro/nodes/ml.rs:140-190
  - **Defect:** `load(path)` calls `fs::read`; `stride` is only ever `DEFAULT_STRIDE`. Two callers, both in lens. `MlError::Config` has one source, the stride check.
  - **Who meets it:** library API only; it breaks the rule "A library takes bytes, readers and writers, never paths"
  - **Target:** (Declared in the proposal.)
    `MlError` loses `Read` and `Config`. `run_tiles` keeps its `stride` argument, which its tests vary, and asserts `1..=MAX_STRIDE`; `validate_stride` and `the_stride_must_cover_the_frame` go. The other tests pass `STRIDE`.
    In lens, `nodes/ml.rs`:
    `KeptModel::current` reads through `common::fs::read` and hands the bytes to its loader, now `fn(&[u8]) -> Result<_, MlError>`. `invoke_error` maps `Ml(MlError::Cancelled)` to `InvokeError::Cancelled`, the rest to external. If lens has no `thiserror`, write the two impls as its other errors do. The real-data tests read the bytes themselves. Tests: a missing file gives `ModelError::Read` with that path; `from_bytes(b"not a model")` gives `MlError::Model`.

- [ ] **LEN11: A changed ONNX model is loaded while the old one is still held, and the kept model is shared through an `Arc<Mutex>` nothing shares.** *ownership, cost*
  - **Where:** crates/lens/src/astro/nodes/ml.rs:38-54, 76-110, 156-200 and its tests; crates/lens/src/astro/nodes/runtime.rs:25-41; crates/scenarium/src/runtime/any_state.rs
  - **Defect:** `KeptModel::shared` clones the `Arc`, the state keeps its own, and `current` calls `load` before either is dropped. Its comment says "a node runs one at a time, so nothing waits on it". Taking the model needs care: `run_on_planes` can fail on the image before the closure runs, which would drop a taken model.
  - **Who meets it:** any person who re-saves or switches the model file of ML Denoise or ML Star Removal: about 125 MB and an ONNX session twice at the peak
  - **Target:** (Declared in the proposal.)
    Order in the node: planes first, then `state.take()`, then the blocking op, which returns `(result, kept)` whatever the op's outcome, then `state.set(kept)`, then the result's `?`. A failed load leaves the slot empty.
    Tests: the existing reuse test; a `T` with a drop counter shows the stale model dropped before `load` is called; an op that fails keeps the model; `take::<u32>` on a held `String` is `None` and leaves it.
  - **Needs:** LOP5 (`ModelError`, and bytes in place of the path); SCD-10 (same file)

- [ ] **SCD-8: A constant has three routes to its text, and `DynamicValue` two.** *dup*
  - **Where:** crates/scenarium/src/data/const_value.rs:113-147, 236-256; crates/scenarium/src/data/dynamic_value.rs:228-259, 349-352; crates/scenarium/src/lib.rs:21; crates/scenarium/src/builtin/system_library.rs:23, 48, 77-78, 127; crates/scenarium/src/internals/test_graph/mod.rs:597; crates/darkroom/src/gui/widgets/format/shown_value.rs:59; crates/darkroom/src/gui/pane/inspector.rs:509; crates/darkroom/src/gui/pane/graph_ui/node_ui/port_row/mod.rs:810; crates/darkroom/src/gui/pane/graph_ui/node_ui/input_field/tests.rs:14, 18
  - **Defect:** a search for the three names over all crates gives exactly these sites. The two `DynamicValue` routes differ only for `Unbound`, which the required inputs of Print, To String and Concat never hold.
  - **Who meets it:** maintainers
  - **Target:** `impl fmt::Display for ConstValue` with `ValueText`'s body; `ValueText`, its export, `value_text` and both `to_value_string` deleted; `DynamicValue`'s `Display` stays, `Unbound` as `-`. Callers write `{value}` or `.to_string()`. The tests become one table over `to_string()` with today's strings.

- [ ] **SCD-9: `EventStateGuard` wraps a `MutexGuard` to forward `Deref` alone.** *structure*
  - **Where:** crates/scenarium/src/runtime/shared_any_state.rs:13-41; crates/scenarium/src/lib.rs:104
  - **Defect:** no other crate names it; its documented property, not `Send`, is `MutexGuard`'s.
  - **Who meets it:** maintainers
  - **Target:** `pub fn lock(&self) -> MutexGuard<'_, AnyState> { self.inner.lock_unpoisoned() }`, the doc kept; the type, two impls and the export deleted.

- [ ] **XOW-5: Lumos counts its stacking progress, and nothing shows it.** *structure, wrong behavior*
  - **Where:** crates/lumos/src/progress/; shipped callers crates/lens/src/astro/nodes/stacking.rs:350 and crates/lens/src/astro/nodes/calibration/mod.rs
  - **Defect:** both callers pass `ProgressMonitor::from(cancel)`, whose callback is `None`; `ProgressCallback::new` appears in lumos's tests alone; `examples/full_pipeline.rs` runs unattended. No document plans or refuses it.
  - **Who meets it:** any person who stacks: a run of minutes shows only its elapsed time
  - **Target:** (Declared in the proposal.)
    `ReportMailbox`: a `Working` supersedes the held `Working` of the same node, so a hidden window's queue does not grow by one a step. `RunState`: a `Working` changes a node only while its status is `Running`, so one from a cancelled lambda that still winds down does not bring it back; one of a node the installed program does not hold is dropped too, before `assert_reported`, as that thread outlives the install. The footer reads `Registering 12 / 80` beside the elapsed time.
    lens: Stack Lights and Build Masters pass `ProgressMonitor::new(ProgressCallback::new(move |p| steps.report(..)), cancel)`, with a label for each `StackingStage`: Preparing, Registering, Loading, Combining, Drizzling.
    Tests: the mailbox keeps the last of three `Working` of one node, and one each of two nodes; `Started` stays; a `Working` after `Succeeded`, one with no `Started` and one of a node no longer installed change nothing; the footer's text; a stack of 3 lights reports `Preparing 1/3, 2/3, 3/3` in order; a node run by the engine alone reports nowhere and does not fail.

## Batch 14: Flags and star detection

Files: `lumos`: `bg_mesh/mesh_workspace`, `bg_mesh/tile_stats`, `bit_buffer2`, `calibration/cosmic_ray`, `calibration/defect_map`, `combine/measured_set`, `combine/reducer`, `drizzle`, `image/cfa`, `image/flags`, `image/metadata`, `math/statistics`, `pipeline`, `registration/resample`, `star_detection`.

LCA-1 first: LSA1, LSA3 and the drizzle read the flags it corrects.

- [ ] **LCA-1, LCA-2: A repair replaces a photosite's value and keeps the SATURATED and FLAT_FLOOR of the value it replaced, so every later reader takes a neighbours' median for a bound.** *bug, wrong result*
  - **Where:** crates/lumos/src/image/cfa/cfa_image.rs:143-165 (`repair_nulls_at`), crates/lumos/src/calibration/defect_map/mod.rs:449-456 (`correct`), crates/lumos/src/calibration/cosmic_ray/cosmic_ray_detector.rs:147-153, crates/lumos/src/image/cfa/cfa_image.rs:326-330 (`green_proxy`), crates/lumos/src/image/flags/pixel_flags.rs, crates/lumos/src/image/flags/flag_counts.rs, crates/lumos/src/image/flags/quality_flags.rs:11-14
  - **Defect:** all three writers store a median and then only OR flags. Misled readers: `KeptOut` (cosmic_ray/kept_out.rs:45-57, 83-114: the clip level is the median of the flagged samples, so repaired sky pulls it down), the demosaic's dilation (cfa_image.rs:241, an 11 x 11 patch of false `SATURATED` for each under RCD), `mark_saturated` (prepared_frame/mod.rs:397), star photometry's `UNMEASURED` mask, `leave_out_doubtful`. No existing test asserts `SATURATED` on a repaired pixel (searched calibration_masters, cosmic_ray, image/cfa and combine tests).
  - **Who meets it:** any person who calibrates lights with a defect map whose hot photosites saturate in the light (long, uncooled or narrowband frames)
  - **Target:** fix the three writers, not the six readers.
    (Declared in the proposal.)
    `repair_nulls_at` calls `mark_repaired(QualityFlags::default(), &repaired)`; `NO_DATA | REPAIRED` stays as today. `DefectMap::correct` keeps `add_flags_at(DEFECT, ..)` for both lists, then `mark_repaired(QualityFlags::default(), &repaired)`; the method is idempotent, as a pixel may be in both lists. An unrepairable defect keeps its value and so its `SATURATED`. The cosmic-ray pass gathers the indices of `found` with `for_each_set` and calls `mark_repaired(COSMIC_RAY, &idxs)`. `green_proxy` passes on no green bound at a `REPAIRED` pixel. `add_flags_where` stays (drizzle_run.rs:338 uses it). `kept_out.rs` needs no change. No production code sets `REPAIRED` by any other method. Accepted: a defect repaired inside a clipped core is made of clipped neighbours and still loses the bit; it is `RESAMPLE_EXCLUDED` anyway, and on a mosaic its neighbours' spread covers it.
    Refused: the raw fact kept on the mosaic with a reader-side `bounds()`, as six readers must then remember it and each new one can forget.
    Tests: `repair_at` on bytes `[SATURATED|DEFECT, FLAT_FLOOR, 0, NO_DATA]`, all four indices, cause default gives `[DEFECT|REPAIRED, REPAIRED, REPAIRED, NO_DATA|REPAIRED]`, counts equal to `FlagCounts::of` of those bytes, and the same again on a second call. Extend `demosaic_spreads_flags_by_their_reach` (image/cfa/tests.rs, 48 x 48 RGGB): `SATURATED` at (5, 5) and `FLAT_FLOOR` at (30, 5), both then `mark_repaired(DEFECT)`: `SATURATED` stays 121, `FLAT_FLOOR` 0, `DEFECT` 3, `REPAIRED` 5. Extend `a_clipped_star_and_its_bleed_are_kept_and_a_saturated_hit_is_not` (cosmic_ray/tests/mod.rs): 200 sky pixels flagged `SATURATED`, then `mark_repaired(DEFECT)`: the hit at (44, 30) is still found, the 75 core pixels kept, and `KeptOut::of(..).never_flagged` is as without them. `DefectMap::correct`: a hot photosite saturated in the light ends exactly `DEFECT|REPAIRED`; one with every neighbour masked ends `SATURATED|DEFECT`.

- [ ] **LSA1: A clipped star's centre is taken over the demosaic-spread SATURATED mask, which joins a neighbour or unclipped wing to the plateau and moves the centre by tenths of a pixel.** *bug, wrong result*
  - **Where:** crates/lumos/src/star_detection/centroid/clipped_centre.rs:46-88 (`measure`), crates/lumos/src/star_detection/star_detector/stages/prepared_frame/mod.rs:397-414 (`mark_saturated`) and :100, crates/lumos/src/image/cfa/demosaic/mod.rs:109-124 (`bound_reach`), crates/lumos/src/image/metadata/image_provenance.rs
  - **Defect:** `measure` gives each masked pixel weight 1 and takes the masked mean as the clip level; the mask is spread by 5 (RCD), 6 or 8 (Markesteijn). A simulation gives rms per axis 0.105-0.317 px (max 0.72) with the spread mask, 0.012-0.086 (max 0.21) with it undone; with a companion of 0.3 x clip at 9 px, FWHM 3, 0.537 rms falls to 0.017. The stated `ClippedCentre::SIGMA` is 0.05.
  - **Who meets it:** any person who registers color-camera lights with clipped bright stars; mono frames are unaffected
  - **Target:** (Declared in the proposal.)
    `Demosaic::bound_reach` becomes `self.provenance().bound_reach()`, so the numbers stand once. `erode_square`: a row pass ANDing word shifts, then a column pass ANDing the rows of the window, clipped to the frame; padding bits stay clear. The existing `dilate` is a disk, so its complement is not this. `mark_saturated` erodes only a mask filled from flags, not one from a level, and only when the reach is over 0. Its scratch is leased from the bitmask pool and returned before the threshold mask is leased; `PEAK_BITMASKS` (resources.rs:66) must stay 4, which `pool_working_set` holds. Star photometry keeps the spread mask: the flux there does move. A stack's flags are spread at least as far, so it is eroded too; a core flagged in patches may lose its mark, accepted.
    Tests: a square dilation by 5 of one bit, eroded by 5, is that bit, at the middle, at (0, 0) and at the last column of a width of 100. A clipped star of FWHM 4 sampled on RGGB and X-Trans, demosaiced, through `PreparedFrame::new`, over 5 x 5 phases: rms per axis at most `ClippedCentre::SIGMA`, alone and with a 0.3 x clip companion at 9 px. The simulation's worst case (FWHM 2.5) is 0.086, so re-measure `SIGMA` on demosaiced stars and state the FWHM range it holds for; the mono test `a_clipped_star_is_centred_on_its_plateau` stays.
  - **Needs:** LCA-1, LCA-2 (a repaired hot photosite would otherwise still seed a plateau)

- [ ] **LSA3: A star is marked saturated by a clipped pixel within its own measured half-width, so a wide blob beside a clipped star is marked and skips the roundness, eccentricity and FWHM cuts.** *bug, wrong result*
  - **Where:** crates/lumos/src/star_detection/centroid/mod.rs:276 and :288 (`core_radius`), crates/lumos/src/star_detection/centroid/measure_grid.rs, crates/lumos/src/star_detection/star_detector/stages/filter/mod.rs
  - **Defect:** the radius comes from the source's own fitted FWHM, so the wrong shape widens the search that then excuses the shape. The aperture, stamp and window already follow the expected FWHM.
  - **Who meets it:** any person whose frames hold a clipped star with a knot of nebula or halo beside it
  - **Target:** `MeasureGrid` gains `pub(super) core_radius: usize`, "the half-width of a star's core about its peak: half the expected FWHM, rounded up, at least 1", computed in `MeasureGrid::new`; `centroid/mod.rs` reads `any_in_square(region.peak, grid.core_radius)` and its `core_radius` function goes. Tests: `the_grid_follows_the_expected_fwhm` also asserts core radius 2 at FWHM 4, 1 at FWHM 1, 10 at FWHM 20. `a_saturated_pixel_in_the_core_flags_the_star` (centroid/tests/measurement.rs) stays, plus: expected FWHM 4, a star clipped out to x = 5 from its centre and a Gaussian knot of sigma 3, height 0.4, at x = 9: the knot is not saturated. Today it measures FWHM about 9.3, searches 5 px and is.
  - **Needs:** LSA1 (the spread mask alone would reach the knot on a mosaic)

- [ ] **LKA-1: The combine flags a pixel SATURATED for a bound its clip then rejects, and the drizzle, finding its stack flagged, keeps that hit.** *bug, wrong result*
  - **Where:** crates/lumos/src/combine/measured_set/chunk_gather.rs:73-79, :194-261; crates/lumos/src/combine/measured_set/chunk_reducer.rs (`reduce_row`, `screen_row`, `settle_row`, `write_gathered`); crates/lumos/src/combine/reducer/lane_reducer/mod.rs (`first`, `settle`, `reduce_lane`); crates/lumos/src/drizzle/outlier_mask.rs (`PixelTest::row`); crates/lumos/src/registration/resample/blot.rs (`BlotRows::flags`)
  - **Defect:** `write_gathered` runs on what was gathered, before the rejection is known to it, though `CombineOutput::flags` promises "`SATURATED` where a kept sample was". Nine clean at 0.1 and a clipped 1.0: the stack reads 0.1 but is flagged; `PixelTest::row` then returns `Kept` before comparing, and the drizzled cell reads (9 x 0.1 + 1)/10 = 0.19. The blot samples with Lanczos3, so a flagged stack pixel also shields every frame pixel within its 6 x 6 window.
  - **Who meets it:** any person who stacks frames where a cosmic ray, satellite or plane clips photosites in one frame; the pixel value goes wrong only when drizzling
  - **Target:** Step 1, the combine.
    (Declared in the proposal.)
    `cut_high` is filled for lanes where `self.marks_cuts || bounded[lane]`; `QualityRows::mark_cuts` still does nothing without trails. `takes_median` is true for `Combine::Median` and for a small-count fallback to the median. For a mean, the pixel holds a bound when some gathered sample carries `SATURATED` and its bit in `cut_high` is clear. For a median, let `least` be the smallest bounded sample and `below` the count of samples under it: the value was made of a bound exactly when `below <= count / 2`, as every position up to `count / 2` must then be free of one (this covers the two middle samples of an even count). `write_gathered` keeps coverage and `NO_DATA`; the `SATURATED` bit is ORed in where the value is written: in `reduce_row`, in `screen_row` for the settled lanes, and in `settle_row`. Channel 0 still starts the byte. The tallies of kept and left-out flagged samples are unchanged. A bound that no mark names as cut keeps the flag, the safe side.
    Step 2, the drizzle, with no threshold to set: `PixelTest` holds `stack_flags: Option<&PixelFlags>` and reads the stack pixel under the frame's pixel by the existing `nearest(stack.points(y)[x], self.stack_size)`, after the coverage return, for both flag tests. `BlotRows::flags` and its buffer go, the blot asks its resampler for no flags, and the flag assertions of blot.rs's tests go with them.
    Tests: a second sweep in `flagged_samples_are_left_out_while_enough_clean_ones_remain`, ten frames, clean 0.1 +/- 0.001, saturated samples at 1.0: `Combine::sigma_clip(3.0)` with one saturated is unflagged, one rejected high, value within 0.001 of 0.1; `Combine::Median` with one is unflagged, with 5 (the upper middle is a bound) and with 6 flagged. The first sweep, a plain mean, keeps `[T, T, T, T, F, F, F]`, 14 left out and 25 kept. `a_satellite_trail_in_one_frame_is_rejected` (drizzle/tests/combine.rs:130) also with its 48 trail pixels flagged `SATURATED`: 48 masked and every cell within 0.005 of the sky. Before step 2 lands (M7): a core clipped in 3 of 10 frames under 15 % seeing scatter: its drizzled flux moves by at most 0.1 %.

- [ ] **LSA2: The detection plane weighs channels by inverse variance alone, ignoring the photosites each color has, so a mosaic's faint stars lose about 5 % (Bayer) to 10 % (X-Trans) of SNR.** *bug, cost*
  - **Where:** crates/lumos/src/star_detection/star_detector/stages/prepared_frame/mod.rs:258 (`ChannelMix::of`), :355-391 (`inverse_variance_weights`)
  - **Defect:** `ChannelMix::noise_scale` already counts the variance over a star as `sum(w^2 sigma^2 / f)`, whose minimum at `sum(w) = 1` is `w ~ f / sigma^2`; the weights omit `f`. At equal sigma the variance ratio is 1.111 for Bayer and 1.2 for X-Trans (SNR 5.4 % and 9.5 %). Stars limited by their own photons lose at unequal sigma: 0.01-6 % of variance in the cases computed, up to 25 % at sigmas (2, 1, 2).
  - **Who meets it:** any person who detects on demosaiced color frames, for the faintest stars
  - **Target:** `fn inverse_variance_weights(sigmas: [Option<f32>; 3], shares: [f32; 3]) -> [f32; 3]`, each weight `shares[c] * (least / sigma_c)^2` over their sum; where the present code splits equally (channels of sigma 0, or none informative) it splits by share. Tests: equal sigma, shares [0.25, 0.5, 0.25] give [0.25, 0.5, 0.25], gain factor 1.0 (now 0.9), correlation 1.0 (now 1.0541); sigmas (0.02, 0.01, 0.02) give [0.1, 0.8, 0.1], gain factor 1/1.36 = 0.735294, noise 0.0126491; shares [1, 1, 1] give today's weights. Update `detection_weights_are_inverse_variances` and `the_mix_scales_the_gain_and_the_correlation`. Land only if `cargo real-data` on the X-Trans set, against M3, shows no loss in stars kept, matched pairs and final-fit rms.

- [ ] **LSA4: The error of a star's local sky is counted as a mean's though the sky is a median, so a flux sigma reads 4-17 % low.** *bug, wrong result*
  - **Where:** crates/lumos/src/star_detection/centroid/star_noise.rs:~48-58 (`flux_variance`), crates/lumos/src/math/statistics/median_variance.rs:51-58, crates/lumos/src/star_detection/centroid/stamp_bg.rs:54-66
  - **Defect:** `sky_error = n / samples` is the variance of a mean; the sky is a clipped median, whose variance is larger by `median_variance_factor(n)`, 1.45-1.57. The sigma ratio is 1.041 at FWHM 4 and 1.172 at FWHM 20.
  - **Who meets it:** any person who reads or filters by star SNR and flux sigma, most for wide stars
  - **Target:** use the crate's one table instead of a new pi/2. `median_variance_factor(n)` returns `FRAC_PI_2`, its limit, past `MAX_SAMPLES`, and panics on 0 alone; its doc states the step there (under 4.5 % at n = 34, falling as 1/n). `sky_error = samples.map_or(0.0, |s| median_variance_factor(s) * n / s as f64)`, and the doc's formula becomes `F/G + n sigma_B^2 (1 + f(n_B) n / n_B)`. The clip's own small loss stays uncounted and is said so. Tests: `snr(2.0, 4.0, Some(16))` at sky sigma 0.02 and 1000 electrons a unit = 2 / sqrt(0.0016 (1 + 0.25 x 1.446003651) + 0.002) = 30.940328 (now 31.62); `a_flux_is_the_light_in_its_aperture`: the annulus holds 904 px, not the 1160 its comment states, so the sky factor is 1 + (pi/2) x 49 pi / 904 = 1.267484 (now 1.170285), asserted to a relative tolerance in place of the two inequalities; the factor at 33 is pi/2.

- [ ] **LSA5: When the reweighted fit fails, the first fit is returned beside the second fit's weights, so its position sigma is computed from weights it was not fitted with.** *bug, wrong result*
  - **Where:** crates/lumos/src/star_detection/centroid/stamp.rs:262-276 (`fit_at_order`)
  - **Defect:** `self.weights` is overwritten before the second fit, and `unwrap_or(first)` does not put it back; the covariance step reads `self.weights`.
  - **Who meets it:** a star of a frame of known gain whose second fit does not converge; how often is not measured
  - **Target:**
    ```rust
    let first = model.fit(self.data(grid), initial)?;
    if self.weights.is_none() {
        return Some(first);
    }
    let from_model = self.variances(model, grid, &first.params).iter().map(|variance| 1.0 / variance).collect();
    let observed = self.weights.replace(from_model);
    let second = model.fit(self.data(grid), first.params);
    if second.is_none() {
        self.weights = observed;
    }
    Some(second.unwrap_or(first))
    ```
    Test: a stub `LmModel` whose `fit` returns `None` on its second call: the parameters are the first's and the weights equal those before the call.

- [ ] **LSB1: Local-maxima deblending drops a component's own peak when a brighter pixel outside the component touches it.** *bug, wrong result*
  - **Where:** crates/lumos/src/star_detection/deblend/local_maxima/mod.rs:85-95 (`maxima`) and `is_local_maximum`
  - **Defect:** `Candidates::detect` removes no-data pixels from the mask while the plane keeps their values, and `is_local_maximum` reads the plane with no regard to labels.
  - **Who meets it:** any person who picks local-maxima deblending on a frame with masked (no data) pixels beside a star
  - **Target:** the filter becomes `p.value >= min_peak_value && (p.pos() == component.peak().pos() || is_local_maximum(p, residual))`; the docs say a neighbour outside the component counts, but never against the component's own peak. Test: plane 0.2 over x 2..22, y 9..14; (6, 11) = 1.0 outside the component, (7, 11) = 0.9, (16, 11) = 0.6: `maxima(&component, 3, 0.3)` is [(7, 11), (16, 11)] (today [(16, 11)]) and the component splits into 2 regions.

- [ ] **LSB2: Tile sampling steps in phase with the rows, so a large tile reads a few columns only and can take a star's disk for sky.** *bug, wrong result*
  - **Where:** crates/lumos/src/bg_mesh/tile_stats/mod.rs:242-248 (`sample_ordinal`)
  - **Defect:** columns read by tile side, old to new: 64: 32 to 64; 256: 8 to 256; 1024: 2 to 896. The share of samples inside a centred disk of true share 0.283: 0.600 at 1024 and 0.000 at 2048 today, 0.283 and 0.289 with the target. The replacement was checked for 1..3000 candidates and several large counts: in range, strictly rising, point symmetric, no violation.
  - **Who meets it:** any person who sets a tile size of 128 px or more on the background-extraction node, or in a config
  - **Target:**
    ```rust
    /// The `k`-th of `count` samples of `candidates` pixels: one in each equal stretch, at a place
    /// that runs through the golden-ratio sequence, so no column repeats row after row; the second
    /// half mirrors the first.
    const fn sample_ordinal(k: usize, count: usize, candidates: usize) -> usize {
        if 2 * k + 1 == count {
            return (candidates - 1) / 2;
        }
        if 2 * k >= count {
            return candidates - 1 - sample_ordinal(count - 1 - k, count, candidates);
        }
        let start = k * candidates / count;
        let end = (k + 1) * candidates / count;
        // 2^32 / phi.
        let fraction = (k as u64 * 2_654_435_769) & 0xffff_ffff;
        start + ((fraction * (end - start) as u64) >> 32) as usize
    }
    ```
    Tests: `sample_ordinals_are_even_and_point_symmetric` (tile_stats/tests.rs:37) takes new hand rows and the gap bound `1..=2 * ceil(n / m)`; a 1024 px tile reads over 500 columns; a 1024 px tile holding a centred disk of radius 307 at 1 on a sky of 0 with a fine checkerboard reads the sky's level. Snapshots move within the noise.

- [ ] **LSB4: A very large deblending separation overflows and scans the whole frame for each peak.** *bug, crash*
  - **Where:** crates/lumos/src/star_detection/deblend/local_maxima/mod.rs:100-117
  - **Defect:** `pos + reach + 1` and `min_separation * min_separation` are unchecked and clipped to the frame, not to the component.
  - **Who meets it:** library API only, for separations no person would choose
  - **Target:** clip the window to `component.bbox()`, with `saturating_add` on its far side and `saturating_mul` for the squared separation. Test: a row of separation 200 and one of `usize::MAX` in `fast_paths_match_the_definitions` (61 x 43 field): one peak, the brightest.

- [ ] **LSA6: `FwhmConfig` accepts a `min_stars` above the 1000 stars an estimate ever measures, so the estimate can never succeed.** *api, wrong behavior*
  - **Where:** crates/lumos/src/star_detection/star_detection_config/fwhm_config.rs:80-81, crates/lumos/src/star_detection/star_detector/stages/fwhm/mod.rs:29 and :79
  - **Defect:** regions are truncated to `MEASURED_REGIONS_MAX` = 1000; the config checks only the lower bound.
  - **Who meets it:** library API only
  - **Target:** move `MEASURED_REGIONS_MAX` to fwhm_config.rs as `pub(crate)`, and check `(5..=MEASURED_REGIONS_MAX).contains(&self.min_stars)` through the existing `must_be_against_count("at least 5 and at most the stars an estimate measures", MEASURED_REGIONS_MAX, ..)`. Test: 5 and 1000 pass; 4 and 1001 fail naming "fwhm min_stars".

- [ ] **LSB3: Labeling keeps a union-find made for concurrent unions, though its parallel strips never share a label.** *structure*
  - **Where:** crates/lumos/src/star_detection/labeling/union_find.rs, crates/lumos/src/star_detection/labeling/labeler.rs, crates/lumos/src/bit_buffer2/mod.rs (`count_runs`), crates/lumos/src/star_detection/resources.rs:68-72
  - **Defect:** each strip starts with no previous runs, so its unions stay among its own labels; joining the strips is serial.
  - **Who meets it:** whoever changes the labeler
  - **Target:** (Declared in the proposal.)
    Each `Strip` owns a `UnionFind`; the labeler appends them in order, joins the runs that touch across strips by `first_label + run.label`, and numbers once. `BitBuffer2::count_runs` with its tests, the mapping vector and the hand-written `Debug` go; the memory comment and `LABEL_RUNS_PLANES` are restated (a run no longer pays the mapping's 4 bytes). Numbers do not change, as the least label is the component's first run in raster order. Tests: the existing labeling tests, and `number` on six labels with 4-1, 5-4 and 2-0 joined gives [1, 2, 1, 3, 2, 2] and 3. Gate: `cargo bench-all 'detection/labeling/frame'` no slower than 4 %.

- [ ] **LSB5: `MeshWorkspace` splits one measurement into steps that a caller must order.** *structure*
  - **Where:** crates/lumos/src/bg_mesh/mesh_workspace/mod.rs:49-99
  - **Defect:** grid and median scratch are sized in one place and relied on in others.
  - **Who meets it:** whoever changes the background mesh
  - **Target:** one `measure` that drops the grid and the median scratch when the frame size or tile size differs, takes the grid by `get_or_insert_with(|| BgMesh::new_uninit(size, tile_size))`, fills its tile stats, applies the median filter through a scratch taken the same way only under `MedianFilter::Apply`, and returns the grid. No behavior change: the existing workspace tests hold it.

- [ ] **LSB6: The threshold mask has a second path, over whole noise planes, that only tests use.** *structure*
  - **Where:** crates/lumos/src/star_detection/threshold_mask/threshold_params.rs and its tests
  - **Defect:** `NoiseRows`, `fill_mask_from`, `PlaneRows` and `fill_mask_plane` have one production implementation between them.
  - **Who meets it:** whoever changes the threshold
  - **Target:** the row loop moves into `fill_mask`, reading `noise.reader()`; those four go. A test helper runs the kernel on each row: `ProcessWords { pixels, noise: noise.row(y), threshold, words: mask.row_words_mut(y) }.dispatch()`. Existing assertions stay.

- [ ] **LSA7: An RGB light's noise is measured at admission and again by the detector.** *perf, cost*
  - **Where:** crates/lumos/src/pipeline/light_worker.rs (`admit_measured`, then `detect`), crates/lumos/src/star_detection/star_detector
  - **Defect:** both run the same multiresolution estimator on each channel. No timing of it is in docs/PERF.md or docs/research, so the gain is unknown.
  - **Who meets it:** any person who stacks RGB FITS or TIFF lights; mosaics do not measure twice
  - **Target:** by M4. Above about 10 % of a detection, add `pub(crate) fn detect_measured(&mut self, image: &LinearImage, noise: Option<&FrameStats>) -> DetectionResult`, with `detect` calling it with `None`; `ChannelMix::of` takes the sigmas from `noise` when given and still finds each channel's least and greatest sample, as a constant channel must read `None` where a noiseless one reads 0. Test: `detect_measured` with the frame's own stats equals `detect`, a constant channel included. Below 10 %, drop it.
  - **Needs:** LSA2 first, if both land (they change the same function)

- [ ] **LSA8: `detection_plane` and `final_plane` each build the same `PlaneSpec`.** *dup*
  - **Where:** crates/lumos/src/star_detection/star_detector/stages/prepared_frame/mod.rs:148-192
  - **Defect:** the two bodies differ only in where the source mask comes from.
  - **Who meets it:** latent: no caller sees a difference today
  - **Target:** a private `fn plane(&self, fwhm: Option<f32>, sources: Option<&BitBuffer2>, config: &StarDetectionConfig, resources: &mut DetectionResources) -> DetectionPlane` holds the spec; `detection_plane` passes `self.sources.as_deref()`, and `final_plane` takes `self.sources` and passes that. No new test.

- [ ] **LSA9: Four tests of `metric_curves.rs` assert loose trends that exact tests elsewhere already hold.** *test*
  - **Where:** crates/lumos/src/star_detection/tests/metric_curves.rs
  - **Defect:** the exact ones exist: `the_position_sigma_matches_the_scatter` (centroid/tests/subpixel_recovery.rs:86) and `rejection_bounds_and_precedence` (stages/filter/tests.rs:502).
  - **Who meets it:** whoever runs the suite
  - **Target:** delete `astrometric_rms_is_subpixel_on_bright_stars`, `completeness_falls_for_fainter_sources`, `completeness_falls_with_crowding` and `min_snr_knob_gates_faint_detections`, with the helpers and imports only they use. Keep the bright-field and pure-noise tests; the noise one asserts the total over its 4 seeds is under 2, not a mean under 0.5. Rewrite the module doc to those two.

## Batch 15: Files of images

Files: `fits-well`; `lens`: `astro/config`, `astro/nodes`; `libraw`: `defines.rs`, `libraw.rs`, `shim`; `lumos`: `calibration/bundle`, `drizzle`, `frame/frame_stats`, `image`, `image_ops/stretch`, `io`, `lib.rs`, `stack_product/fits`, `star_detection/star_detector`.

LIO1, LIM1, LIO4, LIO10 and LIO11 share one raise of each format version.

- [ ] **LIO1: A lumos FITS another program saved again is read by its stale lumos record: with a checksum at a wrong scale, without one not at all.** *bug, wrong result*
  - **Where:** crates/lumos/src/io/fits/metadata/domain_keywords.rs:36-137; crates/lumos/src/io/fits/decode/plan.rs:214-233; crates/lumos/src/io/fits/decode/selected_fits.rs:71-101,107-177,240-290; crates/lumos/src/io/fits/decode/pixels/mod.rs:88-141; crates/lumos/src/io/fits/cfa/mod.rs and crates/lumos/src/io/fits/linear.rs:24 (format versions); crates/lumos/src/io/fits/error.rs (`RecordedScale`)
  - **Defect:** Siril resets a float image's scaling on read and writes `BSCALE = 1` (`crates/lumos/.tmp/refs/siril/src/io/fits_keywords.c:81,271`), keeps every card it does not know (861, 1148-1160) and drops CHECKSUM/DATASUM. Siril writes checksums by a per-save option (`core/command.c:393-396`, save dialog), not by the `use_checksum` preference, which only verifies on read. `lumos_written` forces `RequireValid` over the caller's policy, preview included. The lumos decisions in `AGENTS.md` say nothing on checksums, and no test pins a lumos file with *absent* checksums as refused; the tests that pin `ChecksumRequired` corrupt a present one (`io/fits/cfa/tests.rs:413-422,550-562`), and stay true.
  - **Who meets it:** any person who opens a lumos master or stack in Siril or Astropy, saves it, and gives it back to lumos
  - **Target:** One card states the scale the record is of, one reader makes one value of it, and the record holds only while the file still agrees.
    (Declared in the proposal.)
    `write` sets `LUMSCALE` with `LUMSORIG`. The four `read_*` functions become private parts of `read`.
    Rule: the record is void unless (1) `CHECKSUM` and `DATASUM` are both present, as lumos always writes both, and (2) `BZERO` is 0 and `BSCALE` equals `LUMSCALE` (or 1 when no scale is recorded), with `LUMSCALE` finite and above 0. Exact `f64` equality is right: fits-well writes the shortest text that reads back the same.
    `SelectedFits` holds `record: Option<DomainRecord>` in place of `lumos_written`, set in `of` when the HDU is of a lumos format; `plan` and `pixels` take it and read no such keyword themselves.
    - Record held: `FitsChecksumPolicy::RequireValid`; divisor and scale from the record, `MaximumRule::Any`; with no recorded scale, divisor 1, scale 1, `Assumed`, no unit.
    - Record void: the third-party path whole. The caller's `checksum`, `float_scale` and `pedestal` apply, no `LUMQSIG` or `LUMSATF` is taken, and `LUMFLAGS` and `LUMGAIN` are not located, as they describe samples another program wrote. The calibration keywords (`LUMCAL*`, `LUMDK*`, `LUMCFAIN`) are still read, so nothing is calibrated twice.
    - `SelectedFits::lumos_cfa` (bundle) and `SelectedFits::primary` (stack product) demand lumos's own file: void is `FitsRefusal::Rewritten { hdu: usize }`, "HDU {hdu} was written by lumos and rewritten by another program". `FitsRefusal::RecordedScale` is deleted.
    Tests, on a master of scale 65535 with a sample 512/65535, through `internals::fits::rewritten_fits`:
    - `BSCALE` set to 1, checksums rewritten: domain `{1.0, Assumed, Unknown}`, `quantization_sigma() == None`, `saturation_flagged() == false`, no flags from the extension; calibrating a `{65535, Declared}` light is `SampleDomainMismatch`.
    - The same with both checksum cards removed loads under the default `VerifyIfPresent`, through `linear`, `cfa` and `preview`.
    - `BSCALE` unchanged and the checksum cards removed: also void.
    - Untouched: `{65535, Declared}`. One sample byte flipped: still `ChecksumRequired`.
    - The same edit on a stack product and on a bundle's master is refused.
  - **Saved format:** `LUMSCALE` card added; `CFA_FITS_FORMAT` 5 to 6, `LINEAR_FITS_FORMAT` 1 to 2, `PRODUCT_VERSION` 10 to 11, bundle `VERSION` 7 to 8. Cached masters are rebuilt. LIM1, LIO4 and LIO10 share this one bump.
  - **Needs:** LIM1

- [ ] **LIM1: An operation that rescales the samples keeps their domain, so the written FITS and the noise model state wrong ADU and electrons.** *bug, wrong result*
  - **Where:** crates/lumos/src/image/metadata/derived_facts.rs:144-153,188; crates/lumos/src/image/linear_image.rs:138-232; crates/lumos/src/io/fits/metadata/mod.rs:307; crates/lumos/src/image_ops/stretch/mod.rs:250,596,617; image_ops/hdr/mod.rs:68; image_ops/local_contrast/mod.rs:51; image_ops/color_calibration/color_balance.rs:49, scnr.rs:135,138, neutralize_bg.rs:40; image_ops/extract_bg/mod.rs:107; image_ops/denoise/mod.rs:117; image_ops/ml/remove_stars.rs:76; image_ops/ml/backend/mod.rs:304,314; crates/lumos/src/io/load_ctx.rs:101; io/raster.rs:98; combine/stored_set/mod.rs:289; registration/resample/mod.rs:260; stack_product/mod.rs:189
  - **Defect:** `after_edit` clears the two noise facts and leaves `domain`. Every edit site was read. The `stars` layer of `remove_stars.rs:76` is an unscreen, `(x - s)/(1 - s)`, a different factor at each pixel, so it is `Rescales`. `channel_mut` has no caller outside the crate (searched `crates/lumos`, `lens`, `darkroom`: src, examples, benches, tests), so it need not be public.
  - **Who meets it:** a stretched, balanced or local-contrast image wired into the stack node's `Align To`, whose stars are then measured with the wrong electrons; any library caller who writes such an image as FITS
  - **Target:** (Declared in the proposal.)
    All three drop `quantization_sigma` and `mosaic_noise`. `Shifts` also sets the domain's pedestal to `Unknown`; `Rescales` sets `domain = None`.
    In `linear_image.rs` each of `channel_mut` (now `pub(crate)`), `samples_mut`, `planes_mut`, `planes_mut_with_flags`, `rgb_planes_mut`, `rgb_blocks_mut` and `map_rgb` takes an `Edit`; `remap_intensity` always passes `Rescales`.
    - `Rescales`: stretch (all three sites), hdr, local contrast, color balance, SCNR, `ExtractBg` in `Divide`, the `stars` layer of `remove_stars`.
    - `Shifts`: `ExtractBg` in `Subtract`, `NeutralizeBg`.
    - `KeepsScale`: denoise, the ML backend's writes, the preview clamp, the raster null fill, the combine's output, the warp's planes, `StackProduct::fill_where`.
    `metadata::write_image` writes `EGAIN` only beside a domain. A file of no domain has `BSCALE` 1 and no `BUNIT`, `LUMSORIG` or `LUMSCALE`, and reads back by LIO1's record as `{1.0, Assumed}`.
    `unflagged_saturation` stays: with nothing flagged, 0.95 leaves at worst a bright star out of the fit. Its doc says it is a guess for an edited image.
    Tests: `every_op_drops_the_noise_of_the_samples_it_changed` (`image_ops/tests.rs:25`) starts from `{ scale: 65535, Declared, Removed, unit: "ADU" }` and `egain = 2`, where `electrons_per_unit() == Some(131070.0)`. After each `Rescales` op: `domain() == None`, `electrons_per_unit() == None`. After denoise: both unchanged. After subtract and neutralize: scale 65535, pedestal `Unknown`. A stretched image with a sample 0.25 writes no `LUMSORIG` and no `EGAIN` and reads back 0.25. `each_transition_moves_only_the_noise_facts_its_rule_names` takes the three kinds.
  - **Saved format:** an edited image writes no domain cards and no `EGAIN`; the versions move with LIO1
  - **Needs:** LIO1

- [ ] **LIO4: A frame demosaiced by lumos, written and read back, no longer says it was demosaiced, nor what its mosaic's noise was.** *bug, wrong result*
  - **Where:** crates/lumos/src/io/fits/linear.rs:29; crates/lumos/src/io/fits/decode/pixels/mod.rs:141; read by crates/lumos/src/frame/frame_stats/mod.rs:70 and crates/lumos/src/star_detection/star_detector/stages/prepared_frame/mod.rs:65
  - **Defect:** `write_fits` promises that `LoadCtx::linear` "reads it back" (`image/linear_image.rs:71-75`). The loss changes two results: the noise is measured on the interpolated pixels, which reads low, and star detection drops its 3x3 median. A stack product loses its demosaic record the same way, so one image is detected with the median in memory and without it from its file. The size of the effect on a stack is not measured. It does not decide the target: the record is lost whatever its effect.
  - **Who meets it:** library API only: `demosaic`, `write_fits`, then a stack of the files. The app writes no such frame
  - **Target:** a new keyword module beside `dark_comparison_keywords`, written by `linear::hdu` and read only where LIO1's record holds, as the noise is in the samples' own unit:
    (Declared in the proposal.)
    `LUMDEMOS` is `RCD`, `MARKES1`, `MARKES3`, `LIBRAW` or `CFADRIZ`, absent for `DemosaicProvenance::None`. The noise is `LUMMNV1..3` (variance), `LUMMNR1..3` (read share), `LUMMNS1..3` (sky), `LUMMNP1..3` (photosite share) and, where known, `LUMMNQ` (quantization sigma): all twelve or none. A missing one of the twelve, a non-finite value, a negative variance or a share outside `0..=1` is `FitsRefusal::KeywordOutOfRange`, as `LUMQSIG` is.
    Test: a demosaiced 8x8 RGGB frame round-trips with equal `mosaic_noise()` and `is_demosaiced() == true`; with `LUMMNS2` removed and the checksums rewritten it is refused.
  - **Saved format:** the cards above, in `LINIMAGE` files and stack products; versions as LIO1
  - **Needs:** LIO1

- [ ] **LIO10: `LUMROLE` states what `EXTNAME` already states.** *dup*
  - **Where:** crates/lumos/src/io/fits/cfa/mod.rs:81-82; crates/lumos/src/calibration/bundle/mod.rs:228; crates/lumos/src/calibration/bundle/error.rs (`MasterRecord`)
  - **Defect:** both cards take the same string in adjacent lines; the bundle finds an HDU by `EXTNAME` and then refuses it unless `LUMROLE` agrees.
  - **Who meets it:** whoever reads or writes a calibration bundle
  - **Target:** drop the card and its half of the check; `MasterRecord` stays for `LUMPREP`, reworded "the {role} master of the bundle states another prepared state". The fixture edit of `LUMROLE` in the bundle tests goes; the one of `LUMPREP` stays.
  - **Saved format:** `LUMROLE` gone from bundles; bundle `VERSION` 8, shared with LIO1
  - **Needs:** land with LIO1 for one version bump

- [ ] **LIO11: `flags_extension::plane` only wraps `Buffer2::new`.** *structure*
  - **Where:** crates/lumos/src/io/fits/flags_extension.rs (`plane`); crates/lumos/src/io/fits/decode/selected_fits.rs:272
  - **Defect:** the body is `Buffer2::new(size, bytes)`; the other callers are its own file's tests.
  - **Who meets it:** readers of the decode
  - **Target:** `Buffer2::new(size, bytes)` at the caller and in the tests, the function deleted.
  - **Needs:** LIO1

- [ ] **LIO2: Header text the FITS reader accepts makes the stack made from it impossible to save.** *bug, data loss*
  - **Where:** crates/lumos/src/io/fits/metadata/mod.rs:518; crates/lumos/src/io/raw/unpacked_raw.rs:383
  - **Defect:** fits-well's `parse_string` keeps any ASCII byte (`fits-well/src/header_model/card/mod.rs:420`) and `validate_ascii` writes only 0x20..=0x7e (523). A non-ASCII byte in a value is a malformed record (same file, 58-105), so only control bytes pass through FITS. For RAW, `crates/libraw/src/image_data.rs:34` turns a bad byte into U+FFFD, which cannot be written either. `BUNIT` already goes through `read_text`.
  - **Who meets it:** any person whose capture program pads or mis-encodes `OBJECT`, `FILTER` or the like with a NUL, a TAB or a control byte: the run finishes and its save fails
  - **Target:** hold the text to what a header can state where it enters `ObservationHeader`, in a file both decoders reach:
    (Declared in the proposal.)
    `read_text` returns `Ok(header.get_text(key)?.and_then(header_text))`, and `instrument` uses it for its make and its model in place of its own trim closure. The trim and empty filter after `read_text` in `decode/pixels/mod.rs:95-97` go.
    Tests: raw card bytes `OBJECT  = 'M31\0\0\0'` load as `Some("M31")`, `'M\t31'` as `Some("M?31")`, `'\0'` as `None`; `cfa::write` of each succeeds and reads back the same. `instrument("Canon\u{FFFD}", "R5") == Some("Canon? R5")`.

- [ ] **LIO3: `OBJCTRA` and `OBJCTDEC` accept `nan`, `inf` and parts out of range.** *bug, data loss*
  - **Where:** crates/lumos/src/io/fits/metadata/mod.rs:501-516
  - **Defect:** `f64::from_str` reads `nan` and `inf`, and only the count of parts is checked; every numeric keyword goes through `read_real_where`. A non-finite `RA` is refused by the header writer.
  - **Who meets it:** a mount driver that writes `nan nan nan`: the stack cannot be saved. Minutes past 59 give a wrong pointing
  - **Target:** `parse_sexagesimal` returns `None` unless the first part is finite and the other two lie in `0.0..60.0`, so the caller falls to the next alias. `invalid_sexagesimal_values_are_rejected` gains `"nan nan nan"`, `"inf 0 0"`, `"05 -35 17"`, `"05 60 00"`, `"05 00 60"`; `"05 59 59.9"` stays accepted, as 5 + 59/60 + 59.9/3600.

- [ ] **LIO7: A card with a blank value field fails the load.** *bug, wrong behavior*
  - **Where:** fits-well/src/header_model/mod.rs:197-219 (`typed_optional`), docs of the five `get_*` at 156-195
  - **Defect:** a blank value is `Value::Undefined` (`fits-well/src/header_model/value.rs:191`), every conversion gives `None` for it, and `typed_optional` turns that into `ValueTypeMismatch`. No test pins an undefined value as a type error in the getters. The lumos test that pins a wrong type uses `ROWORDER = 1`, not a blank. FITS 4.0 section 4.1.2.3 calls such a value undefined; cfitsio gives it a status of its own (`VALUE_UNDEFINED`), Astropy an `Undefined` object, neither a wrong type.
  - **Who meets it:** a person whose files hold a card such as `BUNIT   =` with nothing after it; how common that is was not found
  - **Target:** the rule belongs to the header reader, not to each lumos keyword. In `typed_optional`, `None | Some(Value::Undefined) => return Ok(None)`; the getters' docs read "absence, or a value left undefined, is `None`; a wrong type an error". `require_*` then answers `MissingKeyword` for such a card. A caller that must tell the two apart reads `Header::value`. A bullet in `fits-well/docs/design.md` states it. No signature changes.
    Tests: in fits-well, a header of `BUNIT   =` gives `get_text == Ok(None)`, the same for `get_real`, `get_integer` and `get_logical`, and `require_text` is `MissingKeyword`; `ROWORDER = 1` through `get_text` stays `ValueTypeMismatch`. In lumos, a one-pixel float file with blank `BUNIT`, `ROWORDER` and `DATAMAX` loads with no unit, `TopDown` and an `Assumed` scale.

- [ ] **LIO5: A TIFF preview keeps the NaN and infinity that every other float load fills and flags.** *bug, wrong result*
  - **Where:** crates/lumos/src/io/raster.rs:97-103 (`linear`), 118 on (`preview`)
  - **Defect:** `linear` counts and resolves the nulls, `preview` builds the image from `without_alpha` and sets no flags. The node calls `ctx.preview` (`crates/lens/src/astro/nodes/io.rs:57`). The FITS preview resolves them in its decode.
  - **Who meets it:** any person who opens a float TIFF with NaN borders in Load Astro Image and runs an image operation on it
  - **Target:** `fn resolve_nulls(image: &mut LinearImage, ctx: &LoadCtx) -> Result<(), RasterLoadError>`, private to `raster.rs`, holds the count, the resolve and the `set_flags`; `linear` calls it, and `preview` calls it when `decoded.desc().color_format().sample_type.is_float()`, read before the planes are made. Test: a 2x2 mono float TIFF `[1, NaN, 3, inf]` previews with finite samples and `NO_DATA` at 1 and 3 alone, equal to `linear`'s samples and flags; under `NullPolicy::Reject` both are refused with the same `NullSamples`.

- [ ] **LIO6: A float FITS in ADU with no `DATAMAX` cannot be opened in the editor, and the error names a Rust type.** *api, wrong behavior*
  - **Where:** crates/lumos/src/io/fits/error.rs:368-377 (`UndeclaredFloatScale`, `DividedTwice`), also `CubeNeedsRgb` and `LooksMosaic`; crates/lens/src/astro/config/sensor.rs:31-36; crates/lens/src/astro/nodes/io.rs:54-58; crates/lens/src/astro/nodes/calibration/mod.rs:185; crates/lens/src/astro/nodes/stacking.rs:314,409
  - **Defect:** `float_scale` is set nowhere in `crates/lens` or `crates/darkroom` (grep). Refusing to guess is a stated decision for loads that combine frames (`plan.rs`, doc of `sample_scale`).
  - **Who meets it:** any person whose float FITS holds 0 to 65535 with no `DATAMAX`: Load Astro Image, Build Masters and Stack Lights refuse it, and nothing in the editor can answer
  - **Target:** The four messages state the fact and the remedy in words, no type names: "floating-point samples reach {maximum}, and the file does not state their full scale; set Full Scale (65535 for 16-bit data)". One optional `Full Scale` Float input (`FloatSpan::at_least(1.0)`, unset is `Auto`) on Load Astro Image, Build Masters and Stack Lights, each under the next free port id of its func; `SensorChoice::ingest` becomes one function that builds the `IngestConfig` from the sensor and the full scale and sets `float_scale = FitsFloatScale::FullScale(v)`. Test: a 2x1 float FITS `[0, 65535]` is refused with the input unset and reads `[0.0, 1.0]` at 65535.

- [ ] **LIO9: A stack product repeats the frame file's write sequence.** *dup*
  - **Where:** crates/lumos/src/io/fits/frame_file.rs:16; crates/lumos/src/stack_product/fits/mod.rs:93-94 and the writer calls after 130; callers crates/lumos/src/io/fits/linear.rs:61 and crates/lumos/src/io/fits/cfa/mod.rs
  - **Defect:** both encode flags and gain with the same arguments, open `FitsWriter::new(out).with_checksums()` and write primary, flags, gain.
  - **Who meets it:** whoever changes the checksum policy or the extension order in one of the two places
  - **Target:** `pub(crate) fn write<W: Write + Seek>(primary: &PlaneHdu<FloatPlanes<'_>>, frame: &Frame<impl Samples>, out: W) -> Result<FitsWriter<W>, WriteError>` returns the writer after the gain; the product appends its mask and maps to it, and the two frame writers drop it. The product still encodes its mask and maps before the call, so an encode error writes nothing. The round-trip tests cover it.

- [ ] **LRS2: A lossless-JPEG RAW (DNG, Sony, Canon) with an unreadable tile decodes as success, the tiles left holding uninitialized heap memory.** *bug, wrong result*
  - **Where:** crates/libraw/defines.rs:4; crates/libraw/shim/internal.cpp; crates/libraw/src/shim/mod.rs; crates/libraw/src/libraw.rs:236-250
  - **Defect:** `if (!ljpeg_start(&jh, 0)) break;` in `lossless_dng_load_raw` (`LibRaw/src/decoders/dng.cpp`) and `sony_ljpeg_load_raw` (`decoders_libraw_dcrdefs.cpp`), `return` in `lossless_jpeg_load_raw` (`decoders_dcraw.cpp:549`): no throw, no data error, so `libraw_unpack` returns 0. The store is `malloc`ed unless `LIBRAW_CALLOC_RAWSTORE` is defined (`unpack.cpp:333,371,391`). `ljpeg_start` is protected, and declared only under `LIBRAW_LIBRARY_BUILD` (`LibRaw/libraw/libraw.h:352,514-516`).
  - **Who meets it:** a person with a damaged file, as a copy that stopped with its tail zeroed; rare, and quietly wrong when it happens
  - **Target:** (a) `DEFINES` gains `"LIBRAW_CALLOC_RAWSTORE"`, so no unwritten sample is ever uninitialized memory behind `raw_image`'s `&[u16]`.
    (b) After a successful `libraw_unpack`, `Libraw::unpack` asks one shim function and returns `LibrawError::CorruptData` on 0. One rule serves all three decoders: every tile header reads again.
    (Declared in the proposal.)
    It returns 1 unless `libraw_get_decoder_info` names `lossless_dng_load_raw()`, `sony_ljpeg_load_raw()` or `lossless_jpeg_load_raw()`. For the first two with `tile_length < INT_MAX` it visits `ceil(raw_width / tile_width) * ceil(raw_height / tile_length)` tiles, the offset of tile `i` being the 4-byte value at `data_offset + 4 * i` in the file's byte order; else the one stream at `data_offset`. At each it runs `ljpeg_start(&jh, 0)`, then `ljpeg_end(&jh)` whatever the answer; `info_only = 1` would miss a header with no Huffman table. The protected members are reached through member pointers named by a derived class (`struct Access : LibRaw { static constexpr auto start = &Access::ljpeg_start; ... }`), which needs no cast and no edit upstream. A C++ exception inside is caught and answers 0.
    Test: a synthetic two-tile lossless-JPEG DNG gives its samples; with the second tile's first two bytes zeroed it gives `CorruptData`.
    Measure (a) with `cargo real-data` on one uncompressed RAW before and after; a store that large should come as fresh zero pages. (b) alone covers the wrong result, but not the soundness of the slice, so (a) stays unless the cost is past a few percent.

- [ ] **LRS1: Every RAW file LibRaw delivers without a mosaic (linear DNG, sRAW, X3F) is refused by the pitch check, so the documented LibRaw fallback cannot be reached.** *bug, wrong behavior*
  - **Where:** crates/lumos/src/io/raw/unpacked_raw.rs:82-90 (check), 95 (`cfa_type`), 266-270 and 290-299 (the paths it masks)
  - **Defect:** LibRaw sets a pitch of `raw_width * 8` for four-component buffers and `* 6` for `color3_image` (`crates/libraw/LibRaw/src/decoders/unpack.cpp:380,405-419`), and the check demands `2 * raw_width` before the sensor is known. `cfa_peek` answers `NotACfaFrame` for the same file, `load_cfa` answers `RawPitch`. No test names `RawPitch`.
  - **Who meets it:** any person who opens a phone's or a converter's linear DNG, a Canon sRAW or a Sigma X3F in Load Astro Image
  - **Target:** the check moves to the one reader of the buffer it describes: in `UnpackedRaw::into_cfa_image`, after `cfa_type.ok_or(RawError::NotACfaFrame)?` and before `raw_image()`, whose slice length is taken from the pitch. `unpack` no longer reads the pitch.
    Test in `io/raw/tests.rs`: a writer for a minimal uncompressed DNG (`PhotometricInterpretation` LinearRaw 34892, `SamplesPerPixel` 3, 16 bit, `WhiteLevel` 65535, `BlackLevel` 0), 24x24 or larger, as LibRaw refuses a side under 22, constant channels (6553, 13107, 26214): `load_preview` gives three planes of value/65535, each within one code, 1/65535; `load_cfa` and `cfa_peek` both give `NotACfaFrame`.

- [ ] **LRS3: LibRaw's callbacks hold a raw pointer into a `Box` that is moved after the pointer is taken.** *bug, maintenance*
  - **Where:** crates/libraw/src/libraw.rs:31,70-85,246,313-319,325
  - **Defect:** `user_data` derives from `&raw const *hooks`, then `hooks` moves into `Self` and on through `open`'s `Result`; a move asserts the `Box` unique, which invalidates the pointer the callbacks use at 335 and 348.
  - **Who meets it:** latent: invalid under Stacked Borrows, no miscompile known
  - **Target:** `hooks: NonNull<Hooks>`, from `Box::into_raw` once `libraw_init` succeeded; `fn hooks(&self) -> &Hooks` is the one place that reads it; `Drop` closes the handle, then frees it with `Box::from_raw`. The SAFETY comments state that order. The tests of cancel and corrupt data cover it.

- [ ] **LIM2: The demosaic scans the whole flag plane on one thread for each light.** *perf, cost*
  - **Where:** crates/lumos/src/image/cfa/cfa_image.rs:221-245; crates/lumos/src/image/cfa/demosaic/bench.rs:16
  - **Defect:** `flags.bytes().iter().any(unrepaired)` stops early only when an unrepaired photosite exists; in the normal case it reads every byte serially between two parallel stages. The bench's mosaics carry no flags, so it skips the branch.
  - **Who meets it:** any stack of flagged mosaic lights, once a light; the share of the demosaic is not measured
  - **Target:** first the bench: a flagged case of `image/demosaic/frame/rcd` with 0.1 % of photosites `DEFECT | REPAIRED` and a few `SATURATED`, kept whatever it shows. Then `par::chunks(flags.bytes(), 1 << 16).any(|chunk| chunk.iter().any(|&byte| unrepaired(byte)))`. Keep the change if the flagged case drops by 5 % or more, else leave the scan. The existing tests of unrepaired nulls hold the result.

- [ ] **LIM3: `SourceProvenance::decoder` and `DecoderProvenance` have no caller.** *dead*
  - **Where:** crates/lumos/src/image/metadata/image_provenance.rs:30-45; crates/lumos/src/lib.rs:96
  - **Defect:** a grep for `DecoderProvenance` and `.decoder()` over lumos (src, tests, examples, benches), lens, darkroom and `docs/` matches the definition and the export alone. The enum restates `SourceProvenance` one to one.
  - **Who meets it:** nobody
  - **Target:** delete the method, the enum and the export.

- [ ] **LIM4: `CfaImage::green_proxy` is used by tests alone.** *dead*
  - **Where:** crates/lumos/src/image/cfa/cfa_image.rs:254-360; crates/lumos/src/image/metadata/image_provenance.rs:75-78; crates/lumos/src/image/metadata/derived_facts.rs:229; crates/lumos/src/drizzle/drizzle_config.rs:110-113; tests crates/lumos/src/image/cfa/tests.rs:581-655 and crates/lumos/src/drizzle/tests/cfa.rs:284-347
  - **Defect:** no pipeline, lens or darkroom code calls it, and neither `crates/lumos/AGENTS.md` nor `docs/` records it as kept, as it does the calibration bundle.
  - **Who meets it:** library API only: a caller who registers frames by hand for `drizzle_cfa_paths`
  - **Target:** delete the method, the `GreenProxy` variant and the two tests, and end the doc of `drizzle_cfa_paths` with "Register the frames demosaiced, as the pipeline does."
  - **Saved format:** a variant of a serialized enum goes; nothing writes it

## Batch 16: Calibration and the kept masters

Files: `lens`: `astro/nodes`; `lumos`: `AGENTS.md`, `calibration`, `image/cfa`, `io/fits`.

- [ ] **LEN2: Build Masters overwrites a user's own `master_dark.fits` and takes any file under that name for its own.** *bug, data loss*
  - **Where:** crates/lens/src/astro/nodes/calibration/mod.rs:85-111, 194-300; crates/lumos/src/calibration/master_cache.rs; crates/lumos/src/image/cfa/cfa_image.rs:47; crates/lumos/src/io/fits/cfa/mod.rs:49-75
  - **Defect:** `try_store` treats a missing marker as success and calls `write_fits`, a replace. `load` compares the marker with the key and never asks what the FITS file is. A person's own `master_dark.fits` beside the frames is so read, found to have no marker, and replaced.
  - **Who meets it:** any person with a `master_dark.fits` (or `_flat`, `_bias`, `_flat_dark`) of another program beside the raw frames; `Cache` is on by default
  - **Target:** the master file states its own key, and the marker file goes. One file, so no crash window between two; it survives a copy to another disk, where a stored `FileIdentity` would make our own master look foreign; another program's file states none.
    (Declared in the proposal.)
    `CfaFitsHduMetadata` gains `master_key: Option<MasterKey>`. `load`: `of_file` is `Ok(Some(key))` equal to the slot's, else None; then `ctx.cfa`. `store`: no file there, or one whose `of_file` is `Ok(Some(_))`, is written; anything else there (no key, not FITS, a directory) is `NotOurs`: "'<path>' is not a master this app kept, so the new one is not cached". No format version change: the keyword is optional. `master_path` is `<the frames' folder>/masters/<file name>`, the folder made by the first store; `Caching::BesideFrames` becomes `Caching::MastersFolder`, and the node's description names the folder.
    Tests: a folder with `master_dark.fits` = `b"mine"`: after `store` it holds exactly `b"mine"`, `load` is None, and the error is `NotOurs`; the same for a FITS image written by `write_fits`; a store under key A then B replaces ours, `load(A)` None, `load(B)` the pixels; no `.source` file is made. lumos: `of_file` of `write_master_fits(key)` is Some(key), of `write_fits` None.
  - **Saved format:** a kept master gains the `LUMKEY` card; `.source` files are no longer written or read. Masters kept before lie beside the frames, where nothing looks any more: they stay there and are stacked once more.
  - **Needs:** LIO1 (a master edited in another program keeps the card, and its void record says so); LEN9 carries `NotOurs` to the node

- [ ] **LEN9: A master that cannot be kept is told to the log alone, twice for darks in two folders.** *bug, wrong behavior*
  - **Where:** crates/lens/src/astro/nodes/calibration/mod.rs:60-83, 163-167, 254-291
  - **Defect:** both paths are `tracing::warn!`. `ctx.warn` is how stacking.rs:359-366 tells the node, and it mirrors to tracing itself (ctx_manager.rs:49-70).
  - **Who meets it:** any person whose frames of one role lie in two folders or on a read-only disk: each session stacks again and the node says nothing
  - **Target:** (Declared in the proposal.)
    `store` alone pushes; `load` treats a slot with no path as a miss, in silence, as `store` follows. A kept master that does not decode stays a `tracing::warn!`: it is stacked again and replaced. The lambda calls `ctx.warn(ErrorChain::new(&error).to_string())` for each. At most four, one a role.
    Tests: a cache given darks of two folders, `load` then `store`: exactly one failure, `SourceDirs`; the node run on such a set logs exactly one Warn, with that text.
  - **Needs:** LEN2 (same types)

- [ ] **LCA-3: `CalibrationMasters::build` panics when the bias covers a smaller area than the flat-darks.** *bug, crash*
  - **Where:** crates/lumos/src/calibration/subtraction/mod.rs:153-171; crates/lumos/src/calibration/master_build.rs:69-78; crates/lumos/src/calibration/calibration_masters/mod.rs:260,304
  - **Defect:** `without_bias` resolves settings and domains, never sizes. `from_images` runs `Sensor::shared` first and `build` does not. The flat's stack is safe, as `MasterSubtraction::apply` checks each frame's pattern and size.
  - **Who meets it:** any person who picks bias frames of another crop than the flat-darks in Build Masters
  - **Target:** the check belongs to the operation: `pub(super) fn without_bias(role: MasterRole, master: CfaImage, bias: Option<&CfaImage>) -> Result<CfaImage, CalibrationError>`, whose first step once a bias is to be taken is
    ```rust
    Sensor::of_master(role, &master)
        .admit([(MasterRole::Bias.into(), Sensor::of_master(MasterRole::Bias, bias))])?;
    ```
    `from_images` keeps its earlier check, which covers the flat and the defect map too. The two benches and the tests pass the role.
    Test: `CalibrationMasters::build` on bias files of 4x4 and flat-dark and flat files of 8x8, mono, no cache, gives `MasterBuildError::Calibration(CalibrationError::DimensionMismatch { component: Master(Bias), expected: 8x8, master: 4x4 })`; the reverse sizes give the same error with the sizes swapped.

- [ ] **LCA-4: A dark whose exposure was never compared is trusted to 12 %, so a good fit loses to a guessed factor of 1.** *bug, wrong result*
  - **Where:** crates/lumos/src/calibration/dark_scale.rs:24,57-74; crates/lumos/AGENTS.md:170
  - **Defect:** `DarkMatch::new` returns `scale: None`, so a factor of 1, when either exposure is missing, with `exposure_compared: false` (`dark_match/mod.rs:74-83`). `ExposureRatio::of` reads the temperature alone. `AGENTS.md:170` gives a third "where none was compared", of the temperature only.
  - **Who meets it:** a person whose lights or darks state no exposure but do state a temperature
  - **Target:** in `ExposureRatio::of`:
    ```rust
    let relative_error = if comparison.exposure_compared && comparison.temperature.is_some() {
        let degrees = comparison.temperature_difference
            .map_or(0.0, |difference| (difference.frame - difference.dark).abs());
        DARK_CURRENT_PER_DEGREE * degrees.max(TEMPERATURE_TOLERANCE)
    } else {
        UNCOMPARED_RATIO_ERROR
    };
    ```
    The docs of the function and the constant, and the `AGENTS.md` line, read "a third where the temperature or the exposure was not compared". Test: a row of `the_ratio_s_error_follows_the_temperature_difference` with `exposure_compared: false`, the sensor's temperature compared and no difference, gives `1.0 / 3.0` (0.12 today).

- [ ] **LCA-6: A color camera's dark that names no pattern is searched, capped and summed as mono though the set knows the pattern.** *bug, wrong result*
  - **Where:** crates/lumos/src/calibration/calibration_masters/mod.rs:139-146,240-243,307-316; crates/lumos/src/calibration/defect_map/mod.rs:108-128,357-370
  - **Defect:** `Sensor::shared` returns the first pattern stated and `from_images` keeps its size alone. `HotPixels::detect` and `capped` take the dark's own `cfa_type()`, `Mono` here, and `defect_summary` takes the first master's, again the dark's. The repair uses the light's lattice, so it is right.
  - **Who meets it:** a person whose capture program drops `BAYERPAT` from darks but keeps it in flats, a set lumos accepts on purpose
  - **Target:** `from_images` keeps the shared `Sensor` and passes `sensor.cfa_type().unwrap_or(CfaType::Mono)` down:
    (Declared in the proposal.)
    `defect_summary` counts by the pattern of `Sensor::shared(self.sensors())`, whose masters `assemble` already found to be of one sensor, so detection, cap and summary read one pattern, after a bundle load too.
    Test: a 64x64 dark at 0.01, mono with `mark_pattern_inferred`, one pixel of 0.5 at (1, 0), beside an RGGB flat at 0.5: `defect_summary().colors` is per color with hot counts `[0, 1, 0]`; without the flat it is mono with 1.

- [ ] **LCA-5: The per-frame subtraction errors do not say which master failed, and restate `CalibrationError`'s cases.** *api, wrong behavior*
  - **Where:** crates/lumos/src/calibration/error.rs:128-180,246-316; crates/lumos/src/calibration/master_subtraction/mod.rs:70-108; crates/lumos/src/calibration/subtraction/mod.rs:58-98; crates/lumos/src/calibration/subtractor.rs:26-48
  - **Defect:** `SubtractionError::of_frame` receives the role and drops it. The four refusals exist in `CalibrationError` with the role, and `SubtractionFault` exists only to fan one refusal out to two enums. No code outside lumos matches these cases.
  - **Who meets it:** a person whose flat-dark or bias does not fit a flat: the message says "the subtracted master" and names neither
  - **Target:** `Subtraction::resolve` and `Subtractor::map_into` return `CalibrationError`; `SubtractionFault`, its `From` and `of_frame` go. `SubtractionError` keeps `OverCalibratedSubtractor`, `SubtractorForRole` and `SubtractedTwice`; `SubtractorShape`, `SubtractorPattern`, `SubtractorDomain` and `SubtractorConditions` become one:
    (Declared in the proposal.)
    `MasterSubtraction::apply` is `Sensor::of(frame).admit(..)` over the subtractors' `(role.into(), Sensor::of_master(role, master))`, the overlap check, then `resolve(..)?.apply(..)`, both refusals mapped to `Unfit`.
    Tests: in `master_subtraction/tests.rs`, line 80 expects `Unfit { idx: 3, source: MasterMismatch { component: FlatDark, source: Exposure { frame: 2.0, dark: 1.0 } } }`, line 124 `CfaPatternMismatch { component: Bias, expected: rggb, master: Mono }` at 4, line 148 `DimensionMismatch { component: Master(Bias), expected: 4x2, master: 2x2 }` at 5; the two of `subtraction/tests.rs` name the `CalibrationError` cases.

- [ ] **LCA-8: Two bundle errors and one conversion can never happen.** *dead*
  - **Where:** crates/lumos/src/calibration/bundle/error.rs:18-23; crates/lumos/src/calibration/bundle/mod.rs:59-66,325-366,384-404; crates/lumos/src/calibration/error.rs:236-242
  - **Defect:** a map is made from a `CfaImage`, whose sides `MAX_SIDE` holds to 2^30, so an index is under 2^60. The one test builds a map of width 2^63 and height 0. Every `?` in `master_build.rs` converts a `MasterStackError`, a `CalibrationError` or a `Cancelled`.
  - **Who meets it:** nobody
  - **Target:** `i64::try_from(..).expect("a frame's side is at most 2^30")` at the three conversions; both variants, the test and `From<StackError> for MasterBuildError` go. `encode_defect_map(map: &DefectMap) -> Result<EncodedDefectMap, WriteError>` is called inside `write`, so `save` hands no encoded map across; a failed write publishes no file, as `fs::publish` holds.

## Batch 17: Combine, drizzle and image ops

Files: `lens`: `astro/config`, `astro/nodes`; `lumos`: `AGENTS.md`, `combine/combiner`, `combine/frame_read`, `combine/measured_set`, `combine/normalization`, `combine/reducer`, `combine/rejection`, `combine/stack_config`, `combine/stored_set`, `drizzle`, `image_ops`, `internals/characterization`, `internals/real_data`, `math/lstsq`, `math/statistics`, `noise`, `pipeline`, `star_detection/star_detector`.

- [ ] **LKB1: A light's background quadratic is fitted on its overlap with the reference and applied far outside it, so a `Framing::Union` stack bends on its far side.** *bug, wrong result*
  - **Where:** crates/lumos/src/combine/normalization/background_fit.rs:19-23, :76-100, :183-192; crates/lumos/src/combine/normalization/pair_fit.rs (the `Fitted::Global` arm of `estimate`); crates/lumos/src/math/lstsq/mod.rs; crates/lumos/src/combine/frame_read/frame_gate.rs; crates/lumos/AGENTS.md:379-385
  - **Defect:** the only guard is 24 tiles on 4 rows and 4 columns; nothing asks where the fit is read, and `BackgroundMatch::row` reads it at every pixel of the light.
    A run of the design matrix for two side-by-side panels gives the worst corner's variance, in units of one median tile's, quadratic / plane: 20 % overlap 3376 / 10.4, 30 % 371 / 2.65, 40 % 57 / 0.89, 50 % 12.1 / 0.37, 70 % 1.03 / 0.09, 100 % 0.07 / 0.02. As a standard error at the far edge at 30 %: quadratic 0.42σ of one frame's pixel, plane 0.036σ.
    Under `Framing::Reference` the quadratic's figure is 0.07 to 0.45, so nothing changes there.
    Not measured: the visible effect on a real mosaic.
  - **Who meets it:** any person who stacks mosaic panels or strongly dithered lights with Framing = Union under the default Global normalization
  - **Target:** choose the order by where the fit is read; quadratic, else plane. The plane is not gated in its turn: at today's tile floor the plane's worst corner error is about 0.07σ of one frame, while an offset leaves a real gradient between panels, which AGENTS.md refuses. The offset of medians stays only where the tile floor fails, as today.
    (Declared in the proposal.)
    Rule: after `measure` and `spans`, factor the six-term design of all measured tiles, before any clip, so the order hangs on geometry and not on noise. It stands when, at each of the four corners `t` of `read` (pixel centres, in `u` and `v`), `leverage(t) · median(tile count) <= 1`: the background is nowhere less certain than one tile's median. Otherwise the design is the first three terms. A rank-deficient quadratic also falls to the plane. `solve` and `clip` then run at that order. `PairFit::fit` takes `read` once per pair, from the light's gate and only for `Fitted::Global`; `bounds` scans each row from both ends. `rebase_on_least_noisy` stays: a plane's mean over the output is its value at the centre.
    Tests: (1) 1536x640, samples only at `x < 384`, difference `0.25 + 0.1u + 0.2u²`: `read` the whole frame gives last three terms exactly 0; `read` = `x < 384` gives a `u²` term of 0.2 within 1e-4. (2) 512x384 with `read` the whole frame keeps today's bits (its figure is 0.58 or less). (3) `Lstsq::leverage`: the line design at x = 0, 1, 2, 3 gives 0.7 at x = 0 and at x = 3, and `1/4 + 4.5²/5 = 4.3` at x = 6, within 1e-12. (4) pipeline/tests/wider.rs: two panels at 30 % overlap with at least 24 shared tiles on a flat sky with noise: the mean of the far 64 columns equals the sky within four standard errors of the plane there; the test states the bound's arithmetic. `too_little_shared_gives_no_gradient` still passes.
    AGENTS.md bullet: "matched by a quadratic, or by a plane where a quadratic would extrapolate", with the leverage rule. Sources: Montage corrects each mosaic image by `Ax+By+C` and offers level only by a switch ([mBackground](https://irsa.ipac.caltech.edu/Montage/docs/mBackground.html), [mBgModel](https://irsa.ipac.caltech.edu/Montage/docs/mBgModel.html)); leverage as the measure of extrapolation ([JMP](https://jmp.com/support/help/en/16.0/jmp/extrapolation-control-metrics.shtml), which warns past the greatest leverage of the data, or past 3 times its mean). The bound here is ours, stated in the unit the stack cares for: the error of one tile's median.

- [ ] **LOP1: HDR brightens the data beside an area no frame reached, up to white.** *bug, wrong result*
  - **Where:** crates/lumos/src/image_ops/hdr/mod.rs:82-123 (`compress`), :133-157 (`data_mean`)
  - **Defect:** a fill of 0 enters the smoothing as `ln(1/65536)`; only the mean leaves fills out. By a script: sky 0.25, the pixel at the border comes out at 1.0, 0.95 at 20 px, 0.45 at 40 px, 0.29 at 60 px. Dividing by the smoothed mask gives 0.25 everywhere.
  - **Who meets it:** any person who runs HDR on a stretched master of Framing = Union; a glow up to 126 px wide along every empty border
  - **Target:** normalized convolution (Knutsson and Westin, CVPR 1993): smooth the data and its mask alike, and divide.
    In `compress`, only when `intensity.fill_count() > 0`: write 0 at each fill of the log plane; make a `weight` plane, 1 on data and 0 on a fill; smooth both with the same steps, `c_next` the shared scratch; at a data pixel `residual = smoothed / weight` (its own share keeps the weight over 0); take `data_mean` over that; then set the residual of every fill to the mean, so its factor is `exp(0) = 1` and it keeps its value. The path with no fill is untouched, bit for bit. One plane more at the peak, 96 MB at 24 MP, and twice the smoothing, only with fills.
    Test: 256x64 mono, columns 0..128 at 0 and flagged `NO_DATA`, the rest 0.25, `Hdr::default()`: every data pixel is 0.25 within `96 · f32::EPSILON · 0.25`, every fill exactly 0. The bound: twelve passes of up to five roundings on each of two planes, times |ln 0.25| = 1.386, twice for the mean, times the amount 0.5, about 90ε. A one-dimensional f32 model gives 1ε, so there is room. Repeat on RGB with three equal channels. The doc of `compress` states the rule.

- [ ] **LOP2: Extract Background writes its model into areas no frame reached, and takes the sky level from there too.** *bug, wrong result*
  - **Where:** crates/lumos/src/image_ops/extract_bg/mod.rs:100-140, :176-190, :372-402; crates/lumos/src/image_ops/extract_bg/tests/mod.rs:61, :124 and `subtract_fits_the_data_and_not_the_fills`
  - **Defect:** the fit leaves fills out, but `Surface::mean` averages the polynomial over the whole grid and `remove` runs over every pixel. By a script: a sky band on the diagonal, 60 % offset, degree 2: the sky's level becomes 0.0067 where the data's is 0.0095, and a fill reads up to 0.0235. The present test pins the mean over the whole frame.
    `NeutralizeBg` also shifts fills, but by 0 or less, which its doc says the stretch's black point absorbs; it stays.
  - **Who meets it:** any person who runs Extract Background on a master of Framing = Union: the empty area shows the inverse of the model, brighter than the sky in places, and the sky's level is off
  - **Target:** the model's mean is that of the data, and a fill keeps its value, in both modes.
    (Declared in the proposal.)
    `fit_plane` returns `FittedBg`: the closed-form `mean()` with no fills, else `mean_beside`, one f64 sum a row and the rows added in order, so it does not hang on the thread count. Computed directly and not as whole minus void, which cancels. `NonPositiveBg` judges that mean. `remove_from` takes the `FittedBg` and `fills` and no longer computes a mean.
    Tests: the 200x160 plane `0.5 + x/1024 + y/2048` with fills at `x < 40`, degree 1. `Subtract`: every data pixel at `0.5 + 239/2048 + 159/4096 = 0.655517578125`, exactly as the present test asserts its own level (a Python sum over the data gives the same number); every fill exactly 0. `Divide`: the same level within `2 · f32::EPSILON`, every fill exactly 0. Without fills, today's bits.

- [ ] **LDP1: The memory plan of lights the caller holds subtracts more than it added when the master is smaller than a light.** *bug, crash*
  - **Where:** crates/lumos/src/pipeline/light_shape.rs:224
  - **Defect:** `self.warped() + self.source_bytes() - self.held_bytes`. `held_bytes` is a light at its own size, `warped()` one at the master's. A build with overflow checks panics; the release profile sets none, so it wraps to a huge figure and every light is spilled to disk. Lines :259 and :281 do not underflow: the first subtracts nothing, and a drizzle's source is the held light.
  - **Who meets it:** library API only: `align_stack_images` with a master smaller than its lights (an anchor of a smaller size); no node passes held lights
  - **Target:** `let warped = (self.warped() + self.source_bytes()).saturating_sub(self.held_bytes);`, with the reason: a warp smaller than the light it came from takes no memory beyond what the caller holds.
    Test in `a_master_of_another_size_changes_the_warped_lights_alone` (light_shape.rs:559): `LightShape::held(peek, 3, 1).on_master(USize2::new(2, 2), true).found_reference(planned, 1)`: stage 1 keeps 0, holds 68 (48 + 4 + 16), has 132 in flight (80 + 16 + 4 + 32), in units of frames; stage 2 keeps 0, in `Units::Rows(2)`. The figures are by hand, on the same scheme as the 6x5 case; the implementer confirms them.

- [ ] **LKA-2: A stack is computed in the sample domain of the first light that declares one, and states the domain of the reference light.** *bug, wrong result*
  - **Where:** crates/lumos/src/combine/normalization/norm_fit.rs:31-46, :112-134 (`domain_maps`); crates/lumos/src/combine/measured_set/mod.rs:230-246 (`finish_product`); crates/lumos/src/combine/stored_set/mod.rs:203 (`metadata`)
  - **Defect:** `domain_maps` takes `frames.iter().find_map(domain)`; `finish_product` clones `frames[reference].image.metadata.derived`, domain included. `pipeline/registered_set.rs:62-66` keeps the lights in input order and passes the reference's place among them, so the two frames differ whenever the reference is not the first. `SetFacts` admits differing scales that convert. `state_stack_gain` (image/metadata/image_metadata.rs:46-51) then divides by the recorded scale, so EGAIN is wrong too. The builder already has `domain(SampleDomain)` (derived_facts.rs:61).
  - **Who meets it:** any person who registers lights whose declared scales differ (two cameras, two bit depths, RAW files with other black levels) when the reference is not the first of them; the master's level, recorded scale and EGAIN disagree by the ratio of the scales
  - **Target:** one rule, in one place: the reference's domain, else the first one declared.
    (Declared in the proposal.)
    `NormFit` gets the target from `StoredSet::domain` (a field beside `frames`). `finish_product` states it: `.domain(d.clone())` on the rebuilt facts where it is `Some`. The doc of `norms` ("the domain of the first frame that declares one") becomes "the set's domain".
    Test beside `the_reference_gives_the_set_its_metadata` (combine/stored_set/tests.rs:149): two frames of constant 1.0 with declared scales 1 and 2, no normalization, `Combine::Mean`. Reference 1 gives 0.75 and scale 2 (today 1.5 and 2); reference 0 gives 1.5 and scale 1. Third case: the reference declares none, the other scale 2: the product states scale 2.

- [ ] **LKA-4: The second pass that leaves trails out skips a chunk whose pixels read a row a trail changed.** *bug, wrong result*
  - **Where:** crates/lumos/src/combine/measured_set/combine_pass.rs:130-149; crates/lumos/src/combine/stored_set/mod.rs:255-272 (`process_chunks`, its `read_rows` closure)
  - **Defect:** the `LeaveOut` filter asks `trails.touches(chunks[idx])`, the output rows, while `rows_beside` is 1 with medians and `process_chunks` reads one row further. A chunk whose neighbour row lost samples to a trail keeps the verdict of the first pass. Chunk edges move with the budget, so the same input gives other pixels on another machine, which AGENTS.md refuses ("One behavior in every build and on every platform").
  - **Who meets it:** any person who turns trail rejection on together with a structure clip; a few pixels of the row beside a chunk's edge, and which row depends on the memory budget
  - **Target:** one function for the rows a chunk reads, used by both.
    (Declared in the proposal.)
    `process_chunks` calls it in place of its closure. In `combine_pass.rs`, `rows_beside` is computed before `walked`, and the filter is `trails.touches(set.read_rows(&chunks[idx], rows_beside))`.
    Tests: (1) `read_rows` on a set 150 rows high: `(0..64, 1)` → `0..65`; `(64..128, 1)` → `63..129`; `(128..150, 1)` → `127..150`; `(64..128, 0)` → `64..128`. (2) In `disk_tier_output_is_bit_identical_to_memory_tier` (combine/stored_set/tests.rs:795) move frame 5's trail from row 70 to row 66 (grown to 64..=68), and give frame 3's row 63 a ramp of steps over the trail's columns, so that some column's verdict turns on row 64's median. The implementer must see this fail before the fix and tune the ramp until it does.

- [ ] **LKA-3: A two-frame rejected stack states no EGAIN, though every pixel of it is a mean.** *bug, wrong behavior*
  - **Where:** crates/lumos/src/combine/combiner/mod.rs:161, :174-184; crates/lumos/src/combine/reducer/rejected_mean/mod.rs:79-88; crates/lumos/src/combine/stack_config/small_n.rs:36
  - **Defect:** the reducer takes a median only for `count > 2` and says why ("One or two samples' median is their mean, whose variance is exact"); `takes_medians` asks only `falls_back && Fallback::Median`. The rule is written twice.
  - **Who meets it:** any person who stacks two frames with a rejection and its default small-sample fallback; the master carries no EGAIN
  - **Target:** state the fallback once, on `SmallN`.
    (Declared in the proposal.)
    `None` for `count >= min_frames`; `Some(Mean)` for `Fallback::Median` with `count <= 2`; else `Some(self.fallback)`. `RejectedMean` matches on it (`Median` → `of_small_median`, `Mean` → `mean_of_all`), and `takes_medians` becomes `matches!(small_n.fallback_of(frame_count), Some(Fallback::Median))`. `falls_back` stays for lane_reducer/mod.rs:287 and the combiner's warning at :113.
    Test: extend `a_master_states_the_gain_of_all_its_frames` (combine/combiner/tests.rs:329): a rejected mean with `Fallback::Median` over 2 frames of 0.8 e-/unit states 1.6 within `f32::EPSILON`; over 3 and over 4 frames, none.

- [ ] **LKA-5: Full coverage reads a hair under 1 for some frame counts.** *bug, wrong result*
  - **Where:** crates/lumos/src/combine/measured_set/chunk_reducer.rs:254-256
  - **Defect:** `covered as f32 * (1.0 / n)`. A Python check in f32 finds `n · (1/n) != 1` for 271 of the counts 1 to 1999, 41 the first, and `41 · (1/41) = 0.99999994`.
  - **Who meets it:** any person who stacks 41, 47, 55, 61, ... frames with quality planes; the coverage plane holds 0.99999994 where every frame reached
  - **Target:** divide: `coverage[x] = gathered.covered[lane] as f32 / frame_count;` with `let frame_count = self.gather.chunk.frames.len() as f32;`. Division is correctly rounded, so `n / n` is exactly 1.
    Test: 41 one-row frames, one of them with a quality plane that misses pixel 1: coverage is exactly `1.0` at pixel 0 and exactly `40.0 / 41.0` (f32) at pixel 1.

- [ ] **LDP3: A light whose median FWHM is 0 ranks first as the reference.** *bug, wrong behavior*
  - **Where:** crates/lumos/src/star_detection/star_detector/mod.rs:117-124; crates/lumos/src/star_detection/star_detector/detection_result.rs:35-36; crates/lumos/src/pipeline/held_reference/mod.rs:164, :219; crates/lumos/src/pipeline/frame_registrar.rs:187; crates/lumos/src/pipeline/align_stack_run.rs:528-538 (unchanged once detection states `None`)
  - **Defect:** `Star::fwhm` is 0 for a source narrower than a pixel. `candidate` passes the median on unfiltered, and `score` is `fwhm · (1 + 2·missing)`, so 0 wins over every real light, and it pulls the filter's median down. The two later stages each filter `> 0.0` by hand. No node reads `median_fwhm`; `ReferenceCandidate` already treats `None` as not to be tried, `most_usable`, `ranked` and `FrameFilter::dropped` alike.
  - **Who meets it:** latent: at the default maximum sharpness no light has such stars; a library caller that raises `max_sharpness` toward 1 on undersampled or hot-pixel-ridden lights meets it
  - **Target:** say it once, where it is measured: `diagnostics.median_fwhm = median_shape(|star| star.fwhm).filter(|&fwhm| fwhm > 0.0);`. Doc: "Median FWHM of the unsaturated stars in pixels, `None` where none was detected or their median is narrower than a pixel." Both later filters go, and the doc at held_reference/mod.rs:164 with them. The doc of `ReferenceCandidate::median_fwhm` becomes "`None` for a light whose stars registration refuses or give no width". With every light `None`, `ranked` tries the one with the most usable stars, as today.
    Tests: beside `the_diagnostics_state_the_median_shape` (star_detector/tests.rs:359), stars of FWHM 0, 0, 3 give `None` and 0, 2, 3 give `Some(2.0)`; for that the closure becomes a private `fn median_shape(stars: &[Star], values: &mut Vec<f32>, shape: fn(&Star) -> f32) -> Option<f32>` in star_detector/mod.rs, the FWHM's filter in `fn median_fwhm(stars: &[Star], values: &mut Vec<f32>) -> Option<f32>` over it, which the test calls. `reference.rs` already holds `None` to "not tried".

- [ ] **LOP3: Stretch accepts `shadow_sigmas` 0, which always fails later with the wrong reason.** *bug, wrong behavior*
  - **Where:** crates/lumos/src/image_ops/stretch/mod.rs:187-189, :348-360
  - **Defect:** the check accepts `>= 0`. At 0 the black point is the median, the median above it is 0, and no curve lifts 0 to the target, so `UnreachableBg` always follows.
  - **Who meets it:** any person who types 0 into the Stretch node's shadow_sigmas: the run fails saying the background cannot reach the target, where the setting is what is wrong
  - **Target:** `.finite_and("finite and positive", |value| value > 0.0)`. The test is LOP4's row.

- [ ] **LOP7: The hyperbolic stretch has no node, and the explicit asinh no use.** *structure, dead*
  - **Where:** crates/lumos/src/image_ops/stretch/mod.rs:191-215, :416-460, :499-535, :573-606 (`StretchMethod::{Asinh, Ghs}`, `GhsShape`, `GhsCurve`, `Tone::{Ghs, Identity}`, `IdentityCurve`); crates/lumos/src/image_ops/stretch/simd/mod.rs:142, :158; crates/lumos/src/image_ops/bench.rs:88, :108; crates/lumos/src/internals/characterization/mod.rs:419; crates/lens/src/astro/config/processing.rs:91
  - **Defect:** lens says only why the present node does not offer them. AGENTS.md of lumos names the code it keeps with no caller, and these are not among it.
  - **Who meets it:** latent: no shipped caller; tests, a bench and one snapshot build them
  - **Target:** (Declared in the proposal.)
    The node is `fields_func::<HyperbolicStretchKnobs>` beside Auto Stretch, its description "Stretches a linear image by hand: the most contrast at the symmetry point, the shadows and highlights kept outside the protection points." `StretchMethod::Asinh` goes with its bench case, its characterization row and its tests: Auto Stretch offers the asinh curve, fitted to its target. The doc of `impl Preset for AutoStretch` names Hyperbolic Stretch for the explicit curve.
    Tests: the default knobs leave a ramp of `[0, 1]` as it is, bit for bit; each field reaches its own parameter of `StretchMethod::Ghs` (seven distinct values in, the same seven out); Shadow Protection 0.6 at a Symmetry Point of 0.5 fails the node with "ghs lp" in its message.
  - **Needs:** LEN8 (the ranges and help texts of the fields)

- [ ] **LOP4: Thirteen config bounds of the image ops have no test.** *test*
  - **Where:** crates/lumos/src/image_ops/tests.rs:100 (`every_op_apply_rejects_an_invalid_config`); crates/lumos/src/image_ops/denoise/tests/mod.rs:342
  - **Defect:** a search for each field name finds no test outside its own module. The comment at denoise/tests/mod.rs:342 says "hard thresholding keeps its large"; the default shrinkage is the bivariate rule.
  - **Who meets it:** whoever changes a `validate`
  - **Target:** rows in the sweep, each asserting the `field` of the `OpError::Config` it gets: "background extraction tile_size" 7; "background extraction reject_above" 0; "background extraction reject_below" 0; "background extraction divide_floor" 0 and 1.5; "denoise scales" 0; "local contrast strength" 1.5; "shadow_sigmas" 0; "target_background" 0 and 1; "black_point" 1; "ghs b" NaN; "ghs sp" 1.5; "ghs lp" 0.6 with sp 0.5; "ghs hp" 0.4 with sp 0.5. The comment becomes "the bivariate rule keeps its large".
  - **Needs:** LOP3, LOP7

- [ ] **LOP6: SCNR has four constructors beside its public fields and its protection enum.** *api*
  - **Where:** crates/lumos/src/image_ops/color_calibration/scnr.rs:26-105; callers crates/lumos/src/internals/real_data/mod.rs:84, internals/real_data/milky_way.rs:57 and :78, image_ops/bench.rs:122, image_ops/tests.rs:130, image_ops/stretch/tests/real_data.rs:94 and :123, image_ops/color_calibration/tests/real_data.rs:59, image_ops/color_calibration/tests/mod.rs:163, :186, :217-220, :247, image_ops/denoise/tests/real_data.rs:58; crates/lens/src/astro/config/preset/tests.rs:91-103
  - **Defect:** each constructor sets the variant of its name and `strength`; the lens node builds the struct itself. `average_neutral(1.0)` is the default.
  - **Who meets it:** library API only; two ways to build one value
  - **Target:** delete the four constructors; each formula moves to the doc of its `ScnrProtection` variant; `Default` is the struct literal. Callers write `Scnr::default()`, or `Scnr { protection: ScnrProtection::AdditiveMask, strength, ..Scnr::default() }`. No result changes, so no new test.

- [ ] **LDP4: The drizzle's rejection copies the dispersion plane and then drops the original.** *ram, cost*
  - **Where:** crates/lumos/src/drizzle/stack_rejection.rs:22-39; crates/lumos/src/drizzle/checked_drizzle.rs:97-100; crates/lumos/src/drizzle/outlier_mask.rs:551
  - **Defect:** `against` clones `stack.dispersion`; the next line, `stacked.product.keep(self.stacked)`, drops the original unless the caller asked for it.
  - **Who meets it:** any person who drizzles with rejection on; 288 MB more at the peak for a 24 MP RGB stack, and the copy's time
  - **Target:** the caller, which knows whether the plane is kept, hands it over.
    (Declared in the proposal.)
    In `after`, inside the `map` over `bands`: `let dispersion = if self.stacked.dispersion { product.dispersion.clone() } else { product.dispersion.take() };`. `against` turns that plane into the ratios in place, and needs `inverse_variance` as today. The memory plan drops the copy where the plane is not kept, if it counts it.
    Test: `a_band_widens_with_the_frames_scatter` passes its plane as the argument, with its present expectations; one pipeline case with `dispersion` kept and one without give bit-equal drizzled images.

- [ ] **LKB2: The iterated 3σ clip about zero is written twice, with two stopping rules.** *dup*
  - **Where:** crates/lumos/src/noise/mosaic_sampling.rs:183-250 (`sigma`, `rms_within`, `Squares`, three constants); crates/lumos/src/image_ops/denoise/mod.rs:39, :302, :314
  - **Defect:** both keep what lies within the clip times the current RMS about 0 and divide by `K_SIGMA_RESPONSE`; one stops at a relative change of 1e-4 and sums in eight lanes, the other at bit equality over a `Vec<f64>` of squares. masters_share.rs clips two gates at once, another estimator, and stays.
  - **Who meets it:** no person; two estimators of one figure that can drift apart
  - **Target:** new `noise/clipped_rms.rs`:
    (Declared in the proposal.)
    It takes `rms_within`, `Squares`, `CLIP_TOLERANCE`, `SUM_LANES`, `MAX_CLIP_PASSES` and the tests `integer_noise_reads_what_it_is` and `the_clip_drops_the_hits` with it. `mosaic_sampling::sigma` is its under-two check and `clipped_rms(d) / √2`. Denoise collects its differences as f32 and calls it; `clipped_mean` and `LAYER_CLIP_ITERATIONS` go. Denoise's layer σ may move by about 1e-4 of itself, so a denoise snapshot may need a new value. Test: an empty slice gives 0; equal values of magnitude 2 give `2 / K_SIGMA_RESPONSE` within 1e-12 relative.

- [ ] **LKB3: `Narrowing::Settled` is a second way to say "the window did not move".** *structure*
  - **Where:** crates/lumos/src/combine/rejection/pass.rs:46; crates/lumos/src/combine/rejection/mod.rs:209; crates/lumos/src/combine/rejection/gesd_config.rs:63-65
  - **Defect:** the driver already stops when the proposed window equals the current one. Only GESD returns `Settled`, for zero tests, and its general path proposes the unchanged window there.
  - **Who meets it:** readers of the code
  - **Target:** delete the variant, its arm and the early return. `batch::Settled` (rejection/batch/mod.rs:82) is another type and stays. Test: GESD with a maximum outlier share of 1 % over 20 samples, one of them at 100, tests nothing and keeps all 20.

- [ ] **LKB4: The error of a median is written twice as a number.** *dup*
  - **Where:** crates/lumos/src/combine/rejection/batch/mod.rs:35, :235; crates/lumos/src/math/statistics/mod.rs:40
  - **Defect:** `MEDIAN_SIGMA = 1.253_314_1` is `√(π/2)`, which `statistics::MEDIAN_ERROR` holds in f64. A Python check gives the same f32 for both, 1.2533141374588013, so no result moves.
  - **Who meets it:** readers of the code
  - **Target:** delete `MEDIAN_SIGMA`; `const MEDIAN_ERROR: f32 = statistics::MEDIAN_ERROR as f32;` where :235 reads it, or the cast inline. No test: the bits are the same and the batch snapshots hold them.

- [ ] **LKA-6: The same plain `StackConfig` literal is written 57 times in tests.** *test*
  - **Where:** crates/lumos/src/combine/stack_config/mod.rs:214 (`internals`, already `#[cfg(test)]`); callers in combine/tests/mod.rs, combine/stored_set/tests.rs, combine/measured_set/tests.rs, combine/stack_config/tests.rs, combine/combiner/tests.rs, combine/measured_set/sample_noise/tests.rs, combine/reducer/rejected_mean/tests.rs, combine/stored_set/loader/tests.rs, io/tests/synthetic.rs, combine/normalization/tests.rs, calibration/defect_map/tests.rs, drizzle/tests/mod.rs, the tier equivalence test, internals/characterization/mod.rs
  - **Defect:** a count finds 63 literals of `Weighting::Equal`, `Normalization::None` and `..StackConfig::light()`; 57 set nothing else but `combine`, 6 add one field. `internals::characterization` is `#[cfg(test)]` (internals/mod.rs:13), so it can call a test-only helper; combine/bench.rs:99 is not and keeps its literal.
  - **Who meets it:** whoever adds a field to `StackConfig` or reads its tests
  - **Target:**
    ```rust
    // combine/stack_config/mod.rs, mod internals
    impl StackConfig {
        /// `combine` of equal frames as they are: no weights, no normalization.
        pub(crate) fn plain(combine: Combine) -> Self {
            Self { combine, weighting: Weighting::Equal, normalization: Normalization::None, ..Self::light() }
        }
    }
    ```
    The 57 become `StackConfig::plain(combine)`, the 6 `StackConfig { field, ..StackConfig::plain(combine) }`. The `equal` closure at combine/combiner/tests.rs:83 goes.

- [ ] **LKA-7: `disk_backed_stack_combines_via_mmap` tests nothing two other tests do not.** *test*
  - **Where:** crates/lumos/src/combine/stack_config/tests.rs:518
  - **Defect:** the tier equivalence test holds the spilled plain mean to the memory tier's bits, and `a_kept_cache_is_reused_by_the_next_run` (combine/stored_set/loader/tests.rs:309) stacks files through a spilled set.
  - **Who meets it:** test time and reading only
  - **Target:** delete the test, and any helper only it used.

## Batch 18: Registration and the warp

Files: `common`: `rng.rs`; `imaginarium`: `bench`; `lumos`: `AGENTS.md`, `Cargo.toml`, `bench`, `bit_buffer2`, `calibration`, `combine/rejection`, `combine/stack_config`, `drizzle`, `frame/capture_conditions`, `frame/frame_stats`, `frame_store`, `image/cfa`, `image_ops/ml`, `internals`, `io/fits`, `io/raw`, `lib.rs`, `math`, `pipeline`, `registration`, `scratch_pool`, `scripts/fetch-test-data.sh`, `stack_product/fits`, `star_detection/bg`, `star_detection/tests`, `tests/memory_budget`.

- [ ] **LRB-1: A fixed linear model under SIP panics on a light with one to three triangle matches.** *bug, crash*
  - **Where:** crates/lumos/src/registration/model_search.rs:216; gate at crates/lumos/src/registration/prepared_pair.rs:107
  - **Defect:** the gate asks for the model's own sample (1, 2, 2 or 3); `estimate_and_refine` then seeds from a homography, whose sample is 4, over the same matches. Development builds stop at the estimator's `debug_assert`; release reaches `rng.index(3..3)`, whose `assert!` (crates/common/src/rng.rs:83) panics, and the profile aborts. Traced, not run.
  - **Who meets it:** library API only: `lens` offers `ModelChoice::Auto` alone (crates/lens/src/astro/config/stacking.rs:159-161)
  - **Target:** in `estimate_and_refine`:
    ```rust
    if self.pairs.reference.len() >= TransformType::Homography.min_points()
        && let Ok(fit) = self.estimate_and_refine(FitModel::Plain(TransformType::Homography))
    { seed = fit.result.into_warp(); }
    ```
    Below four matches the linear hypothesis stays the seed, as when the homography fails today. Test in tests/robustness.rs beside `eight_shared_stars_of_twelve_register`: 20 stars, translation (30, -18), the matches cut to their first 3, fitted as `WithSip(Fixed(Translation), order Two)`: `Ok` with exactly 20 matches (order Two needs 9). Order Four: `TooFewSipPoints { found: 20, required: 36 }`. Sweep Translation, Euclidean, Similarity, Affine over 1, 2, 2, 3 matches at order Two: each `Ok` with 20.

- [ ] **LTI6: `SyntheticStar::add_to` panics for a star past the right edge, and draws one far off the left into column 0.** *bug, maintenance*
  - **Where:** crates/lumos/src/internals/synthetic/star_profiles/mod.rs:176-194
  - **Defect:** with `cx - radius > width` the slice `[x_min..=x_max]` starts past the row and panics; far off the left or top both ends clamp to 0 and the loop evaluates column or row 0. `radius()` is `ceil(4 sigma)`, 8 at sigma 2 (line 126).
  - **Who meets it:** tests and benches only; the seeds in use happen to avoid it, and LTI1 redraws them
  - **Target:** half-open ranges in `i32`, empty off the frame: `let columns = (cx - radius).clamp(0, width)..(cx + radius + 1).clamp(0, width);`, rows likewise. Test on 32 x 32 with a Gaussian of sigma 2: a centre at x = 60, x = -60, y = 60 or y = -60 leaves every pixel 0.0; x = 36, y = 16 writes columns 28..=31 and no other.
  - **Needs:** before LTI1

- [ ] **LTI1, LTI2: Test noise comes from a raw LCG whose neighbouring seeds are correlated, and the unit normal is written five times.** *test*
  - **Where:** crates/lumos/src/internals/test_rng.rs (delete; 61 files name it); crates/common/src/rng.rs (end of file); the copies at crates/lumos/src/bench/fixture.rs:14, crates/lumos/src/combine/rejection/tests.rs:92 and its comment at 1058-1059, crates/lumos/tests/memory_budget/star_field.rs:131, crates/imaginarium/src/bench/scene.rs:53-75
  - **Defect:** a Python port over 30 000 pixels: 10 frames seeded `7 + i * 7919` give `n * var(median)` = 0.994 where the exact value for normals is 1.383; xoshiro gives 1.391. At n = 3: 1.24 against 1.33. The mean stays at 1.0, which is why nothing failed. imaginarium's bench holds the fifth copy. `common/internals` is on under lumos's and imaginarium's own `internals`.
  - **Who meets it:** every lumos test and bench that stacks rendered frames: a median of 10 of them is too good by 28 %, so bounds on rejection, weighting and noise are held to the wrong noise
  - **Target:** one source of draws, `common::Rng`, and one normal beside it, for tests and benches alone:
    (Declared in the proposal.)
    Delete `TestRng`: `new(s)` is `Rng::seeded(s)`, `next_f32` `unit_f32`, `next_f64` `unit_f64`, `next_gaussian_f32` `standard_normal() as f32`. Delete the four other copies, with imaginarium's `SplitMix`, and the "Not `TestRng`" comment.
    Tests in rng.rs: seed 0's first three normals are -0.018964990606, -0.403721097051, 1.625110001276 to 1e-12; 100 000 draws have mean 0 +- 0.013 and variance 1 +- 0.018 (4 standard errors); 10 streams seeded `7 + i * 7919`, 30 000 medians: `10 * var` = 1.383 +- 0.045 (4 standard errors; the LCG gives 0.99).
    Every seeded fixture redraws. A test that then fails is judged on its own bound: derive the bound, never pick another seed.
  - **Needs:** LTI6 first; LTI12 with it

- [ ] **LTI12: Three fixture tests hold assertions that cannot fail or bounds with no source.** *test*
  - **Where:** crates/lumos/src/internals/simd_check/mod.rs:188; crates/lumos/src/internals/synthetic/artifacts.rs:101; crates/lumos/src/internals/synthetic/noise/tests.rs:48-49, 64-65, 80, 101, 117-118, 131
  - **Defect:** `NaN != NaN` makes the first pass for the non-finite shape whatever the seed does; the second counts lit pixels without asking which; the third's bounds run from 6 to 60 standard errors.
  - **Who meets it:** whoever changes a fixture
  - **Target:** compare `bits(&shape.row(16, 0))` with `bits(&shape.row(16, 1))`. In artifacts, each returned position holds at least 0.5, and every other lit pixel is the left or right neighbour of one. In noise, each bound is 6 standard errors with its derivation, as the first two tests state theirs: shot noise mean 1.35e-4 (sigma 2.24e-5) and variance 1.35e-6 (2.2e-7); read noise mean 1e-5 (1.58e-6) and deviation 6.7e-6 (1.1e-6); dark mean 6e-6 (1e-6); at lambda 0.05 mean 3e-3 (5e-4); at lambda 30 mean 0.074 (0.0122) and variance 0.66 (0.095, plus the 1/12 that rounding a normal adds); the 4x signal's variance ratio 0.11 (0.018).
  - **Needs:** with LTI1, which redraws the samples

- [ ] **LRB-3: A second SIP solver exists for tests alone, and several SIP tests check it and not the one that ships.** *test*
  - **Where:** crates/lumos/src/registration/distortion/sip/mod.rs:565-690 (delete); its callers: crates/lumos/src/registration/distortion/sip/tests/mod.rs:29, tests/reference.rs:23, 55, 84, tests/fitting.rs:55, 112; crates/lumos/src/registration/tests/real_data.rs:109, tests/warping.rs:327; crates/lumos/src/registration/warp_transform/tests.rs:44, inverse_warp/tests.rs:24; crates/lumos/src/registration/resample/row_poss/tests.rs:39, 101, resample/tests/mod.rs:359, resample/blot.rs:299; crates/lumos/src/drizzle/accumulator/input_map.rs:172, output_band.rs:513, 603; crates/lumos/src/drizzle/tests/accumulation.rs:250-268
  - **Defect:** production fits only through `fit_with` (sip/mod.rs:140). `fitted_under` and `fit_under` reach `conformal` and `coupled`, a separate solve under a held transform.
  - **Who meets it:** whoever changes `SipPolynomial::fit_with`: a loss of conditioning passes the tests that claim to hold it
  - **Target:** fixtures that only want a known polynomial state it:
    (Declared in the proposal.)
    `of_terms` asserts each term is one of the order's, and uses `PointNormalization::new(origin, 1.0)`. Fields to restate: `k d|d|^2` at row_poss (1e-6, -2e-6), inverse_warp (1e-6), accumulation (2e-5), input_map (1e-6), warp_transform (1e-4); `(-0.05 dx^2, 0.004 dx dy)` and `(1e-4 dx^2, 0)` in output_band; `(-0.01 dx^2, 0)` in inverse_warp; `(-0.03 dx^2, 0)` in accumulation; `(1e-3 dx^2, -1e-3 dx dy)` in blot. resample/tests/mod.rs:359 bends by `p.x p.y` about another origin: make it `1e-3 dx dy` about (10, 7).
    Tests of the fit (narrow strip, cubic field, linearity, origin) call `fit_with` and assert the warp `T(r + c(r))` with their present expected values; the origin test takes `LinearModel::Translation`, as a linear part would absorb the terms it looks for. Delete `sip_corrects_in_the_reference_frame_under_any_linear_part`, whose homography case `LinearModel` forbids, and add its half-turn Euclidean case to `each_linear_part_and_its_correction_fit_together`. real_data.rs registers once with the default model and asserts its RMS. Then delete `fitted_under`, `fit_under`, `conformal` and `coupled`.
  - **Needs:** before LRA-1

- [ ] **LRA-1, LRA-4: No test can catch a warp that drops its model: the SIP test compares `warp` with itself, and the round trips hold floors of 10 to 30 dB.** *test*
  - **Where:** crates/lumos/src/registration/tests/warping.rs:19, 37, 67-195 (five round trips), 304 (SIP), 398 (Lanczos edge)
  - **Defect:** crates/lumos/src/registration/resample/warp_config.rs:98-111 `warp_plane` calls `self.warp`, so both sides of the test at warping.rs:304 are one call. The round trips (warping.rs:105-195) pass on PSNR 10 to 30 dB or NCC 0.25, which a half-pixel error passes. The Lanczos edge test repeats what `every_pixel_follows_the_rules` holds against its oracle.
  - **Who meets it:** whoever changes `WarpResult::warp_into`; no shipped wrong result
  - **Target:** one exact test replaces all of them. In warping.rs, `a_warp_reads_a_plane_where_its_model_puts_it`:
    source 64 x 64, the plane `f(x, y) = 10 + 2x + 3y` (largest 325), `InterpolationMethod::Bilinear`, `Ringing::Kept`, through the public `WarpConfig::warp`. Table of warps, each of local scale at most 1 so the kernel is not stretched: translation (5.25, -3.5); euclidean; similarity of scale 0.95; affine; homography `[0.95, 0.02, -0.5, -0.01, 0.94, 1.0, 1e-4, -2e-4]`; a SIP under the similarity of scale 0.95, its polynomial from LRB-3's `of_terms`.
    At every output pixel `p` whose `q = warp.apply(p)` has `0 <= q <= 63` on both axes, expect `f(q)` within `2*16*f32::EPSILON*325 + 5*2^-25` = 1.24e-3 (the four-tap sum's rounding, and the fraction narrowed to f32 on slopes 2 and 3). Assert each case checks over 1000 pixels. For the SIP case assert too that `f(warp.apply(p))` and `f(linear.apply(p))` differ by over 0.1 at some checked pixel.
    Delete the five `warp_*_roundtrip` tests, `Roundtrip`, `MethodThresholds`, `compute_ncc`, `do_warp`, `the_public_warp_samples_through_the_sip_correction` and `warp_renormalizes_lanczos_edges_and_emits_coverage`. Keep `interpolation_quality_ordering` with its helpers, the metadata test and the bilinear border test.
  - **Needs:** LRB-3 (the polynomial's constructor)

- [ ] **LRA-2: The blot is tested only where its composition order and its stretch cannot matter.** *test*
  - **Where:** crates/lumos/src/registration/resample/blot.rs:245 (tests beside it); code under test 86-91
  - **Defect:** every blot without SIP in the tests is a translation (blot.rs:249; the drizzle rejection fixture dithers by translations), which commutes with the origin shift and has scale 1. The SIP case goes through `warp.inverse()`, not the product.
  - **Who meets it:** whoever changes `Blot::new`; the code is right today
  - **Target:** two tests beside `a_blot_reads_the_stack_where_the_frame_lies`, on its 48 x 40 frame:
    1. warp `Transform::affine([0.0, -1.0, 40.0, 1.0, 0.0, 0.0])` `.onto(IVec2::new(6, 4))`, stack 30 x 24 of the plane `10 + 2x + 3y` on the reference grid from (6, 4). Frame (x, y) is reference (y, 40 - x), so `points(y)[x] == (y - 6, 36 - x)`, covered exactly for `y` in 6..36 and `x` in 13..=36, with the value `plane(y, 40 - x) as f32` exactly. The swapped order would give (y - 4, 46 - x).
    2. warp `Transform::similarity(DVec2::ZERO, 0.0, 0.5)`, a stack whose columns run 2, 0, 2, 0: a frame pixel whose stretched window lies inside the stack reads 1.0029, taken from the kernel table's own entries with the tolerance of `a_halved_nyquist_grating_does_not_alias` (frame_sampler/tests.rs:827). Unstretched it reads 2.

- [ ] **LRA-5: `SourceImage` is a second form of `&LinearImage`, and the one bench that needs it measures a path no run takes.** *structure*
  - **Where:** crates/lumos/src/registration/resample/source_image.rs (delete); crates/lumos/src/registration/resample/mod.rs (`warp_into`); crates/lumos/src/registration/resample/frame_sampler/mod.rs (`new`); crates/lumos/src/registration/resample/blot.rs:83; crates/lumos/src/registration/resample/warp_config.rs:82; crates/lumos/src/registration/resample/bench.rs:142; crates/lumos/src/pipeline/master_grid.rs:69; crates/lumos/src/drizzle/drizzle_run.rs:274; crates/lumos/src/pipeline/bench.rs:96-145
  - **Defect:** every production caller passes `SourceImage::of(&LinearImage)`. A spilled light becomes a `LinearImage` before its warp: pipeline/held_reference/mod.rs:62-70, `planes.to_image(())`. The only literal over mapped planes is pipeline/bench.rs:109, which leaves out the copy a run pays.
  - **Who meets it:** readers of the warp, and whoever reads the `park` bench
  - **Target:** the shape below.
    (Declared in the proposal.)
    `SourcePlane` moves to `tap_window.rs`, its reader; `source_image.rs` goes. The bench reads as a run does, `let image: LinearImage = parked.to_image(()); buffers.warp_into(&image, job, &scratch)` inside the timed closure, under the ids `park/read_and_warp/{warm,cold}`. No new test: same bits, held by the existing warp tests.
  - **Needs:** one change with LRA-6

- [ ] **LRA-6: `FlagScratch` holds the warp's output plane too, so a drizzle is priced for a plane its blot never makes.** *structure, cost*
  - **Where:** crates/lumos/src/registration/resample/flagged_sources.rs:44-60; crates/lumos/src/registration/resample/blot.rs:43-50; crates/lumos/src/registration/resample/mod.rs:75-79, 134-140 and `warp_into`; callers crates/lumos/src/drizzle/outlier_mask.rs:49, crates/lumos/src/drizzle/planned_drizzle.rs:63
  - **Defect:** `keep`, `output` and `finish` are called by `warp_into` alone; `FlagScratch::heap_bytes` adds `output.pixel_count()` for the blot too (blot.rs:47-49).
  - **Who meets it:** any drizzle with outlier rejection: the plan counts one byte per frame pixel too many (24 MB at 24 MP), so it spills slightly early
  - **Target:** the shape below.
    (Declared in the proposal.)
    Test: `BlotScratch::heap_bytes(S, w) == S.pixel_count() + DilationScratch::heap_bytes(S, w)`, and the mask's price for two frame sizes differs only by its own rows and bit planes. `WarpScratch::heap_bytes` keeps its value. Exact byte counts in the drizzle's plan tests drop by the frame's pixel count.
  - **Needs:** one change with LRA-5; before LTI3, whose `park` bench reads it

- [ ] **LRA-3, LRB-6, LTI5: Eight tests take over 1 s, because each repeats a setup or a whole pipeline run that proves nothing new.** *test, cost*
  - **Where:** crates/lumos/src/registration/resample/frame_sampler/tests.rs:440, 592, 713; crates/lumos/src/registration/tests/image_registration.rs:167-179; crates/lumos/src/pipeline/tests/drizzled.rs:159, 218, 286; crates/lumos/src/pipeline/tests/mod.rs:919, 928, 938
  - **Defect:** measured, seconds: `linear_lights_drizzle` 3.119, `mosaic_lights_drizzle` 2.784, `stars_of_one_color` 2.013, `calibrated_lights ... found` 1.970, `a_flagged_pixel` 1.900, `rendered_frames` 1.519, `every_pixel_follows` 1.455, `calibrated_lights ... named` 1.083; the next is 0.901. A pipeline run costs about 0.25 to 0.4 s in the harness, so a test holds three or four. All times after the change are estimates.
  - **Who meets it:** every `cargo gate-test`
  - **Target:** one plan, each step keeping what its test proves:
    1. `a_flagged_pixel_...`: `fn lanczos3_sample(image: &LinearImage, poss: &[DVec2], ringing: Ringing) -> Sampled`; the unflagged field is sampled once per field, before the loops. About 1226 phase tables become about 208, same assertions.
    2. `every_pixel_follows_the_rules`: build the oracle's window once per position, filter and stretch, and read both the `Floored` and the `Kept` expectation from it; they differ in the last step alone. About half.
    3. `rendered_frames_register_...`: delete the "large image" case. Two other cases cover a translation, nothing in registration depends on the frame's size, and it is 16 of the test's 21 frame areas. (A 512 x 512 frame would only make it cheaper.)
    4. `linear_lights_drizzle_...`: two tests in place of 12 runs in one, which together reach every pair of reference, tier and source. Found (`Auto`): files on `ram`, files on `spill`, held on `kept`. Named (`Idx(1)`): held on `ram`, held on `spill`, files on `kept`. Three runs and one `drizzle_images` each.
    5. `mosaic_lights_drizzle_...`: two tests. `Auto`: the run without a drizzle, `spill`, `kept`. `Idx(3)`: the run without a drizzle, `ram`, `spill`. Three runs and one `drizzle_cfa_images` each.
    6. `assert_tiers_stack_as_held` takes its tiers as a table and no longer runs the spilled held case, which does not depend on `reference` and runs in both tests today. Three tests: found over `ram` and `spill`; found over `kept`, with the spilled held run and its `(parked, spilled) == (0, registered)` and `calibration == None` assertions; named over all three.
    7. `stars_of_one_color_keep_their_flux`: keep the 30 dithers, which give the phase coverage the 1 % bound rests on; the photon noise is common to both sides and cancels. Render the starless sky 5 times and reuse the five in turn, and take a frame of 112 x 112 with 20 stars.
    Accept each on `cargo gate-test <name>`: one still over 1 s is split again by the same axis, never by dropping a case.
  - **Needs:** LTI6 and LTI1 land first, as they redraw the fixtures

- [ ] **LRB-2: The similarity under SIP solves a coupled system twice as tall and twice as wide, where the rotation's closed form gives its scale too.** *perf, cost*
  - **Where:** crates/lumos/src/registration/distortion/sip/mod.rs:340-372 (`fit_rotation`), 392-440 (`fit_similarity`); crates/lumos/src/registration/estimate/moments.rs:24; crates/lumos/AGENTS.md:289
  - **Defect:** re-derived: with the constant and the terms projected out, chi2 is `Sum w|t~ - A r~|^2` for `A = [a -b; b a]`, least at `a = C/R`, `b = S/R`, `R = Sum w|r~|^2`. A script agrees with the coupled solve to 8e-16.
  - **Who meets it:** every light registered with the default model, which fits this candidate at orders 2, 3 and 4; the time saved is not measured
  - **Target:** `fn fit_conformal(&self, scale: Scale) -> Option<SipFit>` in place of both, with `estimate::moments::Scale` made `pub(crate)`:
    ```rust
    let linear = match scale {
        Scale::Unit => { let (sin, cos) = s.libm_atan2(c).libm_sin_cos(); DMat2::from_cols_array(&[cos, sin, -sin, cos]) }
        Scale::Fitted => DMat2::from_cols_array(&[c / spread, s / spread, -s / spread, c / spread]),
    };
    ```
    `None` where `spread <= f64::EPSILON * raw_spread`, as `Moments::procrustes` has it. `held` does the rest, with `LinearModel::Euclidean` or `Similarity`. The AGENTS.md bullet becomes "A SIP fit's rotation and scale are closed form".
    Tests: `each_linear_part_and_its_correction_fit_together` holds it at 1e-9 px. Add a noisy case with uneven weights: moving `a` or `b` by +-1e-4 and refitting the terms raises the weighted chi2, all four times. Measure `'registration/final_fit/similarity_sip'` and `'integration/register/pair'`; with no gain it still stays, as one fit in place of two.
  - **Needs:** LRB-3 where both touch the SIP tests

- [ ] **LRB-4: One fit failure is spelled in three enums, two of them with the same messages.** *dup*
  - **Where:** crates/lumos/src/registration/error.rs:78-113, 157-176; crates/lumos/src/registration/final_fit/mod.rs:74-82; crates/lumos/src/registration/final_fit/fit_catalogs.rs:12, 206, 218, 224, 242; crates/lumos/src/registration/model_search.rs:14, 230-246
  - **Defect:** five variants, docs and `#[error]` strings are equal in `ModelFailure` and `RegistrationError`; the hand-written `From` only copies them. `FitCatalogs::fit` has `model`, so it can name `DegenerateFit`'s type itself. No crate outside lumos matches any of the five; in lumos only four test sites do.
  - **Who meets it:** nobody at run time; whoever adds or rewords a fit failure. It is a duplicate enum, not a case of the `source` rule, so it stands apart from XDU-4
  - **Target:** (Declared in the proposal.)
    Deleted: the five variants, `impl From<ModelFailure> for RegistrationError`, `FinalFitFailure`, the `map_err` in `ModelSearch::refine`. `fit` returns `TooFewInliers`, `TooFewSipPoints` and `DegenerateFit { model: model.transform_type() }` with today's counts. `ModelFailure`'s doc drops "each also a `RegistrationError`".
    Tests: `registration_error_messages_include_context` keeps its strings, its cases built as `RegistrationError::Model(ModelFailure::RansacFailed(..))` and `Model(TooFewSipPoints { found: 8, required: 9 })`; auto_model.rs:230 and robustness.rs:495, 726 match `Model(..)`. Nothing new: no behavior changes.

- [ ] **LRB-7: `most_general` writes out the `LinearModel` to `TransformType` map again.** *dup*
  - **Where:** crates/lumos/src/registration/transform_model.rs:47-56; crates/lumos/src/registration/transform/linear_model.rs:20-29
  - **Defect:** two tables of one mapping; the second exists because a `const fn` cannot call `From`.
  - **Who meets it:** whoever adds a linear model
  - **Target:** `impl LinearModel { pub const fn transform_type(self) -> TransformType }` holds the match; `From` calls it; `most_general` has the one arm `Self::WithSip(ModelChoice::Fixed(linear), _) => linear.transform_type()`.

- [ ] **LRA-7: `FloorI32` hides a call the language already has.** *dead*
  - **Where:** crates/lumos/src/math/floor_i32/ (delete); crates/lumos/src/math/mod.rs:4; crates/lumos/src/registration/resample/source_pos/mod.rs:5, 69-70; crates/lumos/src/registration/resample/warp_kernel/mod.rs:7, 264-265
  - **Defect:** its own test holds it equal to `x.floor() as i32` (math/floor_i32/tests.rs:18-20); those four are its only callers.
  - **Who meets it:** readers of four call sites
  - **Target:** `.floor() as i32` at the four sites; in warp_kernel `let first = (frac - reach).floor() as i32 + 1;` and `let last = -((-(frac + reach)).floor() as i32) - 1;`. Delete the folder and its `mod` line. Covered by the kernel and source position tests. Run `cargo bench-all -- 'integration/warp'` once: `floor` is one instruction on aarch64 and on x86-64-v3, so no change is expected.

- [ ] **LRA-8: The nearest pixel takes a struct and two functions to clamp an index.** *structure*
  - **Where:** crates/lumos/src/registration/resample/source_pos/mod.rs:79-136; crates/lumos/src/registration/resample/source_pos/tests.rs:55; crates/lumos/src/registration/resample/warp_kernel/tests.rs:251
  - **Defect:** `clamped_to_centers` has one caller, `nearest_idx`. Rounding first and then clamping gives the same index: cell -1 has a fraction of at least 0.5 (it rounds to 0), cell `length - 1` has one of at most 0.5 (it rounds to `length` at most, clamped back).
  - **Who meets it:** readers of `SourcePos`
  - **Target:** the shape below.
    ```rust
    pub(super) fn nearest_idx(self, size: USize2) -> usize {
        let nearest = |cell: i32, frac: f32, length: usize| {
            (cell + i32::from(frac >= 0.5)).clamp(0, length as i32 - 1) as usize
        };
        nearest(self.cell_y, self.fy, size.height) * size.width + nearest(self.cell_x, self.fx, size.width)
    }
    ```
    Delete `clamped_to_centers`, `ClampedAxis` and `clamping_holds_positions_to_pixel_centres`. Move `nearest_rounds_a_half_up` to source_pos/tests.rs with one more row: (-0.25, 1.0) reads 30.

- [ ] **LRA-9, LRA-10: The blot copies `fit_column`, and asks its caller for a channel count it holds.** *dup*
  - **Where:** crates/lumos/src/registration/resample/blot.rs:112 (`read`), 170-208 (`fit`, `fit_exact`), 224-230 (tests); crates/lumos/src/drizzle/outlier_mask.rs:79 and its `read` call; crates/lumos/src/scratch_pool/mod.rs:75
  - **Defect:** `fit_exact` is the same `reserve_exact` and `resize` as `fit_column`, and every caller passes the type's default. `read`'s count is `stack.channel_count()` of the stack the `Blot` was built from.
  - **Who meets it:** whoever calls the blot; a wrong count leaves a channel at 0 in release
  - **Target:** `BlotRows::fit` calls `scratch_pool::fit_column`; `fit_exact` goes, and its reason (the plan counts exact bytes) stays on `fit_column`. `pub(crate) fn read(&self, rows: Range<usize>, out: &mut BlotRows)`, the count from a new `pub(super) const fn channel_count(&self) -> usize` on `FrameSampler`. Existing blot tests cover it.

- [ ] **LRA-12: The ringing floor takes a scalar minimum of eight lanes where one compare usually settles it.** *perf, cost*
  - **Where:** crates/lumos/src/registration/resample/ringing_floor.rs:67
  - **Defect:** `lanes_lt` and `to_bitmask` exist in `simd`. A lane below `value` means the result is `value`; equal, infinite and NaN cases still reach the fold, so the bits are the same.
  - **Who meets it:** every default (Lanczos-3, floored) warp, each channel of each pixel; the gain is not measured
  - **Target:** before the fold, `if least.lanes_lt(isa.splat_f32(value)).to_bitmask() != 0 { return value; }`. Existing tests hold the bits per tier. Keep it only if `cargo bench-all -- 'integration/warp/lanczos3'`, A/B and repeated, gains more than the 6 to 10 % noise PERF.md records; otherwise drop it and note the result there.

- [ ] **LTI3, LTI4: Benches rebuild their input for every criterion sample, or build it even when the filter skips them.** *io, cost*
  - **Where:** policy crates/lumos/src/bench/mod.rs:12-13. Files: crates/lumos/src/pipeline/bench.rs:181, crates/lumos/src/calibration/bench.rs:63, crates/lumos/src/combine/stack_config/bench.rs:24, crates/lumos/src/drizzle/bench.rs:86. Frames: crates/lumos/src/pipeline/bench.rs:67, 107; crates/lumos/src/drizzle/accumulator/bench.rs:104; crates/lumos/src/registration/resample/bench.rs:35, 46, 64; crates/lumos/src/star_detection/bg/bench.rs:17, labeling/bench.rs:16, star_detector/bench.rs:17; crates/lumos/src/calibration/bench.rs:43, cosmic_ray/bench.rs:26, prepared_flat/bench.rs:19; crates/lumos/src/io/fits/decode/bench.rs:24, 33, 42; crates/lumos/src/io/raw/bench.rs:39; crates/lumos/src/frame_store/bench.rs:30, 45; crates/lumos/src/frame/frame_stats/bench.rs:23-38; crates/lumos/src/image/cfa/demosaic/bench.rs:37. Eager: crates/lumos/src/bit_buffer2/bench.rs:23, crates/lumos/src/math/wavelet/bench.rs:34, crates/lumos/src/math/lstsq/bench.rs:21
  - **Defect:** criterion 0.8.2 `src/routine.rs`: `bench` calls the closure once per sample and `warm_up` at least once; `Scale::Millis` and `Slow` take 10 samples (crates/common/src/bench.rs:45, 63). `keep_cache` is off in all four file benches, so sharing the files does not turn a decode into a cache hit: the measured work stays the same.
  - **Who meets it:** whoever runs `cargo bench-all`: the end-to-end group renders and writes 12 lights of 24 MP at least 11 times a case, about 13 GB in all; the time saved is not measured
  - **Target:** one `OnceCell` per distinct input, declared in the loop that goes over the fields (so one field's frames drop before the next's), filled in the `bench_function` closure; only what an iteration changes is built per call. The policy reads: "A bench builds its input once, in a `OnceCell` its `bench_function` closure fills: criterion calls the closure for every sample, and a filter that skips the bench skips the setup." The three eager benches take the same form. Measure the wall time of `'integration/pipeline/calibrate_align_stack'` and `'atomic/drizzle/accumulate'` before and after.
  - **Needs:** LRA-5 for the `park` bench

- [ ] **LTI9: Two memory-budget tests run each case twice, and one of them not in a fresh process.** *test, cost*
  - **Where:** crates/lumos/tests/memory_budget/registered.rs:153-181, 189-217
  - **Defect:** `common::internals::alone` starts a child that runs the whole test function, where each `alone` runs its body; the loop around it therefore runs both cases in both children.
  - **Who meets it:** every `cargo gate-test`: four runs for two cases, 0.397 s and 0.430 s
  - **Target:** `alone(|| for (label, budget, spilled) in [...] { ... })`, as `a_flat_divided_run_stays_within_its_budget` in the same file does. Same assertions.

- [ ] **LTI7: `fetch-test-data.sh --force` deletes the dataset before it knows it can replace it.** *bug, data loss*
  - **Where:** crates/lumos/scripts/fetch-test-data.sh:33-60
  - **Defect:** read: `rm -rf "$DATASET"` runs before the search for a tool, the download and the unpack.
  - **Who meets it:** a developer running `--force` with no 7-Zip, no network or a broken archive; an interrupted unpack is then taken as "already present"
  - **Target:** in this order: find the 7-Zip binary; download to `.part` and rename; unpack into a new `$ROOT/.tmp/unpack.$$`, removed by `trap ... EXIT`; check that it holds `lumos_data/`; only then remove the old folder and `mv` the new one in. Check by hand: `--force` with a `PATH` that has no 7-Zip exits 1 and leaves the folder.

- [ ] **LTI10: `usable_memory`, a reach-in for an integration test, is public in the bench module.** *structure*
  - **Where:** crates/lumos/src/bench/mod.rs:28-32; crates/lumos/src/lib.rs:252; crates/lumos/tests/memory_budget/budget.rs:33
  - **Defect:** its one caller is the integration test; the rule gives a crate one gated `pub mod internals` and one gated `pub mod bench`.
  - **Who meets it:** readers of lumos's gated surface
  - **Target:** `pub mod internals` in lib.rs, with `pub fn usable_memory(available: u64) -> u64` in it; everything else there stays `pub(crate)`. The test calls `lumos::internals::usable_memory`.

- [ ] **LTI13: Debug images are written by two routes, one through a dev-dependency nothing else in the crate uses.** *dup*
  - **Where:** crates/lumos/src/internals/visual/mod.rs:16, 113-232, 236-268; crates/lumos/src/star_detection/tests/real_data.rs:181-188; crates/lumos/Cargo.toml:45
  - **Defect:** `mono_to_rgb`, `save_image` and `raster::write_image` (crates/lumos/src/io/raster.rs:157) already do what `to_mono` and `write_png` do; the two round differently, as `(v * 255.0) as u8` truncates. Nothing else in lumos names the `image` crate.
  - **Who meets it:** whoever reads or adds a debug image
  - **Target:** `save(pixels, name, tone)` is `save_image(mono_to_rgb(pixels, tone), name)`, with no route of its own. `save_mask` builds an `InterleavedImage` of `MONO_U8`, `labels_to_rgb` returns one of `RGB_U8`, and both go through `raster::write_image`; `save_rgb` goes, as its one caller calls `save_image`. Delete `to_mono`, `mask_to_mono` and `write_png`, and the `image` dev-dependency. The tone map tests assert `ToneMap::apply`'s f32 values, not truncated bytes.

- [ ] **LTI14: `bits` and `conditions` are copied between test files.** *dup*
  - **Where:** crates/lumos/src/stack_product/fits/tests.rs:146; crates/lumos/src/registration/resample/frame_sampler/tests.rs:562; crates/lumos/src/image_ops/ml/backend/tests.rs:286; crates/lumos/src/frame/capture_conditions/tests.rs:3; crates/lumos/src/calibration/dark_match/tests.rs:4
  - **Defect:** the three equal `internals::assertions::bits` (crates/lumos/src/internals/assertions.rs:15); the two `conditions` are the same nine lines. The other `bits` in the crate take other types and stay.
  - **Who meets it:** test readers; do it when one of the files is open
  - **Target:** import `assertions::bits`; one `CaptureConditions::of(exposure_time: Option<f64>, ccd_temp: Option<f64>) -> Self` in a `#[cfg(test)] pub(crate) mod internals` at the end of capture_conditions.

## Batch 19: Error causes and texts

Files: `common`: `clippy.toml`, `platform`; `darkroom`: `core/edit`, `core/io`, `core/open_document`, `core/worker_bridge`, `gui/app`, `gui/main_window`, `gui/pane`, `gui/state`; `imaginarium`: `interleaved/interleaved_image`, `ops/blend`; `libraw`: `error.rs`; `lumos`: `bit_buffer2`, `calibration`, `combine`, `drizzle/accumulator`, `internals/synthetic`, `io`, `math/statistics`, `pipeline`, `registration`, `stack_product/fits`, `star_detection/centroid`, `star_detection/deblend`, `star_detection/star_detector`, `star_detection/tests`; `scenarium`: `exec/cache`, `exec/engine`, `exec/executor`, `exec/report`, `exec/resolve`, `graph`, `worker`; `simd`: `lib.rs`, `math.rs`.

Comments and messages, but for XDU-4. A line that an earlier batch rewrote is skipped here.

- [ ] **XDU-4, SCG-8, LDP2, LIO8: Twenty-one error variants in four crates name their cause in `Display` and not in `source`.** *api*
  - **Where:** crates/lumos/src/pipeline/error.rs:81-92 (6); crates/lumos/src/stack_product/fits/error.rs:54; crates/lumos/src/io/error.rs:42, 108, 153; crates/lumos/src/io/fits/error.rs:32, 36, 55, 269, 566; crates/scenarium/src/graph/error.rs:117, 138, 143; crates/darkroom/src/core/edit/error.rs:64, 84, 90; crates/libraw/src/error.rs:18, 21, 38, 70; crates/darkroom/src/core/open_document/mod.rs:246-248, 264-266
  - **Defect:** found by a script over every `#[error]` and every `Display` type. In eight of them the cause type implements `Display` alone: `LoadError::Refused`, `RasterLoadError::Refused`, `FitsLoadError::{Refused, Scientific}`, `FitsRefusal::XTransPattern` (it formats an `XTransPatternError` by hand), `LibrawError::{Open, Unpack, Process}`. `ProductRefusal`, the twin of `FitsRefusal`, is an `Error`; `nix::Errno` is one too ([docs](https://docs.rs/nix/latest/nix/errno/enum.Errno.html)), so a code enum as a source is ordinary.
    Two sites would lose text: open_document/mod.rs:247 and :265 panic with a bare `{malformed}`. All other non-test prints of these types go through `ErrorChain` (GUI status, tracing's `record_error`, the compile's panic) or `{:?}`, which keeps the cause.
    Not in the plan, each for a stated reason: `DriverError::Locate` (its doc: the variant restates the error, which is no cause under it); `EveryModelFailed`, `CacheEviction`, `CachePrune`, `CacheFlush` (a list, which one `source` cannot return); variants with a field named `source` (thiserror takes it as the source).
  - **Who meets it:** a caller that walks `source()`; a person sees the same text, as every report goes through `ErrorChain`
  - **Target:** one rule for all: the wrapper says where, `source` says why, and a variant that adds no words is `transparent`. No message seen through `ErrorChain` changes.
    (Declared in the proposal.)
    darkroom/src/core/open_document/mod.rs, both arms: `Err(error @ IntentError::Malformed(_)) => panic!("{}", ErrorChain::new(&error))`. `IntentError::Malformed` already reads "a widget built a malformed intent", so the text and the `should_panic` of session/tests.rs:212 stay, and the words stand once.
    Tests, one assertion each beside an existing one: `source()` downcasts to the cause type, and the chain equals today's text:
    - lumos/tests/public_api.rs:288: `pipeline_error.source().unwrap().source()` is the `InvalidConfigField` of field `sigma_threshold`; the string pinned there stays.
    - `a_product_edited_out_of_its_format_is_refused`: for the `Refused` arm, `error.source()` is the `ProductRefusal`, and `error.to_string()` is the path alone.
    - lumos/src/io/error.rs tests: `ErrorChain` of `ImageError::new(Path::new("/a.cr2"), ScientificRefusal::CameraRaw)` = "failed to load '/a.cr2': refused as scientific input: camera RAW must be loaded as CfaImage and calibrated before demosaicing"; `ErrorChain` of `FitsRefusal::XTransPattern(XTransPatternError::ColorCounts { actual: [7, 21, 8] })` = "the X-Trans pattern: invalid X-Trans color counts: expected [8, 20, 8], got [7, 21, 8]".
    - scenarium graph_set/tests.rs:434: the inner error's `source()` is `Unresolved::NoInterface`.
    - darkroom graph_intent/tests.rs:1959: `ErrorChain` of the expected `Rejected` ends in ": " and `BindingRejection::WiredConstOnly`'s own text.
    - libraw/src/error.rs, new: `ErrorChain::new(&LibrawError::Open(LibrawCode::FileUnsupported))` = "LibRaw could not open the file: unsupported file format".

- [ ] **COM8: Common's clippy.toml drifted from the workspace's, and the lock bans of both send the reader to a module that does not exist.** *docs*
  - **Where:** crates/common/clippy.toml:1-3, 43-55; clippy.toml:134-147, 215, 236
  - **Defect:** diffed both. Missing in common: `avoid-breaking-exported-api = false`, and also `large-error-threshold = 288`. `rg` finds no `sync` module; the traits are `MutexExt` and `CondvarExt` in `mutex_ext`.
  - **Who meets it:** whoever trips a lock ban, and any lint that skips exported items in `common`
  - **Target:** add `avoid-breaking-exported-api = false` to common. Leave `large-error-threshold` out, as its reason is `ProgramId`, which common does not have, and say so in the header: "...the same as the workspace's, but for `large-error-threshold`, which is scenarium's". Reasons read "lock through `common::MutexExt`, which panics on a poisoned lock" and, for `Condvar`, "wait through `common::CondvarExt`, ..."; `crate::` in common's file; the comment above them likewise. Then `cargo gate-lint`: each new warning in common is a real one, fixed in the same change.

- [ ] **COM9: Two platform docs state the opposite of the code.** *docs*
  - **Where:** crates/common/src/platform/mod.rs:144-145, 362-364
  - **Defect:** windows.rs:464 is `true`, unix.rs:100 `false`; the doc says "nor on Windows". scenarium's `MemoryProbe` (executor/mod.rs:116) reads `available` many times a run.
  - **Who meets it:** a reader of `ScratchFile::KEEPS_NAME` or `SystemMemory::available`
  - **Target:** `KEEPS_NAME`: "Whether a scratch file keeps its name in its directory while open: on Windows, which deletes it as its last handle closes; not on Unix, which unlinks it at creation." `available`: "The memory this process can allocate now."

- [ ] **DAS15: Four comments no longer match the code.** *docs*
  - **Where:** crates/darkroom/src/gui/app/quit_flag.rs:7-8; crates/darkroom/src/gui/state/preview_store/error.rs:11-12; crates/darkroom/src/gui/main_window/dock_panes.rs:267; crates/darkroom/src/gui/app/mod.rs:106; crates/darkroom/src/gui/state/memory_sampler.rs:1; crates/darkroom/src/gui/app/session/internals.rs:105
  - **Defect:** each read. A title-bar close with unsaved edits holds `PendingTransition::Quit`, whose answer calls `quit()` and raises the flag. The cell's word is "Memory".
  - **Who meets it:** a reader of the code
  - **Target:** quit_flag: "Raised once when the editor quits: File ▸ Quit, the shortcut, or a title-bar close whose unsaved-changes prompt was answered; a title-bar close with nothing to ask leaves it lowered." error.rs: drop the line "once and reported the same way from then on.". dock_panes: pane "Main". The other three: "Memory" for `MEM`.

- [ ] **DCO18: `saved_paths` cites a decision under a title AGENTS.md does not have.** *docs*
  - **Where:** crates/darkroom/src/core/io/document/saved_paths.rs:3-4
  - **Defect:** "Paths in a document" occurs nowhere but in this comment.
  - **Who meets it:** a reader of the module
  - **Target:** cite `crates/darkroom/AGENTS.md`, "Paths are absolute in memory and relative inside the document's folder in the file".

- [ ] **DGE12: Six comments say what the code no longer does.** *docs*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/mod.rs:53-54; crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:44; crates/darkroom/src/gui/pane/graph_ui/gesture/preview_drag/tests.rs:39; crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/mod.rs:2; crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs:51; crates/darkroom/src/gui/pane/graph_ui/gesture/breaker_ui/tests.rs:119-125 and the next test; crates/darkroom/src/gui/pane/graph_ui/gesture/selection_ui/tests.rs:85-86
  - **Defect:** `MainWindow::graph_panes` holds one `GraphUi` per open graph. The method is `PortLayer::started_drag`. AGENTS.md titles the decision "The tie line is Shift+RMB-drag". `CameraGesture` holds the pan alone. gesture/segments.rs:3-9 is half-open and its test covers the shared point. selection_ui/mod.rs:81 opens at the press.
  - **Who meets it:** none; readers of the code
  - **Target:** mod.rs: "One per graph a tab shows; two can be on screen, so what one key or pointer does across panes is `MainWindow`'s." Others: name `started_drag`; the right title; "a pan drag's latch". Drop the 3 px offsets in the two breaker tests with their comment. The band test's two steps become one `drag_to`, with its comment gone.
  - **Needs:** DGE4 (same premise)

- [ ] **DND10: The comment on an unbound input's double-click says a boundary port seeds no constant and is renamed there; it seeds one and nothing renames.** *docs*
  - **Where:** crates/darkroom/src/gui/pane/graph_ui/node_ui/port_row/mod.rs:318-319
  - **Defect:** crates/scenarium/src/graph/interface.rs:105-118 declares the `Outputs` node's inputs with `InputDecl::optional` and no default; `InputCtx::default` (gui/graph_ctx/input_ctx.rs:113) then gives the type's zero, so the arm pushes a `SetInput`.
  - **Who meets it:** none; readers of the code
  - **Target:** delete the two comment lines; `if let Some(default)` says the rest.

- [ ] **DPW10: A test's doc comment sits on another test.** *docs*
  - **Where:** crates/darkroom/src/gui/pane/inspector.rs:730-734
  - **Defect:** "A port's dot wears its type's hue…" heads `an_instances_inspector_wears_its_compound_mark`; the dot test has no comment.
  - **Who meets it:** none; readers of the code
  - **Target:** move the two lines onto `a_port_dot_wears_its_type_hue`.

- [ ] **SCG-9: Two module docs say what the code does not do.** *docs*
  - **Where:** crates/scenarium/src/graph/interface_change.rs:21-23; crates/scenarium/src/graph/graph_set/mod.rs:11
  - **Defect:** the plan copies the declarations and no graph; the linked MaterialX method is [`flattenSubgraphs`](https://materialx.org/docs/api/class_graph_element.html), and there is no `flattenCompounds`.
  - **Who meets it:** a reader of the module
  - **Target:** interface_change.rs: "The plan reads the graphs under a copy of the declarations with the new interface, so the one admission rule decides what goes." graph_set/mod.rs: `NodeGraph::flattenSubgraphs`, same link.

- [ ] **SCA7, SCE-8: Comments describe a digest of `None`, a missing implementation, a probe that deletes, and drops only after a run, none of which exist.** *docs*
  - **Where:** crates/scenarium/src/exec/engine/tests/cache_persistence/blob_recovery.rs:132-137; crates/scenarium/src/exec/cache/runtime_cache/mod.rs:497-499; crates/scenarium/src/exec/resolve/mod.rs:19-26; crates/scenarium/src/exec/executor/mod.rs:64 and the `Err(error)` arm of `needs_invoke` ("its digest stays `None`"); crates/scenarium/src/exec/report/node_status.rs:19-20; crates/darkroom/src/gui/state/run_state/run_outcome.rs:12; crates/scenarium/src/exec/engine/mod.rs:50; crates/scenarium/src/worker/protocol.rs:59; crates/darkroom/src/core/worker_bridge/mod.rs:143; crates/darkroom/src/core/io/preferences/memory_headroom.rs:5
  - **Defect:** `BlobTarget::covers_demand` deletes nothing and `StorePolicy::KnownMiss` replaces the file; `ExecNode::lambda` is not optional and `RunError` has no such case; `Executor::run` calls `relieve` between nodes as well as at the end.
  - **Who meets it:** whoever reads these modules
  - **Target:** blob_recovery: "the probe refuses the blob, so the node recomputes and its write, made on a known miss, replaces the file". `None` becomes `Stamp::Deferred` in the three places. The "no implementation" and "missing lambdas" phrases go. "After each run" becomes "during and after each run" in the four headroom docs.

- [ ] **IMG11: `without_alpha` claims to be the only conversion that loses data.** *docs*
  - **Where:** crates/imaginarium/src/interleaved/interleaved_image/mod.rs:81-98
  - **Defect:** `convert(RGB_U8)` on an RGBA image drops alpha the same way, `convert(MONO_*)` drops color, and a narrower sample drops precision; `convert` has no doc.
  - **Who meets it:** library API only
  - **Target:** `convert`: "This image in `color_format`: a format without alpha drops it, a mono one keeps the luma alone, a narrower sample rounds." `without_alpha`: "This image with its alpha channel dropped, in the same sample type; one without alpha is itself."

- [ ] **SIM5: `ASINH_LOG_FROM` is public for a doc link alone.** *api*
  - **Where:** crates/simd/src/lib.rs:61; crates/simd/src/math.rs:106, 248
  - **Defect:** read by math.rs and simd's own tests, no other crate.
  - **Who meets it:** maintainers
  - **Target:** `pub(crate) const ASINH_LOG_FROM`, out of the `pub use`; `asinh_f32`'s public doc says "past 2¹²" instead of the link.
  - **Needs:** SIM1 (same doc)

- [ ] **SIM6: A module doc names `div_scale`, renamed to `Isa::div_full_scale`.** *docs*
  - **Where:** crates/imaginarium/src/ops/blend/cpu/blend_row.rs:4
  - **Defect:** crates/simd/src/isa.rs:109 is `div_full_scale`; `div_scale` occurs nowhere else in code.
  - **Who meets it:** maintainers
  - **Target:** "Exact `Isa::div_full_scale` measured 1.00-1.16× slower …".
  - **Needs:** LEN12 (same file)

- [ ] **LSA10: Five doc or printed texts of the star fits and the detection result say what the code no longer does.** *docs*
  - **Where:** crates/lumos/src/star_detection/centroid/profile_fit.rs:9, crates/lumos/src/star_detection/centroid/moffat_fit/mod.rs:52-53, :113, :120, crates/lumos/src/star_detection/centroid/gaussian_fit/mod.rs:93, :97, crates/lumos/src/star_detection/star_detector/detection_result.rs:35-39, crates/lumos/src/star_detection/tests/real_data.rs:254
  - **Defect:** the orders quoted (7 and 11) are those of a tolerance of 2^-25, while the code uses `PIXEL_MEAN_TOLERANCE` = 1e-4, for which a script gives 5, 7 and 6.
  - **Who meets it:** whoever reads the code
  - **Target:** profile_fit: the sigma is the sandwich covariance's. moffat_fit: name `PIXEL_MEAN_TOLERANCE`, not 2^-25. Both fits: drop the order figures from docs and `expect` texts, saying only that the order is the least that meets the tolerance. detection_result: the medians are of the unsaturated stars, `None` when there is none. real_data: drop "PR1" from the printed line.

- [ ] **LSB8: Two comments state a cell size and a padding rule the code does not follow.** *docs*
  - **Where:** crates/lumos/src/star_detection/deblend/assignment.rs:33-34, crates/lumos/src/bit_buffer2/tests.rs:~68 and ~165
  - **Defect:** the cell side is floored twice; `BitBuffer2` keeps its padding clear, the reverse of what the test comments say.
  - **Who meets it:** whoever reads them
  - **Target:** "cells of side floor(sqrt(floor(area / peaks))), at least 1, about one peak each"; delete the sentences that say a filled buffer has its padding set.

- [ ] **LCA-7: Three doc comments state what the code does not do.** *docs*
  - **Where:** crates/lumos/src/calibration/master_role.rs:73-76; crates/lumos/src/calibration/calibration_masters/mod.rs:359-362; crates/lumos/src/calibration/cosmic_ray/cosmic_ray_detector.rs:60-62
  - **Defect:** `StackConfig::flat()` is `Combine::winsorized(3.0)` (`combine/stack_config/mod.rs:109`). `CfaImage::cfa_type()` is a plain `CfaType`, so no "missing CFA metadata" error exists. `NoiseModel::resolve` also returns `UnknownPedestal`. A fourth of the kind, found on the way: `crates/lumos/AGENTS.md:109` says a saturation level is "written to `SATURATE`", and no writer of that card exists in `io/fits` (grep).
  - **Who meets it:** readers of the calibration code
  - **Target:** "Every role is a Winsorized mean, flats after a multiplicative normalization."; the clause "the light or any stored master is missing CFA metadata" dropped; "or when the parametric noise model needs an ADC step or a pedestal the frame does not record"; and "read from `SATURATE`" in `AGENTS.md`.

- [ ] **LRA-14: The sampler's module doc leaves out one of the two places where quality is zero.** *docs*
  - **Where:** crates/lumos/src/registration/resample/frame_sampler/mod.rs:11
  - **Defect:** `a_block_of_nulls_wider_than_the_kernel_leaves_no_support_at_all` asserts zero inside the footprint.
  - **Who meets it:** readers of `FrameSampler`
  - **Target:** "Both are zero together, exactly where the sample has no data: outside the source footprint, or over excluded pixels alone."

- [ ] **LRB-5: Four comments state the opposite of the code.** *docs*
  - **Where:** crates/lumos/src/registration/registration_config/mod.rs:93; crates/lumos/src/registration/reference_catalog.rs:131; crates/lumos/src/registration/tests/input.rs:12; crates/lumos/src/registration/bench.rs:129, 153; crates/lumos/src/registration/final_fit/bench.rs:1-2
  - **Defect:** the default is `WithSip(Auto, SipConfig::default())`, which `config_default_values` asserts; `flux` ranks stars and `saturated` leaves them out; no precise preset adds a correction.
  - **Who meets it:** readers of the public registration settings
  - **Target:** "Default: `Auto`, with a SIP correction of up to the fourth order among its candidates."; "`flux` only ranks the stars and `saturated` only leaves them out, so neither is checked."; delete the comment in input.rs; "the default's SIP correction" in the benches.

- [ ] **LTI8: The gallery's documented command runs no test.** *docs*
  - **Where:** crates/lumos/src/internals/synthetic/gallery.rs:1-6, 31, 489-490
  - **Defect:** `mod internals` is behind the `internals` feature (crates/lumos/src/lib.rs:252), which the documented `cargo test` does not turn on; `save` then needs `DARKROOM_TEST_OUTPUT`.
  - **Who meets it:** whoever wants the gallery's images
  - **Target:** the header gives `DARKROOM_TEST_OUTPUT=1 cargo gate-test gallery -- --ignored --nocapture`; delete `gallery_print_output_dir`; `save` prints the path it returns.

- [ ] **LKA-8: Three comments of the combine name what is not there.** *docs*
  - **Where:** crates/lumos/src/combine/stack_config/mod.rs:123; crates/lumos/src/combine/measured_set/frame_weights/tests.rs:227; crates/lumos/src/combine/error.rs:55-56
  - **Defect:** the field of `StackProduct` is `inverse_variance`; no `SmallN::none` exists in the crate; `UnknownGain` reports `idx`, not frame 0.
  - **Who meets it:** readers of the code
  - **Target:** "`inverse_variance` is present for mean output and absent for median output"; "so `small_n: None` and a minimum of 2 survivors"; "`idx` is the first frame that states none".

- [ ] **LKB5: Three doc comments on the clips state what the code does not do.** *docs*
  - **Where:** crates/lumos/src/combine/rejection/winsorized_clip_config.rs:20-22; crates/lumos/src/combine/rejection/normal_scores/mod.rs:13-16; crates/lumos/src/math/statistics/clipped_stats.rs:59-60
  - **Defect:** rejection/tests.rs:441 gives 2.3 % for the repeated estimate against 1.48 % for one clip, so 0.27 %, the Gaussian tail share, is not what repeating is worse than. AGENTS.md of lumos says 1 % defects leave 3.5 % of the samples out, so counts vary all over a stack. The clip closes survivors up over the values it dropped, so the slice is not a reordering.
  - **Who meets it:** readers of the code
  - **Target:** (1) "and clean samples are rejected more often: 2.3% where one clip rejects 1.5%, at k = 3 over ten samples". (2) "The count varies between neighbouring pixels by the samples left out, a few either way, which fall in neighbouring rows, so a row is seldom filled twice." (3) "and is overwritten: the survivors first, nothing defined after them."

- [ ] **LDP5: A comment of the accumulator names a type that does not exist.** *docs*
  - **Where:** crates/lumos/src/drizzle/accumulator/frame_source.rs:90
  - **Defect:** `StackableImage` has this one hit in `crates/`.
  - **Who meets it:** readers of the code
  - **Target:** "The channel planes, borrowed once for the frame: a lookup per deposit would be paid for every output pixel."

- [ ] **XDU-12: Doc comments and test names give sizes in KB, MB and GB.** *docs*
  - **Where:** as the table
  - **Defect:** every number recomputed; the two model files are 116 675 347 and 131 495 097 bytes.
  - **Who meets it:** whoever reads them
  - **Target:** comments, each figure recomputed, not only its unit:
    | site | from | to |
    |---|---|---|
    | crates/imaginarium/src/gpu/mod.rs:48 | 384 MB | 366 MiB (24·10⁶ × 16 B) |
    | crates/darkroom/src/gui/state/preview_store/mod.rs:289 | hundreds of MB | hundreds of MiB |
    | crates/lens/src/astro/nodes/ml.rs:157 | some 125 MB | 111 to 125 MiB |
    | crates/lumos/src/image_ops/ml/backend/mod.rs:7, 45 | ~125 MB | 111 to 125 MiB |
    | crates/lumos/src/io/raw/unpacked_raw.rs:259 | tens of MB | tens of MiB |
    | crates/lumos/src/image_ops/hdr/mod.rs:81 | ~100 MB each on a real master | 92 MiB each at 24 MP |
    | crates/lumos/src/stack_product/quality_planes.rs:6 | roughly 240 MB | 229 MiB (60·10⁶ × 4 B) |
    | crates/lumos/src/bit_buffer2/mod.rs:6-7 | 14 MB packed against 113 MB | of a 24 MP frame, 8.6 MiB packed against 68.7 MiB (3 masks) |
    | crates/lumos/src/calibration/cosmic_ray/mod.rs:57 | about 20 KB a tile | about 20 KiB a tile |
    | crates/lumos/src/combine/rejection/normal_scores/mod.rs:17 | 100 MB per worker | 95 MiB per worker (Σ n × 8 B, n ≤ 5000) |
    | crates/lumos/src/pipeline/bench.rs:145 | the 3.5 GB | the 3.2 GiB (12 × 24·10⁶ × 12 B) |
    | crates/darkroom-app/build.rs:42 | 1 MB | 1 MiB |
    | crates/lumos/src/memory/tests.rs:19, 23 and uses | `GB` (= 1024 MiB), `FRAME_96MB` (99.02 MiB) | `GIB`, `FRAME_99MIB` |
    | crates/lumos/src/memory/tests.rs:191-220 | `MB = 1_000_000`, prose in MB and GB | the module's `MIB`; the same figures as 96, 288, 504, 960, 6480, 6768, 8640 and 15 408 MiB |
    The last test's plans are sums of multiples of the unit, so its widths (7, 1) and its three verdicts hold at MiB; its own run confirms it. Kept: Linux's `kB` in common/src/platform/linux and LibRaw's `max_raw_memory_mb`, which others name.

## Batch 20: File moves alone

Files: `darkroom`: `core/document`, `core/edit`, `gui/graph_ctx`, `gui/widgets`; `lumos`: `calibration/calibration_masters`, `combine`, `frame`, `internals/synthetic`, `registration/resample`, `star_detection`; `scenarium`: `exec/executor`.

No line changes but its place and its imports; LKA-9 also adds one test case.

- [ ] **XOW-7: Two single imports close the `document` <-> `edit` cycle and the only cycle among gui's top modules.** *move*
  - **Where:** crates/darkroom/src/core/edit/edit_facts.rs:45-81, 122-163; crates/darkroom/src/core/document/mod.rs:90, 431; crates/darkroom/src/gui/widgets/format/ (20 files import it); crates/darkroom/src/gui/graph_ctx/node_ctx.rs:20
  - **Defect:** counted over shipped code, doc links left out. With `format` out of `widgets`, gui runs one way: `state`, `theme`, `frame`, `graph_ctx`, `command`, `widgets`, `pane`, `main_window`, `app`; `chip.rs` -> `command` is then no cycle. `format` itself reads `gui::path_type` alone. `load_report` -> `io::RefusedEntry` stays, as the report names what the load refused.
  - **Who meets it:** a reader of the code
  - **Target:** `core/document/touched.rs` takes `Touched`, its `BitOr`, its `reaches` and `touched_folds_to_the_one_graph_or_several`; `gui/widgets/format/` becomes `gui/format/`. Paths alone change; two commits of their own.
  - **Needs:** last, as it touches imports the others edit

- [ ] **SCE-9: `ExecFrame`, one run's per-node half, sits inside executor/mod.rs beside `Executor`.** *move*
  - **Where:** crates/scenarium/src/exec/executor/mod.rs:365-880 to crates/scenarium/src/exec/executor/exec_frame.rs
  - **Defect:** 899 lines with two major types, against the rule of one major type a file, which `node_runtime.rs` beside it follows.
  - **Who meets it:** whoever reads the run loop
  - **Target:** `exec_frame.rs` takes `ExecFrame` and its impl, `pub(super)` where `Executor::run` calls it. `RemainingOutputReads` gets its own file, `remaining_reads.rs`, as `Executor` owns it and the frame borrows it. `NodeOutcome`, `MemoryProbe`, the requests and `missing_inputs` stay in mod.rs. A pure move, after SCE-6 and SCA4, which rewrite the same functions.
  - **Needs:** SCE-6, SCA4

- [ ] **LRA-13: `WarpExtent` and `WarpSizes` live in the module whose children import them back.** *move*
  - **Where:** crates/lumos/src/registration/resample/mod.rs:81-131
  - **Defect:** five children import it from their parent; the rule is one major type a file.
  - **Who meets it:** readers of `resample`
  - **Target:** `crates/lumos/src/registration/resample/warp_extent.rs` with both types as they are, `WarpExtent`'s three fields `pub(super)`. Import lines only.
  - **Needs:** LRA-5 and LRA-6

- [ ] **LCA-9: The tests of the build, the master stack, the bundle and the component sit in `calibration_masters/tests/mod.rs`.** *move*
  - **Where:** crates/lumos/src/calibration/calibration_masters/tests/mod.rs (2681 lines): 573 and 1099-1424 (bundle), 628 (component), 1485 and 2444 (master stack), 2209, 2346 and 2390 (build)
  - **Defect:** `master_build.rs` and `master_stack.rs` hold no test module, and the one test of `bundle/mod.rs` goes with LCA-8.
  - **Who meets it:** whoever looks for the tests of those four files
  - **Target:** `bundle/tests.rs`; `master_stack/{mod.rs, tests.rs}`; `master_build/{mod.rs, tests.rs}`; an inline module in `calibration_component.rs`. The build test takes its images from `masters.masters()`, not the private fields. A pure move, the last change of the set.
  - **Needs:** LCA-3, LCA-5, LCA-6, LCA-8, LIO10

- [ ] **LKA-9: The test of `FramePlane` sits in the file of `StackError`.** *move*
  - **Where:** crates/lumos/src/combine/error.rs:219-251; crates/lumos/src/frame/frame_plane.rs
  - **Defect:** `each_plane_carries_its_own_range_and_label` exercises only `FramePlane::accepts` and its `Display`; frame_plane.rs has no test module. The test leaves `PixelWeight` out.
  - **Who meets it:** readers of the code
  - **Target:** move it to a `#[cfg(test)] mod tests` at the end of frame/frame_plane.rs, and add `FramePlane::PixelWeight`: label "pixel weight map", accepts 0.0 and 2.0, refuses -0.1 and NaN.

- [ ] **LTI11: `Star`'s test builder sits in the product file behind its own `expect(dead_code)`.** *move*
  - **Where:** crates/lumos/src/star_detection/star.rs:56-137 to crates/lumos/src/internals/synthetic/stars.rs
  - **Defect:** the rule allows one `expect(dead_code)`, on the fixture tree's root; the block reads no private, as every field of `Star` is `pub`.
  - **Who meets it:** readers of `Star`
  - **Target:** the `impl Star` block moves whole into a new crates/lumos/src/internals/synthetic/stars.rs (one `mod` line in synthetic/mod.rs), without the attribute. Inherent methods need no import, so no caller changes.

## Batch 21: Renames alone

Files: `darkroom`: `core/edit`, `gui/pane`; `lumos`: `bg_mesh/color_mesh`, `calibration`, `combine`, `frame`, `image`, `ingest`, `io/fits`, `noise`, `pipeline`, `scratch_pool`.

No behavior changes.

- [ ] **LSB7: `ColorMesh` names the two rows it interpolates between the wrong way round.** *rename*
  - **Where:** crates/lumos/src/bg_mesh/color_mesh/mod.rs:86-89
  - **Defect:** the figure is right; the names say upper for the lower row's value.
  - **Who meets it:** whoever reads it
  - **Target:** `let (top, bottom) = (..row.lower.., ..row.upper..); top + row.fraction * (bottom - top)`, keeping the two expressions as they are. No test.

- [ ] **XDU-11: A log field named `budget_mb` holds MiB.** *rename*
  - **Where:** crates/lumos/src/pipeline/align_stack_run.rs:145, 441; crates/lumos/src/combine/stored_set/loader/mod.rs:95
  - **Defect:** each is `budget.usable() / (1024 * 1024)`; AGENTS.md "Names": bytes are KiB, MiB and GiB. No test or script reads the field.
  - **Who meets it:** whoever reads the log of a stack: the figure is a MiB count under an MB name, 4.9 % apart
  - **Target:** `budget_mib` at the three sites. No test: log text.
  - **Needs:** land with XDU-12

- [ ] **XDU-13: Type names that break the fixed short forms or use the refused "dimension".** *rename*
  - **Where:** crates/lumos/src/image/error.rs:64; crates/lumos/src/combine/error.rs:70-71; crates/lumos/src/calibration/error.rs:107; crates/lumos/src/ingest/error.rs:29; crates/lumos/src/combine/normalization/background_fit.rs; crates/lumos/src/frame/frame_norm.rs; crates/lumos/src/combine/sample_lanes.rs; crates/lumos/src/scratch_pool/mod.rs:75; crates/lumos/src/noise/binned_samples.rs:52; crates/lumos/src/io/fits/decode/plan.rs:42; crates/darkroom/src/core/edit/step/set_positions.rs; crates/darkroom/src/core/edit/step/graph_step.rs:26; crates/darkroom/src/core/edit/error.rs:116; crates/darkroom/src/gui/pane/reference.rs:16; and their users, about 40 files
  - **Defect:** `Direction` stays. `dir` is the short form of *directory*: commit a7030e27e, which wrote the rule, renames `directory`→`dir`, and the code has `PathType::Dir`, `TempDir`, `output_dir`. `enum Dir { Forward, Backward }` would read as a folder. The rest hold: ff0fc2e17 states background→bg and column→col "in every name, with their modules and files". Undo steps are bitcode in memory (undo_history/mod.rs), so no variant name is saved. `FitsHduDescription`, `COLUMN_MAX_WIDTH` and `fit_column` break the same rule.
  - **Who meets it:** whoever reads or searches the names
  - **Target:** each with the fields and methods declared in the same item, as half a rename leaves two words in one file:
    - `FrameDimensionMismatch` → `FrameDescMismatch`; `AdmissionError::DimensionMismatch` → `FrameDesc`; `StackError::PlaneDimensionMismatch` → `PlaneSizeMismatch`, its text "{plane} size of frame {idx} does not match: expected {expected}, got {actual}"; `CalibrationError::DimensionMismatch` → `SizeMismatch`
    - `BackgroundFit` → `BgFit`, `background_fit.rs` → `bg_fit.rs`, `FitScratch::background` → `bg_fit`; `BackgroundMatch` → `BgMatch`, the `background` fields of `SlotNorm` and `RowNorm` and `PointNorm::background` → `bg`
    - `PixelColumn` → `PixelCol`, `SampleLanes::{columns, columns_mut}` → `{cols, cols_mut}`, `scratch_pool::fit_column` → `fit_col`; `SampleColumns` → `SampleCols`; `FitsHduDescription` → `FitsHduDesc`; `COLUMN_MAX_WIDTH` → `COL_MAX_WIDTH`
    - `SetPositions` → `SetPoss`, `set_positions.rs` → `set_poss.rs`, `GraphStep::Positions` → `Poss`; `MalformedIntent::RouteIndexOutOfRange` → `RouteIdxOutOfRange`
    Left: `Direction`, `DarkCurrent`, `BACKGROUND_WAIT` (background work, another meaning), `Index` impls. Tests only follow; the one that pins `PlaneDimensionMismatch`'s text, if any, takes the new one.
  - **Needs:** land last in its files, after LKB's and LCA's changes to normalization and calibration, so it does not collide

## Looked at and refused

So that nobody raises them again without new evidence:

- **Reading only the outputs a run asked for from a cache blob** (`exec/cache/disk_store/format`). A
  later, wider demand would read the blob a second time, and a memory saving that adds a read is not
  one.
- **A decode cache that falls back when it does not fit the disk** (`lumos/src/frame_store`). The
  caller asked for the cache by name and gets a clear error before the first decode; no node asks yet.
- **Fallible conversions in place of the two `From` impls that panic past the side limit**
  (`lumos/src/image`). Both are documented contract checks, and neither loses data.
- **Starting each pixel's SIP inverse from its neighbour's root** (`registration/warp_transform`).
  At best 0.05 s a light, and near a fold it can reach another root than the drizzle's own inverse.
- **Saving off the frame.** A save would need a dirty flag against a moving document and a quit that
  waits, on the one path that must never lose work. DCO10 makes it cheap instead.
- **An upper limit on the debounce of Watch Directory.** It would fire on half-written files; the
  node's text says so instead (XOW-8).
