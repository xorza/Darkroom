# Review: `crates/`

Every crate of the workspace at `084805798`, about 334,000 lines, tests included. The submodules were read only
where a crate depends on them. The review was reading and hand traces, with the arithmetic of the numeric
findings replayed apart from the code, and the runs listed under [Runs made](#runs-made). A finding that no
run is named for was not reproduced in the running app.

- [Part 1: Proposal](#part-1-proposal): the causes, the target and the decisions; nothing waits for an answer
- [Part 2: Plan](#part-2-plan): 56 batches, 331 items

An ID such as `PAN-1` names one item of the plan, and an ID in a cause or a decision points there. Severity in this
document is one word: a *crash*, a *wrong result* or a *loss* is what a person can meet with ordinary input.

# Part 1: Proposal

The shape of the workspace is right and stays: crates depend one way, ownership is a tree, each shared handle but
three has a reason that holds, and no lock or thread was found wrong. The defects sit where a value crosses a
border and leaves something behind: its unit, its owner, who asked for it, how it was measured. The target moves no
layer. It adds some twenty small types and removes about as many.

## Root causes

Ordered by what they cost a person who uses the editor.

1. **A field's draft is invisible outside the field.** Commands, the close button and the desktop act on the
   document before a half-typed value is in it. Save writes the old value and reads as saved, Run runs it, and Quit,
   New, Open and Close Tab lose the text unasked. (PAN-1, VSE-1, VSE-2, VSE-4)
2. **A number is taken over without its unit.** Hyperbolic Stretch has Siril's range 0 to 10 and not its exponential,
   so no setting reaches the stretch the same number gives there. (OPS-1, LNA-4)
3. **LibRaw's input ends without telling anyone.** A copy that stopped halfway loads as a whole raw, its lost rows
   repeated or all ones, and enters a master or a stack as measurements. (RAW-1, RAW-3, RAW-7, VRW-1, RAW-2, TSL-4)
4. **What a sample is worth is decided at each place that reads it.** The scale of float files, their saturation
   level, the pair gain of two frames and the pixel size after a change of grid each have several rules. A master
   subtracts nothing, clipped stars pass as sound, and a light's color shifts in the stack. (FIT-1, SCI-1, FIT-4,
   SCI-2, LIO-1, VFI-1, VFI-2, VFI-3, LNA-6, CMB-1, CMB-2, DRZ-2, SCI-3, VDZ-1, SCI-4, SCI-5, RAW-4, RAW-6)
5. **A pixel that is not there is mixed in as if it were.** Transparent pixels darken the rim of every turned
   picture, and pixels no frame reached bleed into denoised and contrast-stretched skies. (IMO-1, IMO-2, OPS-2,
   OPS-3, IMG-1)
6. **A gate lets through what a later assert refuses.** Nested empty compounds, an infinite constant, a far-off view, a
   repeated port id, a wired Display, a set of frames that do not relate: each ends the session. (SCS-1, THM-1,
   PNC-3, CNV-4, PNC-9, SDL-3, SGR-1, PNC-7, CMB-3, VCO-1, GES-2)
7. **A copy outlives what it was copied from.** An interface keeps its own list of a preset's picks, a leftover
   constant its old port number, a clip its own list of what travels. So a project loads clean and its run panics, a
   locked compound pastes unlocked, and a second paste makes a second compound with an empty Save path. (SDL-1,
   PNC-5, SCS-2, DOC-1, DOC-2, USE-1, SDL-2, PNC-6, EDT-1, RGS-1, RGS-2)
8. **A run's result is kept by place and does not say what ran there.** A replaced node shows the old one's status or
   missing port, and an agent's state call panics. (THM-2, PNC-4, VED-1)
9. **Work is tied to the wrong lifetime.** A flush merged behind a busy worker is dropped by a clear, and a file that
   landed in a watched folder is forgotten when an edit restarts the loop. (SWK-1, VWK-2, SWK-2, LNI-1, VWK-1)
10. **The worker does not say who asked, and the editor does not say that nothing is left to refresh.** Run is refused
    or cancels while only a refresh runs, and an event loop goes on with the old graph. (DST-1, USE-4, DST-2, USE-3,
    DST-3)
11. **What the cache believes is narrower, or older, than what is true.** After Save As a kept stack is never written
    to the new folder, Clear cache is undone by a twin, unticked blobs stay on disk, and dead values hold the memory
    the next stack plans on. (SCA-1, SCA-3, SCA-4, SEN-1, SEN-2, SEN-3, STO-3)
12. **A file's identity has two constructors that disagree, and a version is raised by nobody.** On Windows an edited
    file is served from the cache; on Unix a remounted drive recomputes everything; a changed decode keeps old
    masters valid. (SCA-2, CIO-1, PER-1, PER-2, VEN-1, VFI-4, CAL-3)
13. **A save makes a new file and carries over the mode alone, and looks for another program's change too early.**
    Tags, sharing rules and the creation date go; some shares take no save; a save made during the sync is lost.
    (CIO-2, CIO-3, CIO-4, VFS-1, DIO-2, DIO-3, DIO-6, DIO-1, PAN-5)
14. **A failure or a fallback goes to the log, or behind another message.** A lost recovery copy, an unwatched library, a
    failed export after Quit, ghosts a paste made, a stack too short to reject anything: none is said on screen.
    (PNC-2, PNC-10, PNC-11, PNC-12, PNC-13, DIO-4, DIO-5, DIO-7, RGD-1, USE-6, APP-1, LNA-2, LNA-5,
    LNI-3, LNI-5)
15. **The canvas does not know which definition its geometry was laid out for, nor what the pointer holds.** Wires hang
    off their ports, a zoom command is undone by a held drag, a second button acts beside a gesture. (CNV-1, CNV-2,
    CNV-3, GES-1, GES-3, GES-4, GES-5, GES-6, VCN-1, VCN-2)
16. **A file's header is trusted past what it is checked for.** Some TIFFs load with shifted colors or a gray lower
    half, and a small damaged file can abort the editor. (IMC-1, IMC-2, IMC-3, PNC-1, VIM-1, FIT-3, CAL-2, IMG-2, LNA-1)
17. **A noise is read without what it was measured with.** A fit that used up its pairs states too little noise and a
    lens that is not there bends the frame; a σ of 0 takes all the weight or refuses the image; one flag spread
    over a window keeps cosmic rays beside a clipped star. (REG-1, REG-2, DET-1, IMG-3, OPS-4, VOP-1, REJ-1, DRZ-1,
    DRZ-4, CAL-1, CAL-4)
18. **Memory is planned as one number, and whole images move for work that goes by rows.** On macOS "available" counts
    memory in use; a set slightly too large is written and read whole, twice; a preview copies each plane. A cancel in
    a chunk read waits up to 25 s. (RUN-1, RUN-2, RUN-3, RUN-4, RUN-5, RUN-6, RUN-8, RUN-9, FRM-1, FRM-2, FRM-3,
    FIT-2, STO-2, LIO-2, DRZ-3, APP-3)
19. **The driver takes a passing state for a failure, and leaves its folder behind.** (DRV-1, DRV-3, DRV-4, DRV-5, DRV-8,
    VDR-1, VDR-2, VDR-3, SHR-1)
20. **Scripts and builds assume the folder and the flags they were written with.** (DRV-2, DRV-6, DRV-7, RAW-2, DOX-1)
21. **One rule stands in several places**, and `pub`, a copied lint file or Cargo's feature unification hides it.
    (CDT-1 to CDT-5, DUP-1 to DUP-10, MOD-1 to MOD-8, SGR-2, SDL-4, LNA-7, IMO-7)
22. **A test asserts a direction where the value is known, or passes for another reason than its name.** (the TSD, TSL
    and VTS items, STO-1, CEN-2, PIP-3, PIP-4)
23. **Words that the code does not bear out**, in comments, docs and names. (DOX-2 to DOX-12 and the items named with them)

## Data structures

What the target adds or changes, by area. A type that is not declared here stays as it is, and `/* + */` or "unchanged"
in a declaration stands for the fields it has today. Two areas that touch one type show each its own part: `Entered` and
`NewCompound` (what travels, then the ghosts counted), `EditFacts` (`entered_ghosts` in; `renamed`, `binding_kind`, `ports`
and `strands_geometry` out), `ExecStatus` (`MissingInputs(Vec<PortId>)` and `Skipped(SkipCause)`), `RunError`
(`SkippedTwin`, and `InvalidInput` with a `RefusedValue`).

### The edit gate and the constant

```rust
// crates/scenarium/src/graph/graph_set/program_shape.rs
pub struct ProgramShape {
    /// How many graphs deep it runs, itself included: 1 with a func, one more per enclosing
    /// instance, whatever the innermost graph holds.
    pub levels: usize,
    pub node_count: usize, // unchanged
}
// of_node, Instance arm: levels = inner.levels.max(1) + 1
```
Measures a graph for the gate. `k` nested instances give `levels >= k + 1`, so `levels <= MAX_LEVELS` (8) gives a path of at most 7 ids, `InstancePath::MAX_LEN`. Enforced by `GraphSet::rejection`, unchanged.

```rust
// crates/scenarium/src/data/data_type/custom_type.rs
#[derive(Clone, Debug)]
pub struct CustomType {
    name: String,
    /// The constants an input of it takes in place of a wire, the first its default.
    picks: Vec<EnumVariant>,
    codec: Option<Arc<dyn CustomValueCodec>>,
}
impl CustomType {
    pub fn new(name: impl Into<String>) -> Self;                       // no picks, no codec
    pub fn with_codec(name: impl Into<String>, codec: Arc<dyn CustomValueCodec>) -> Self;
    #[must_use]
    pub fn picks(self, picks: impl IntoIterator<Item = impl Into<EnumVariant>>) -> Self;
    pub(crate) fn variants(&self) -> &[EnumVariant];
    pub(crate) fn same_as(&self, other: &Self) -> bool;                // compares picks too
}

// crates/scenarium/src/data/data_type/enum_type.rs
/// Panics on an empty or a repeated name or label. Shared by `EnumType::named` and `CustomType::picks`.
pub(super) fn check_variants(variants: &[EnumVariant]);
// EnumType::has_variant: deleted, Library::has_variant answers for both

// crates/scenarium/src/library/mod.rs
impl Library {
    /// The names a constant of `data_type` may hold, an enum's variants or a custom type's picks;
    /// `None` for a type that has none by nature or that the library lacks.
    pub fn variants(&self, data_type: DataType) -> Option<&[EnumVariant]>;
    /// True for a type the library lacks, as its constants are kept.
    fn has_variant(&self, data_type: DataType, name: &str) -> bool;
}
```
The registered type owns its picks, as an enum owns its variants. Names and labels are non-empty and unique: `check_variants`. One registration per type: `same_as` in `LibraryBuilder::add_custom_type`.

```rust
// crates/scenarium/src/decl/value_domain/mod.rs
pub enum ValueDomain { #[default] Any, Int(IntSpan), Float(FloatSpan) }   // Variants gone

// crates/scenarium/src/data/const_value.rs
#[derive(Clone, Debug, Serialize, Deserialize)]                          // Default gone
pub enum ConstValue { Float(f64), Int(i64), Bool(bool), String(String), FsPath(String),
                      FsPaths(Vec<String>), Enum(String) }                 // Null gone

// crates/scenarium/src/decl/ports/mod.rs
impl InputDecl {
    pub(crate) fn accepts_const(&self, value: &ConstValue, strictness: Strictness,
        variant: impl FnOnce(DataType, &str) -> bool) -> bool;
}
// crates/scenarium/src/data/data_type/mod.rs
impl DataType {
    pub(crate) fn accepts_const(self, value: &ConstValue, strictness: Strictness,
        variant: impl FnOnce(DataType, &str) -> bool) -> bool;
}
```
`InputDecl::accepts_const` is the whole gate of an authored constant: finite, in the domain's span, of the type. "Not set" is no binding and no default; no constant spells it.

```rust
// crates/scenarium/src/decl/saved_decl.rs
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SavedDeclRepr")]
pub struct SavedDecl { /* fields unchanged */ }
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename = "SavedDecl")]
struct SavedDeclRepr { /* the same fields */ }
impl TryFrom<SavedDeclRepr> for SavedDecl { type Error = PortsError; }
```
Each side holds an id once: `check_ids` at decode, as `Interface` does.

```rust
// crates/scenarium/src/identity/mod.rs
impl PortId {
    /// The id a port moves to when its old one means nothing on the new declaration: the same for
    /// the same `old` and `taken`, so two reads of one file agree.
    pub(crate) fn moved(old: Self, taken: impl Fn(Self) -> bool) -> Self; // mint_from(blake3(old) low 32 bits)
}

// crates/scenarium/src/graph/graph_set/mod.rs
impl GraphSet {
    /// The constant `input` reads in the graph `path` ends in: its own, or through `Inputs` nodes
    /// the one its instance holds. `None` where nothing is bound or a node computes it.
    pub fn constant_at(&self, path: InstancePath, input: InputPort) -> Option<&ConstValue>;
}

// crates/scenarium/src/graph/reconciled.rs
impl Repair { pub const fn ghosts(&self) -> bool; } // the three Ghosted* cases

// crates/lens/src/astro/config/preset/mod.rs
pub(crate) trait Preset { fn picks() -> impl Iterator<Item = EnumVariant>; /* rest unchanged */ }
// crates/lens/src/astro/config/mod.rs
fn add_builder<P: Preset>(library: &mut LibraryBuilder, spec: NodeSpec);
```

```rust
// crates/darkroom/src/core/document/viewport.rs
impl Viewport {
    pub(crate) const CANVAS_ZOOM_MIN: f32 = 0.1;
    pub(crate) const CANVAS_ZOOM_MAX: f32 = 5.0;
    pub(crate) fn is_valid(self) -> bool; // pan finite, zoom in the range
}
// crates/darkroom/src/core/document/graph_view.rs
/// 2^24, past which an f32 no longer holds each whole pixel.
const POS_MAX: f32 = 16_777_216.0;
fn is_reachable(pos: Vec2) -> bool; // finite, |x| and |y| <= POS_MAX

// crates/darkroom/src/core/edit/bring_in.rs
pub(crate) struct Entered { /* + */ ghosted: HashMap<CompoundId, usize> }
impl Entered { pub(crate) fn take(&mut self, id: CompoundId) -> Taken; }
pub(crate) struct Taken { pub(crate) definition: Carried, pub(crate) ghosted: usize }
// crates/darkroom/src/core/edit/compound_intent/mod.rs
pub(crate) struct NewCompound { /* + */ pub(crate) ghosted: usize }
// crates/darkroom/src/core/edit/step/{set_compound,set_definition}.rs
pub(crate) struct SetCompound { /* + */ ghosted: usize }
pub(crate) struct SetDefinition { /* + */ pub(crate) ghosted: usize }
// crates/darkroom/src/core/edit/edit_facts.rs
pub(crate) struct EditFacts { /* + */ pub(crate) entered_ghosts: usize }
// crates/darkroom/src/core/shared_library/publish.rs
pub(crate) struct Published { /* + */ pub(crate) repairs: usize }
```
`ghosted` is how many nodes, bindings and subscriptions entering made ghosts, not those the author's file held already. An undo or a redo reports nothing, as today: `Session` sends both through `owe_after`.

### Edits, clips and what a run said

```rust
// crates/scenarium/src/exec/report/node_status.rs
pub enum NodeExecStatus {
    /// The input ports the run could not satisfy. Never empty.
    MissingInputs { ports: Vec<PortId> },
    // Cached, Executed, Errored unchanged
}

// crates/scenarium/src/exec/compile/compiled_graph.rs
pub(crate) struct ExecInput { pub(crate) port: PortId, /* required, data_type, binding unchanged */ }
impl CompiledGraph {
    /// The func `program_id` runs, a built-in's included; `None` when the program lacks it.
    pub fn func_id(&self, program_id: ProgramId) -> Option<FuncId>;
}
// internals: `bare` takes what each node runs
pub fn bare(nodes: impl IntoIterator<Item = (ProgramId, FuncId)>) -> Self;
```
A port id is the declaration's own number; the one place that fills `port` is the compile's walk of `func.inputs()`.

```rust
// crates/darkroom/src/gui/state/run_state/mod.rs
pub(crate) enum ExecStatus { MissingInputs(Vec<PortId>), /* others unchanged */ }

/// Everything the editor knows about one node from the last run.
#[derive(Debug, PartialEq)]
pub(crate) struct NodeRunState { func: FuncId, status: ExecStatus, logs: Vec<NodeLog>, ram_bytes: usize }
impl NodeRunState {
    fn new(func: FuncId) -> Self;
    pub(crate) fn logs(&self) -> &[NodeLog];          // beside status(), ram_bytes()
}

/// Where a fold's status came from: a node and the func it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RanNode { program_id: ProgramId, func: FuncId }

#[derive(Debug, PartialEq)]
pub(crate) struct InstanceRunState { status: ExecStatus, executed_secs: f64, from: RanNode }
impl InstanceRunState {
    fn new(program_id: ProgramId, node: &NodeRunState) -> Self;
    pub(crate) const fn failed(&self) -> Option<ProgramId>;   // `from`, when the status is `Errored`
}

impl RunState {
    /// What the last run said of `id`, where it ran `func`.
    pub(crate) fn node(&self, id: ProgramId, func: FuncId) -> Option<&NodeRunState>;
    /// What the nodes inside `path` came to, while the node its status came from still stands.
    pub(crate) fn instance(&self, document: &Document, library: &Library, path: InstancePath) -> Option<&InstanceRunState>;
    // gone: exec_status(id), logs(id)
}

// crates/darkroom/src/core/document/mod.rs
impl Document {
    /// The func program node `id` runs now; `None` for a path an edit broke, a ghost node or a node with no body.
    pub(crate) fn program_func(&self, library: &Library, id: ProgramId) -> Option<FuncId>;
    /// What `node_id`, a node or a ghost node of `graph`, is called: its title, or "Unnamed" for a blank one.
    pub(crate) fn node_name<'a>(&'a self, library: &'a Library, graph: GraphId, node_id: NodeId) -> Option<&'a str>;
}
```
`RunState` shows a result only where the node that gave it still runs that func. `func` is private and set in `new` alone; both readers take the func, so no caller can skip the check. `from` replaces `failed`: `severity` puts `Errored` last and `absorb` replaces only on a strictly higher one, so an `Errored` fold is from its first failed node.

```rust
// crates/darkroom/src/core/edit/bring_in.rs
/// A definition as it leaves its file.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Carried { pub(crate) id: CompoundId, pub(crate) compound: Compound, pub(crate) view: GraphView, pub(crate) locked: bool }
impl Carried {
    /// Compound `id` of `document`, as it stands.
    pub(crate) fn of(document: &Document, id: CompoundId) -> Self;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CarriedFrom { Clip, Library }

pub(crate) struct Entered { definitions: Vec<Carried>, digests: HashMap<CompoundId, CompoundDigest>, theirs: GraphSet, from: CarriedFrom, type_names: TypeNames }
impl Entered {
    pub(crate) fn parse(carried: Vec<Carried>, from: CarriedFrom, library: &Library, manifest: &Manifest) -> Self;
    /// The digest `id` had in the library file it came from; `None` from a clip.
    pub(crate) fn library_digest(&self, id: CompoundId) -> Option<DefinitionDigest>;
    // `take` and the count of ghosts are GAT-11's, declared under The edit gate
}

#[derive(Debug, Default)]
pub(crate) struct BroughtIn { pub(crate) compounds: Vec<NewCompound>, pub(crate) type_names: TypeNames, ids: HashMap<CompoundId, CompoundId> }

// crates/darkroom/src/core/edit/compound_intent/mod.rs
pub(crate) struct NewCompound { id, compound, side, library: Option<DefinitionDigest> }   // `type_names` gone

// crates/darkroom/src/core/edit/plan.rs
pub(crate) struct Plan { edits: Vec<PlannedEdit>, type_names: TypeNames }
impl Plan {
    /// Add each definition `brought` holds, and learn the names its file gave its types.
    pub(crate) fn bring(&mut self, brought: BroughtIn);
}

// crates/darkroom/src/core/clip/mod.rs
pub(crate) struct Clip { fragment: Fragment, compounds: Vec<Carried>, manifest: Manifest }   // `ClipCompound` gone
```
`Carried` is the one list of what travels, for a clip, a library place and an update: a field added to it fails to compile in `Carried::of`. The library digest is derived from `theirs`, which holds the same definitions under the same ids. `deny_unknown_fields` and the new header hold the clip's shape. `Plan::commit` learns the names once, before the edits, outside undo, as `type_names.rs` decides.

```rust
// crates/scenarium/src/data/const_value.rs
impl ConstValue {
    /// This value as a port of `data_type` holds it: a scalar as that scalar kind, by the coercion a run reads with;
    /// anything else, or a port that is no scalar, as it is. `None` for a float with no integer on an `Int`.
    pub fn to_kind(&self, data_type: DataType) -> Option<Self>;
}

// crates/darkroom/src/core/document/free_name.rs
pub(crate) fn free_name<'a>(wanted: &str, held: impl IntoIterator<Item = &'a str>) -> String;

// crates/darkroom/src/core/document/graph_view.rs
impl GraphView { pub(crate) fn only_selected_node(&self) -> Option<NodeId>; }

// crates/darkroom/src/core/edit/fragment.rs
/// The nodes of `items` a copy or a collapse takes: `graph`'s nodes, no ghost node and no boundary node.
pub(crate) fn movable<'a>(graph: &'a CoreGraph, items: &'a BTreeSet<ItemId>) -> impl Iterator<Item = NodeId> + 'a;

// crates/darkroom/src/core/edit/collapse/mod.rs
struct Expansion<'a> { held, instance, inner, fresh, disabled: bool }
```

For USE-5:

```rust
// crates/darkroom/src/core/clip/mod.rs
impl Clip { pub(crate) fn paste(self, document: &Document, graph: GraphId, library: &Library, at: Vec2) -> Result<Plan, PasteError>; }
// crates/darkroom/src/gui/frame/pane_ask.rs
pub(crate) enum PaneAsk { Paste, /* others unchanged */ }
```
`at` is the canvas place the center of the clip's nodes takes.

### The worker and how the editor asks

```rust
// crates/scenarium/src/worker/mailbox/mod.rs
#[derive(Debug, Default)]
struct Pending {
    /// Batches closed by a message that replaced the program or the store their cache work is about,
    /// oldest first. One a document swap or save elsewhere made while one batch runs, so the
    /// commands bound them.
    sealed: VecDeque<BatchIntent>,
    /// The batch new posts merge into.
    intent: BatchIntent,
    refreshing: bool,
    shutdown: bool,
    closed: bool,
}
impl Pending {
    fn push(&mut self, msg: WorkerMessage);
    fn batches_mut(&mut self) -> impl Iterator<Item = &mut BatchIntent>; // sealed, then intent
}
impl Mailbox {
    /// Keep of the fired events not taken yet those `keep` answers for.
    pub(crate) fn retain_events(&self, keep: impl FnMut(ProgramEvent) -> bool);
    // cancel, cancel_refresh, void_events: same signatures, now over `batches_mut`
}
```
The merge of what arrives between two takes, split where merging would change the result. `push` alone seals, so each
sealed batch owes cache work.

```rust
// crates/scenarium/src/worker/batch_intent/mod.rs
impl BatchIntent {
    /// Whether it holds an eviction or a flush, which is about its own program and store.
    pub(crate) const fn owes_cache_work(&self) -> bool;
    /// Forget what it would run and stop its loop: `void_runs`, then `loop_request = Some(Stop)`.
    pub(crate) fn wind_down(&mut self);
    /// Keep of the fired events those `keep` answers for.
    pub(crate) fn retain_events(&mut self, keep: impl FnMut(ProgramEvent) -> bool);
    /// `Asked` when a message names sinks or nodes to run; read before `refresh` joins the seeds.
    pub(crate) const fn run_kind(&self) -> RunKind;
}
```
No field changes.

```rust
// crates/scenarium/src/exec/compile/compiled_graph.rs
impl CompiledGraph {
    /// Whether `event`, fired over `prev`, is one a loop over this program would fire too: both hold
    /// the emitter, with one `func_ref`, and here the event has a subscriber.
    pub(crate) fn keeps_event(&self, prev: &Self, event: ProgramEvent) -> bool;
}
// crates/scenarium/src/exec/engine/mod.rs: `compiled(&self) -> &CompiledGraph` moves out of `test_internals`.
```
The one rule for which fires survive an install. The `func_ref` test is needed because Replace keeps a node's id. An
event of a disabled emitter has no subscriber, as the compile drops them (`compile/mod.rs:302`). The planner's two
`expect`s rest on it.

```rust
// crates/scenarium/src/worker/activity.rs, exported from lib.rs
/// What the worker is doing: a run, the event loop, both, or neither.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct WorkerActivity {
    pub run: Option<RunKind>,
    pub event_loop: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind {
    /// A person asked for it: Run, or a run to a node.
    Asked,
    /// It started by itself: a refresh, a fired event, the sources of an event loop.
    Unasked,
}
```
Replaces the four-variant enum and its two methods; six states would be a product written out. A batch that holds an
asked run and others is `Asked`.

```rust
// crates/lens/src/fs_watch/mod.rs, private
/// A change taken from the signal and not fired yet. Dropped so, as a stopped loop drops it, it goes
/// back, and the next loop hears it.
struct Unfired<'a>(Option<&'a Notify>);
impl Unfired<'_> { fn fired(mut self); }   // takes the signal out
impl Drop for Unfired<'_> { /* notify_one on what is left */ }
```

```rust
// crates/darkroom/src/core/runtime_host/mod.rs
pub(crate) struct RuntimeHost {
    /* … */
    /// The event loop was asked for, and nothing sent since stops it.
    events_asked: bool,
}
impl RuntimeHost {
    /// was `run_previews`
    pub(crate) fn refresh(&mut self, document: &Document, shown: impl Fn(ProgramId) -> bool);
    // `cancel_refresh` goes: `refresh` and `run_once` make the call themselves
}
```
`events_asked` is set by `start_event_loop`, cleared by `stop_event_loop`, by the send of `evict_cache` (its batch
stops the loop) and by `swap_document`. It is what was sent, as `disk_backed` is; the chip still shows the worker's word.

```rust
// crates/darkroom/src/core/off_frame.rs (new)
/// One value that a thread of its own computes off the frame. The thread wakes the host once its value,
/// or its panic, is there to take.
#[derive(Debug)]
pub(crate) struct OffFrame<T>(Receiver<thread::Result<T>>);
impl<T: Send + 'static> OffFrame<T> {
    pub(crate) fn spawn(name: &str, wake: Wake, body: impl FnOnce() -> T + Send + 'static) -> Self;
    /// The value, once. Panics with the thread's own panic.
    pub(crate) fn poll(&self) -> Option<T>;
    /// Wait for what `poll` has not taken; `None` when it has.
    pub(crate) fn wait(&self) -> Option<thread::Result<T>>;
}
```
The body runs under `catch_unwind(AssertUnwindSafe(..))`: a caught panic is only ever resumed, by `poll` and `ImageSave::land`, or logged by `FileJob`'s drop, so nothing it
left half-changed is used. The order is send, then wake.

### The engine, its cache and memory

```rust
// crates/scenarium/src/exec/error.rs
pub enum RunError {
    // …
    #[error("skipped: an upstream dependency errored")]
    SkippedUpstream,
    /// The node this one shares its result with failed, so this one would fail alike.
    #[error("skipped: an identical node failed")]
    SkippedTwin,
    // …
}
```
Why a node has no result. `SkippedTwin` is set in `ExecFrame::serve_twin` alone.

```rust
// crates/darkroom/src/gui/state/run_state/mod.rs
pub(crate) enum ExecStatus {
    // …
    Skipped(SkipCause),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkipCause {
    /// A node it reads from failed.
    Upstream,
    /// An identical node, whose result it would have taken, failed.
    Twin,
}
```
What the footer says. The match in `replace_results` maps one `RunError` to one `SkipCause`.

```rust
// crates/scenarium/src/exec/cache/runtime_slot.rs
impl RuntimeSlot {
    /// Owe a blob again whatever was believed: the store it was believed of is gone.
    pub(crate) const fn forget_blob(&mut self);
    /// The digests this slot answers for: its stamp's and the one its value was produced under.
    pub(crate) fn digests(&self) -> impl Iterator<Item = Digest>;
}
```
`BlobState` speaks of the attached store only; `set_disk_store` enforces it by calling `forget_blob` on every slot.

```rust
// crates/common/src/fs/file_identity/mod.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileIdentity {
    pub len: u64,
    pub mtime_ns: i128,
    pub changed_ns: Option<i128>,
}
impl FileIdentity {
    /// The file `path` names, following a link.
    pub fn of(path: &Path) -> io::Result<Self>;
    /// What `entry` itself is: a link is not followed.
    pub fn of_entry(entry: &DirEntry) -> io::Result<Self>;
    pub fn write_to(&self, write: impl FnMut(&[u8]));   // len, mtime, 0 | 1 + changed
}

// crates/common/src/platform/mod.rs
/// A file's id on its system while it is mounted. Never persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileId { pub(crate) volume: u64, pub(crate) file: u128 }

#[derive(Debug)]
pub(crate) struct Observed {
    pub(crate) metadata: Metadata,
    pub(crate) file_id: Option<FileId>,
    pub(crate) changed_ns: Option<i128>,
}
pub(crate) fn observe(path: &Path) -> io::Result<Observed>;
pub(crate) fn observe_entry(entry: &DirEntry) -> io::Result<Observed>;
```
`FileIdentity`: whether a file changed, comparable across sessions. Every way to make one goes through `Observed`, so no system can leave a field out silently. `FileId` has no `Serialize`, so it cannot enter a key; only `FolderWatch`'s `FolderId` reads it.
Gone: `FileIdentity::from_metadata`, `platform::Stated`, `platform::stated`, `METADATA_HOLDS_STATED`, the export of `FileId`.

```rust
// crates/common/src/platform/macos.rs
/// `kern.memorystatus_vm_pressure_level`: 1, 2 and 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pressure { Normal, Warning, Critical }
fn pressure() -> Pressure;
const fn reclaimable_pages(counts: &libc::vm_statistics64, pressure: Pressure) -> u64;
```
`reclaimable_pages`: `free + external + purgeable` at `Normal`, `free + purgeable` otherwise. Pure, so its test needs no machine state. An unknown level is an assert, as a failed `hw.memsize` is.

```rust
// crates/common/src/par/mod.rs
/// `target.copy_from_slice(source)` over the pool.
pub fn copy_from_slice<T: Copy + Send + Sync>(target: &mut [T], source: &[T]);

// crates/imaginarium/src/interleaved/interleaved_image/mod.rs, …/planar/planar_image/mod.rs
impl InterleavedImage { pub fn par_clone(&self) -> Self; }
impl PlanarImage     { pub fn par_clone(&self) -> Self; }
```
A copy of whole pixels: `new_zeroed`, whose pages are touched first by the workers, then `par::copy_from_slice` per buffer. Equal to `clone`.

```rust
// crates/darkroom/src/gui/state/preview_store/job_queue.rs
struct Queue {
    jobs: VecDeque<Job>,
    /// Values nothing shows any more, for the converter thread to free.
    retired: Vec<DynamicValue>,
    closed: bool,
    inbox: bool,
}
impl Jobs { pub(super) fn retire(&self, values: impl IntoIterator<Item = DynamicValue>); }
impl Work { fn into_source(self) -> DynamicValue; }

// crates/darkroom/src/gui/state/preview_store/mod.rs
impl StoredContent { fn into_source(self) -> Option<DynamicValue>; }
```
`retired` is bounded by what is replaced during one conversion: `Inbox::next` takes the whole `Vec`, unlocks, drops it, and only then looks for a job. No image is freed under the lock or on the frame.

```rust
// crates/lumos/src/io/decoder/decode_version.rs
/// Raised with each change of what a decode accepts, or of the samples, flags or facts it states,
/// in lumos, libraw, imaginarium or fits-well.
const DECODE_REVISION: &str = "1";

// crates/lumos/src/internals/metadata.rs
pub fn full_metadata() -> ImageMetadata;
```
`DECODE_REVISION` is text because `fnv1a::fingerprint` takes UTF-8 pins. `full_metadata` leaves no `Option` empty, enforced by its own test.

### Files, recovery and jobs

```rust
// crates/common/src/fs/mod.rs
/// An [`AtomicFile`] whole and, if durable, on disk, closed, not yet under its name.
#[derive(Debug)]
pub struct SealedFile { publication: Publication }

impl AtomicFile {
    pub fn seal(self) -> io::Result<SealedFile>;      // flush, prepare_destination, sync, close
    pub fn commit(self) -> io::Result<()>;            // self.seal()?.replace()
}
impl SealedFile {
    pub fn replace(self) -> io::Result<()>;           // platform::replace, sync_parent
}

/// Whether `entry` is a temporary of [`AtomicFile`] that a killed process left: a day old, longer than any
/// one write takes.
pub fn is_stale_temporary(entry: &DirEntry, now: SystemTime) -> bool;
const STALE_TEMPORARY: Duration = Duration::from_hours(24);
```
`SealedFile`: the only way from a written file to its name. A dropped one removes the temporary, held by
`Publication`'s drop. The handle is closed before `replace`, held by `seal` taking `self` (Windows).

```rust
// crates/common/src/platform/mod.rs, one implementation in each of macos.rs, linux.rs, windows.rs
/// Give `to` what `from` holds beside its bytes and its mode. What the file system does not take is passed over.
pub(crate) fn carry_metadata(from: &File, to: &File) -> io::Result<()>;
// crates/common/src/platform/unix.rs
fn refuses_open(error: &io::Error) -> bool;           // error.kind() == ErrorKind::PermissionDenied
```
`carry_metadata`: called by `prepare_destination` for `PublicationMode::Durable` alone, after the mode. It
never touches the modification time, on which the conflict stamp rests.

```rust
// crates/darkroom/src/core/io/document/mod.rs
#[derive(Clone, Copy, Debug)]
pub(crate) struct SaveTarget<'a> {
    pub(crate) path: &'a Path,
    pub(crate) format: DocumentFormat,
    pub(crate) paths: SavedPaths,
    pub(crate) replace: Replace,
}
impl<'a> SaveTarget<'a> {
    /// A file of its own at `path`: the form its extension names, relative paths, in place of anything.
    pub(crate) fn new(path: &'a Path) -> Result<Self, DocumentSaveError>;   // InvalidExtension
}
pub(crate) fn save(document: &Document, library: &Library, target: SaveTarget<'_>)
    -> Result<SaveReport, DocumentSaveError>;
pub(crate) fn read_back(document: &mut Document, path: &Path, format: DocumentFormat)
    -> Result<(), DocumentLoadError>;
pub(crate) struct Loaded { /* as today */ pub(crate) format: DocumentFormat }
// crates/darkroom/src/core/open_document/mod.rs
pub(crate) struct OnDisk { /* path, stamp */ pub(crate) format: DocumentFormat }
// crates/darkroom/src/core/io/document/saved_paths.rs
impl SavedPaths { pub(super) fn apply(self, document: &mut Document, path: &Path, format: DocumentFormat); }
```
`format` is a fact of the file read, set in `decode` from the bytes. `DocumentFormat` gains
`Serialize, Deserialize`, as `RecoveryFile` holds `OnDisk`. `save_bundling` builds `SaveTarget::new(path)?`.

```rust
// crates/darkroom/src/core/recovery/mod.rs
#[derive(Debug)]
pub(crate) struct OpenedRecovery {
    pub(crate) recovery: Recovery,
    pub(crate) left: Vec<LeftBehind>,
    /// Copies that stay in the folder and are not offered.
    pub(crate) unread: Vec<UnreadCopy>,
}
#[derive(Debug, Error)]
#[error("the recovery copy {path} was not read", path = .path.display())]
pub(crate) struct UnreadCopy { path: PathBuf, #[source] error: UnreadCopyError }
#[derive(Debug, Error)]
pub(crate) enum UnreadCopyError {
    #[error("it could not be claimed")] Claim(#[source] io::Error),
    #[error(transparent)] Load(#[from] DocumentLoadError),
}
/// What a tick leaves its caller to do.
#[derive(Debug, Default)]
pub(crate) struct RecoveryTick {
    pub(crate) due: Option<Duration>,
    /// The write that ended since the last tick.
    pub(crate) landed: Option<Result<(), DocumentSaveError>>,
}
const CLAIM_WAIT_MAX: Duration = Duration::from_secs(2);
// crates/darkroom/src/core/status_log/mod.rs: StatusFamily::Recovery, `of_document` false
```
`Load` takes whatever type `RecoveryCopy::load` returns. `OpenedRecovery` always holds a copy of its own once
the folder can be written, whatever the other files are.

```rust
// crates/darkroom/src/core/io/document/file_jobs.rs
pub(crate) struct FileJobs { running: Option<FileJob>, next: Option<NextOpen>, wake: Wake }
/// The open that starts once the running job ends; a later one takes its place.
#[derive(Debug)]
struct NextOpen { path: PathBuf, decoded: Decoded }
impl FileJobs {
    pub(crate) fn open(&mut self, path: PathBuf, decoded: Decoded);     // replaces start_open
    pub(crate) fn cancel(&mut self, kind: JobKind) -> bool;             // Open drops `next` too
    /// Stop the job that runs, if its kind takes a cancel, and drop `next`.
    pub(crate) fn cancel_running(&mut self);
    pub(crate) fn is_exporting(&self) -> bool;
    pub(crate) fn poll(&mut self) -> Option<JobResult>;
    pub(crate) fn status(&self) -> Option<JobStatus>;
}
// crates/darkroom/src/gui/app/awaited.rs, was opening.rs; `Remember` and `Unpacked` stay in it
/// What the document waits for a file job to do.
#[derive(Debug)]
pub(super) struct Awaited {
    pub(super) step: AwaitedStep,
    pub(super) content_revision: u64,
    pub(super) dont_ask_again: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AwaitedStep { Open(Remember), Quit }
// Session: `opening: Option<Opening>` becomes `awaited: Option<Awaited>`
```
One slot each, so the queue's bound is one and an open and a quit cannot both wait. `awaited` dies with the
`Session`, so a replaced document drops both.

```rust
// crates/darkroom/src/core/shared_library/mod.rs
pub(crate) enum ScanProblem {
    File { .. }, Resource { .. },
    /// Later changes of the folder are not seen.
    #[error("the library folder is not watched: its files are read at launch alone")]
    Unwatched(#[source] FolderWatchError),
}
// crates/darkroom/src/gui/dialogs/dialog_start.rs
/// Where a dialog opens, and the name a save starts from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DialogStart { folder: Option<PathBuf>, file_name: Option<String> }
impl DialogStart {
    pub(crate) fn at(file: Option<&Path>) -> Self;                    // its folder and its name
    pub(crate) fn beside(file: Option<&Path>) -> Self;                // its folder alone
    pub(crate) fn named(self, file_name: impl Into<String>) -> Self;
}
// crates/darkroom/src/gui/app/image_save.rs
/// The PNG of a view on its way to disk, on the thread `image-save`.
#[derive(Debug)]
pub(crate) struct ImageSave { writing: OffFrame<Result<(), ViewCaptureError>> }
impl ImageSave {
    pub(crate) fn start(image: Image, path: PathBuf, wake: Wake) -> Self;
    pub(crate) fn poll(&self) -> Option<Result<(), ViewCaptureError>>;
    pub(crate) fn land(self) -> Result<(), ViewCaptureError>;         // waits; panics with the thread's own panic
}
```

### The open field, the status bar and the session

```rust
// palantir/src/widgets/text_edit/mod.rs — a public addition, agreed
impl TextEdit<'static> {
    /// Have the field in an edit session hand over what it holds as it next records, as Enter
    /// does, its edit going on; whether there is one. Asks for a frame.
    pub fn commit_in_session(ui: &mut Ui) -> bool;
}

// palantir/src/widgets/text_edit/mod.rs, private, one row under WidgetId::VIEWPORT
#[derive(Clone, Copy, Debug, Default)]
struct SessionField { id: Option<WidgetId>, frame: u64 }

// palantir/src/widgets/text_edit/session.rs
pub(super) struct EditSession { last: SessionPass, commit_pending: bool, commit_asked: bool }
impl EditSession { pub(super) const fn ask_commit(&mut self); }
```
`SessionField` names the field whose last pass ended in a session; it counts only while that field's `EditSession::was_held(ui.record_frame_idx())` and `TextEdit::in_session` hold, so a stale row answers `false`. `roll` reads and clears `commit_asked`: with the session held and the field enabled it returns `committed: true`, clears `commit_pending`, leaves `held` and sets no `EditEnd`. The field reads the frame's keys first, so text typed in that frame is in the commit.

```rust
// crates/darkroom/src/gui/frame/held_ask.rs
/// An ask that waits until the field being edited has handed over its text.
#[derive(Debug)]
pub(crate) enum HeldAsk {
    Chord(Command),
    App(AppCommand),
    LandOpen { path: PathBuf, loaded: Result<Box<document::Loaded>, DocumentLoadError> },
}

// crates/darkroom/src/gui/frame/requests/mod.rs
pub(crate) struct Requests { /* as today */ held: Vec<HeldAsk> }
impl Requests {
    /// Hold `ask` until the open edit has committed; hands it back where no field is edited.
    pub(crate) fn hold(&mut self, ui: &mut Ui, ask: HeldAsk) -> Option<HeldAsk>;
    pub(crate) fn take_held(&mut self) -> Vec<HeldAsk>;
}

// crates/darkroom/src/gui/command/mod.rs
impl Command {
    /// Whether it leaves an open edit alone: it reads no value and hides no field.
    pub(crate) const fn keeps_edit(self) -> bool; // ZoomIn, ZoomOut, ZoomToActual, ZoomToFit, ZoomToSelection
}

// crates/darkroom/src/gui/app/mod.rs
pub(crate) struct App { /* as today */ handed_over: Option<PathBuf> }
impl App {
    /// A document the desktop hands over; the next frame opens it.
    pub(crate) fn hand_over(&mut self, path: PathBuf);
    fn release_held(&mut self, ui: &mut Ui);
}

// crates/darkroom/src/gui/app/session/mod.rs
impl Session { pub(crate) fn raise(&mut self, ui: &Ui, command: Command, stage: &mut Stage<'_, AppCtx<'_>>); }

// `FileJobs::cancel_running` is declared with the other methods of `FileJobs`, under Files, recovery and jobs
```
- `Requests::hold` is the one place an ask meets an open edit: it calls `TextEdit::commit_in_session`. `held` is bounded by the chords, the close request, the hand-over and the job of one pass; `Requests::is_empty` counts it, so the assert at the head of `Session::input` proves it was released in the pass that filled it.
- `keeps_edit` is an exhaustive `match`, so a new command states its answer.
- `handed_over` holds one path, the last wins, as each replaces the document.
- `Session::raise` holds the availability test, Undo, Redo and `Command::raise`, for a chord at once and for a held one.

### The canvas

```rust
// crates/darkroom/src/gui/graph_ctx/node_shape.rs (new)
/// A digest of what sizes a node's card and places its ports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeShape(u64);
impl NodeShape { pub(crate) fn of(node: NodeCtx<'_>) -> Self; }   // std's `DefaultHasher`, no allocation
```
In order: `name()`; func or compound id; `preview()`; each input's id, name, `data_type`, `takes_const()` and what
it holds (nothing; a wire, without its source; a constant with its value; the same two as ghosts); outputs, events and
trigger rows by id and name; `has_own_trigger()`; ghost ports, events and triggers by port and label, a ghost
input's held constant; `ghost_triggered()`; `ghost_count()`. Never saved. Not seen: a change of an input's
`ValueDomain` alone, which can move only the width and heals when the node is drawn.

```rust
// crates/scenarium/src/data/const_value.rs
impl Hash for ConstValue   // by hand beside its `PartialEq`: the variant, then the value, a float by `to_bits`

// crates/darkroom/src/gui/pane/graph_ui/scene/canvas_geometry/mod.rs
#[derive(Clone, Copy, Debug)]
struct Measured { size: Size, of: Option<MeasuredOf> }
/// The definitions a node was last measured under, and its shape there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MeasuredOf { definitions: u64, shape: NodeShape }
// CanvasGeometry: `node_sizes: HashMap<NodeId, Size>` becomes `measured: HashMap<NodeId, Measured>`
pub(crate) fn rebuild(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>, laid_out: Option<u64>);
```
`laid_out` is the definition revision the rects in `ui` were recorded from. `rebuild` alone writes `of`, and
only when `laid_out` is the current revision, so a stamp never pairs old rects with a new shape. `None`: the size
is good for paint and matches no shape.

```rust
// crates/darkroom/src/gui/pane/graph_ui/mod.rs
pub(crate) struct GraphUi { /* … */
    /// The definition revision the last record drew.
    recorded_at: Option<u64>,
}
// crates/darkroom/src/core/edit/edit_facts.rs: `renamed`, `binding_kind`, `ports` and `strands_geometry` go; `definition` answers for them
```

```rust
// crates/darkroom/src/gui/pane/graph_ui/gesture/pan_zoom/camera_gesture/mod.rs
pub(crate) struct CameraGesture { held: Option<HeldDrag> }
/// A drag, and the stored camera its last frame left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldDrag { drag: Held, left: Viewport }       // `Held` keeps `Pan(Vec2)` and `Zoom(Viewport)`
impl HeldDrag { fn follow(self, now: Viewport) -> Option<Self>; }
```
`follow`: `now == left` gives itself; else `Pan(anchor)` takes `anchor += now.pan − left.pan`, and `Zoom` ends.
Exact `!=` holds: `SetViewport` stores its payload as it is, and `left` is what `input` returns.

```rust
// crates/darkroom/src/gui/pane/graph_ui/canvas_input.rs
/// Whether a gesture holds the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PointerClaim { #[default] Free, Held }
pub(crate) struct CanvasInput { gesture, escape, /// The window's other panes'.
    pub(crate) others: PointerClaim }
// `EscapeScope::over` goes

// crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs
impl Gestures {
    pub(crate) fn escape_scope<'a>(panes: impl IntoIterator<Item = &'a Self>) -> EscapeScope;
    pub(crate) fn pointer_claim<'a>(panes: impl IntoIterator<Item = &'a Self>) -> PointerClaim;
    pub(crate) fn read_input(&self, ui: &mut Ui, graph_ctx: GraphCtx<'_>, scope: EscapeScope, others: PointerClaim) -> CanvasInput;
    /// Drops what an edit since the input stage took the start of.
    pub(crate) fn settle(&mut self, graph_ctx: GraphCtx<'_>);
    const fn may_act(&self, input: CanvasInput) -> bool;   // `others` is Free and no gesture here holds the pointer
}
// DrawCtx gains `pub(super) pointer: PointerClaim`, its own pane's, and `pub(crate) const fn pointer(self)`

// crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs
struct KnobDrag { tie, from, gesture, /// The band's drawn angle less the press's, in degrees.
    grab: f32 }
pub(crate) fn act_on_knob(&mut self, ui, tie, action, stage, ties: &TieLayout);
pub(crate) fn knob_angle(offset: Vec2, grab: f32, snap: AngleSnap) -> f32;   // adds `grab` ahead of the snap

// crates/darkroom/src/gui/pane/graph_ui/gesture/group_drag/mod.rs: replaces `node_grab` and `tie_widget::grab`
pub(crate) fn grab(graph_ctx: GraphCtx<'_>, start: DragStart, handle: WidgetId) -> GrabStart;

// crates/darkroom/src/gui/pane/graph_ui/probe/scribble/mod.rs: `broken: Vec<WireKey>` replaces `broken` and `broken_subscriptions`
// crates/darkroom/src/gui/pane/graph_ui/probe/breaker_probe.rs: `mark_broken_wire(&mut self, wire: WireKey)` replaces the two marks
// crates/darkroom/src/gui/pane/graph_ui/probe/tie_line.rs
impl TieLine { pub(crate) fn center(&self) -> Option<Vec2>; }   // first crossing plus the mean offset; None with none
// crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/mod.rs
fn preview(line: &TieLine) -> Option<BandAxes>;                 // was `TieLine::preview`
```

### The driver

```rust
// crates/darkroom/src/driver/session_dir.rs (new)
/// A live session's own folder in the system's temporary directory.
#[derive(Debug)]
pub(crate) struct SessionDir {
    dir: TempDir,      // declared first: removed while the lock is still held
    #[expect(dead_code, reason = "held for as long as the folder is in use")]
    lock: FileLock,    // on `<dir>/lock`
}
impl SessionDir {
    pub(crate) fn create_in(temp: &Path) -> io::Result<Self>;
    pub(crate) fn path(&self) -> &Path;
}
/// Remove what sessions that did not end by themselves left in the temporary directory.
pub fn sweep_left();
fn sweep_in(temp: &Path, now: SystemTime);

const TAG: &str = "driver";
const LOCK: &str = "lock";
/// A younger folder may be one whose session has not locked it yet.
const SETTLED_AGE: Duration = Duration::from_mins(1);
```
One session's folder and the proof that it lives. "Left behind" is one rule: a real folder (not a link)
tagged `driver`, last modified over `SETTLED_AGE` ago, whose lock `FileLock::try_lock` takes. The system frees
the lock however the process ends. A missing lock file is made by `try_lock` and so reads as free, which
also covers a removal that was cut off.

```rust
// crates/common/src/fs/temp_dir.rs, beside `candidate`, exported from `common::fs`
/// The tag of a folder [`TempDir`] named `name`: `driver` of `darkroom-driver-6014-0`.
pub fn temp_dir_tag(name: &str) -> Option<&str>;
```
The inverse of `candidate`, in the file that owns the form, as `temporary_destination` is of `publish`'s.
The last two `-` parts must be digits, so `darkroom-darkroom-driver-quit-12-0` is not tagged `driver`.

```rust
// crates/darkroom/src/driver/listed.rs (new)
/// The first of a report's list, and how many it left out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listed<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub omitted: Option<NonZeroUsize>,
}
impl<T> Listed<T> {
    /// As many of `items` as `room` has places, which it takes from it.
    pub(crate) fn first(
        items: impl IntoIterator<Item = T, IntoIter: ExactSizeIterator>,
        room: &mut usize,
    ) -> Self;
}

// crates/darkroom/src/driver/state.rs
pub const NODE_LIMIT: usize = 100;      // now of a whole report
pub const WIRE_LIMIT: usize = 300;      // new: three for each listed node
pub const CONST_CUT: usize = 500;       // new: characters of a constant
/// The places a report has left, by kind, so a long list of one starves no other.
#[derive(Debug)]
struct Room { nodes: usize, ghost_nodes: usize, selection: usize, wires: usize, event_wires: usize, ghosts: usize }
impl Default for Room { fn default() -> Self; }   // NODE_LIMIT three times, WIRE_LIMIT three times

pub struct GraphSummary {               // `omitted` goes
    pub name: String, pub active: bool,
    pub nodes: Listed<NodeSummary>, pub selection: Listed<String>, pub ties_selected: usize,
    pub ghost_nodes: Listed<GhostNodeSummary>, pub ghosts: Listed<String>,
    pub details: Option<GraphDetails>,
}
pub struct GraphDetails { pub wires: Listed<String>, pub event_wires: Listed<String>, pub pan: Vec2, pub zoom: f32 }
/// `text` whole up to `limit` characters, else its first `limit` and `… (<count> characters)`.
fn cut(text: String, limit: usize) -> String;
// `UiList` goes: `Driver::ui` answers `Listed<UiWidget>`; `ActReport::selection` is a `Listed<String>`.
```
`Listed::first` is the only way to a cut list, so its count cannot be forgotten. `ExactSizeIterator` keeps it
from building what it leaves out. An uncut list writes no `omitted`.

```rust
// crates/darkroom/src/driver/shot.rs
pub enum Region { Window, Pane(String), Node(String), World(Rect),
    /// The match at `index`, from 0, of a region several places have the name of.
    Nth { of: Box<Region>, index: usize } }
impl Region {
    pub(crate) fn rect(&self, app: &App, ui: &Ui) -> Result<Option<Rect>, DriverError>; // resolve(.., None)
    fn resolve(&self, app: &App, ui: &Ui, nth: Option<usize>) -> Result<Option<Rect>, DriverError>;
}
// crates/darkroom-app/src/mcp/params.rs
pub(crate) enum RegionParam { /* as is */ Nth { of: Box<Self>, index: usize } }   // as `LocatorParam::Nth`
```
The grammar of a region is the one a locator already has, so palantir's "pick one with nth" is true for both.

```rust
// crates/darkroom-app/src/mcp/session_thread.rs
impl SessionThread {
    /// Start the editor's thread, which makes its session first and takes the tasks after it.
    pub(crate) fn start(
        make: impl FnOnce() -> Result<Driver, DriverError> + Send + 'static,
        ends: SyncSender<ServerEnd>,
    ) -> Self;                                  // was Result, and blocked
}                                               // `not_started` goes
// crates/darkroom-app/src/mcp/server_end.rs
pub(crate) enum ServerEnd { ClientLeft, Session(Ended), /** There never was a session. */ NotStarted, WindowClosed }
```
`ServeUntil::ends_at` treats `NotStarted` as `Session(_)`. The editor's thread still tells one end, so
`TELLERS` stays 4.

### imaginarium and the image nodes

```rust
// crates/imaginarium/src/codec/error.rs   (moved from error/mod.rs; new cases only)
pub enum CodecError {
    /// A strip or tile lies past the end of the file: the file was cut short.
    TiffChunkRange { chunk: usize, end: u64, file_len: u64 },
    /// Samples past the color, in a layout the decoder misreads.
    TiffExtraSamples { stored: u16, read: u16 },
    // … the existing cases
}
```
What a raster file is refused for. `Oversized` also covers a tile row past the cap. `Unallocatable { stated: u64 }`, a new case, says the system refused the stated bytes; `check_stated` raises both.

```rust
// crates/imaginarium/src/codec/tiff_header.rs   (new)
#[derive(Clone, Copy, Debug)]
pub(super) struct TiffHeader {
    pub(super) size: USize2,
    pub(super) channel_count: ChannelCount,
    pub(super) bits: u8,
    pub(super) alpha: FileAlpha,
    pub(super) orientation: Orientation,
    pub(super) limits: tiff::decoder::Limits,
}
impl TiffHeader {
    pub(super) fn read<R: Read + Seek>(decoder: &mut Decoder<R>, file_len: u64, max_bytes: u64)
        -> Result<Self, CodecError>;
}
```
Every tag the load needs, read under the crate's default limits; a value of it states a file whose size is within
the cap, whose chunks lie in the file and whose layout decodes rightly (enforced by `read`, the only constructor).

```rust
// crates/imaginarium/src/planar/plane_mut.rs   (new)
#[derive(Debug)]
pub struct PlaneMut<'a> { width: usize, pixels: &'a mut [f32] }
impl<'a> PlaneMut<'a> {
    pub const fn width(&self) -> usize;
    pub fn row_mut(&mut self, y: usize) -> &mut [f32];
    pub fn into_pixels(self) -> &'a mut [f32];
}
impl Deref for PlaneMut<'_> { type Target = [f32]; }
impl DerefMut for PlaneMut<'_> {}
```
A plane whose samples change and whose size cannot: it holds a slice. `PlanarImage::channel_mut` returns it,
`planes_mut` returns `impl Iterator<Item = PlaneMut<'_>>`; `LinearImage` and `QualityMap` pass it on.

```rust
// crates/imaginarium/src/planar/planar_image/mod.rs
impl PlanarImage { pub fn convert_to(&self, format: ColorFormat) -> InterleavedImage; }
// crates/imaginarium/src/ops/preview/mod.rs
impl Preview {
    pub fn mapped_planes_to_rgba8(self, input: &PlanarImage,
        map: impl Fn(usize, &[f32], &mut [f32]) + Sync) -> InterleavedImage;
}
// crates/lumos/src/image_ops/stretch/mod.rs
/// One fitted curve per channel.
#[derive(Clone, Debug)]
pub struct ChannelCurves(ArrayVec<Curve, 3>);
impl StretchMethod {
    pub fn fit_channels(&self, samples: &PlanarImage, flags: Option<&PixelFlags>)
        -> Result<ChannelCurves, OpError>;
}
impl ChannelCurves { pub fn map_row(&self, channel: usize, src: &[f32], out: &mut [f32]); }
```
`convert_to` and `mapped_planes_to_rgba8` hold rows, never an image. `map_row` runs `TonePlane::dispatch` on the
caller's thread (no nested parallel loop); vector and scalar being bit-identical, a row maps as the whole plane does.

```rust
// crates/scenarium/src/decl/func/refused_value.rs   (new)
#[derive(Clone, Debug, PartialEq)]
pub enum RefusedValue { Float(f64), Int(i64), Text(String) }
impl From<f64> for RefusedValue {}  impl From<i64> for RefusedValue {}  impl From<String> for RefusedValue {}
impl Display for RefusedValue {}    // a float as `{:?}`, the others as they are
// crates/scenarium/src/decl/func/error.rs
InvokeError::InvalidInput { idx: usize, expected: &'static str, actual: RefusedValue }
pub fn invalid_input(idx: usize, expected: &'static str, actual: impl Into<RefusedValue>) -> Self;
// crates/scenarium/src/exec/error.rs
RunError::InvalidInput { input: String, expected: &'static str, actual: RefusedValue }
RunError::UnsetPath { input: String }       // "\"Path\" names no file yet"
```
What a refused input held. No struct converts into it, so a Rust `Debug` form cannot reach a person.

```rust
// crates/lens/src/inputs.rs   (new)
pub(crate) fn finite_f32(inputs: &[DynamicValue], idx: usize) -> InvokeResult<f32>;
pub(crate) fn finite_f64(inputs: &[DynamicValue], idx: usize) -> InvokeResult<f64>;
// crates/lens/src/config_node.rs
pub(crate) struct FieldInputs<T> { fields: Arc<[FieldPort]>, config: PhantomData<fn() -> T> }
#[derive(Clone, Copy, Debug)] struct FieldPort { name: &'static str, kind: FieldKind }
impl<T: Introspect> FieldInputs<T> {
    /// `values` are the node's inputs from `first_idx` on.
    pub(crate) fn build(&self, values: &mut [DynamicValue], first_idx: usize) -> InvokeResult<T>;
}
// crates/lens/src/image/mod.rs
impl Image { pub(crate) fn converted(&self, format: ColorFormat) -> InterleavedImage; }
```
The readers are the one place a wired scalar is held finite; the f32 one checks after the cast, so 1e39 is refused.

### Loading frames

```rust
// crates/lumos/src/io/sample_scale.rs (new; moved out of io/fits/decode/plan.rs)
/// Was FitsFloatScale; variants unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub enum FloatScale { #[default] Auto, Normalized { unit: Option<f64> }, FullScale(f64) }

impl FloatScale {
    /// The scale of float samples beside `header`, one rule for FITS and TIFF.
    pub(crate) fn resolve(self, header: FloatHeader) -> Result<SampleScale, ScaleRefusal>;
}

/// What a float file's header says of its samples; a TIFF says nothing.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FloatHeader { pub(crate) data_max: Option<f64>, pub(crate) pedestal: f64 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleScale {
    pub(crate) divisor: f64,
    pub(crate) scale: f64,
    pub(crate) origin: ScaleOrigin,
    pub(crate) pedestal: f64,
    /// What a header level past FLOAT_ADU_DATAMAX_MIN is divided by to be in the samples' units.
    pub(crate) level_unit: f64,
    pub(crate) maximum: MaximumRule,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MaximumRule { Any, Normalized, SourceUnits, DataMax { data_max: f64 } }

impl SampleScale {
    pub(crate) fn check_maximum(&self, maximum: f32) -> Result<(), ScaleRefusal>;
    pub(crate) fn decoded(&self, level: f64) -> f32;
}

#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum ScaleRefusal {
    Undeclared { maximum: f32 },
    DividedTwice { maximum: f64, scale: f64 },
    DataMax { maximum: f64, data_max: f64 },
    FullScale { scale: f64 },
}
```
`SampleScale` is how stored samples reach `[0, 1]`. `resolve` alone builds a float one, so every arm states its check; integers and lumos records build theirs in `plan.rs` with `level_unit` 1 and `Any`. `FullScale(s)` needs a finite s > 10 (`ScaleRefusal::FullScale`). `level_unit` is 1 in source units, and `unit` or 65535 beside normalized samples.

```rust
// crates/lumos/src/io/decode_config.rs
pub struct DecodeConfig { pub fits: FitsLoadConfig, pub float_scale: FloatScale, pub nulls: NullPolicy, pub xtrans_passes: MarkesteijnPasses }
// crates/lumos/src/io/error.rs: FitsLoadError and RasterLoadError gain Scale(ScaleRefusal), lifted to
pub enum LoadError { /* … */ Scale(ScaleRefusal) }
```
`FitsLoadConfig::float_scale` and the three scale cases of `FitsRefusal` go. `digest` serializes the whole config, so the moved field still keys the caches.

```rust
// crates/lumos/src/image/metadata/image_provenance.rs
pub struct ImageProvenance { /* … */ pub row_order: Option<RowOrder> }   // None: the file states none
// crates/lumos/src/calibration/sensor.rs
pub(crate) struct Sensor { cfa_type: Option<CfaType>, row_order: Option<RowOrder>, size: USize2 }
// crates/lumos/src/calibration/error.rs
RowOrderMismatch { component: MasterRole, expected: RowOrder, master: RowOrder },
```
`Sensor::admit` refuses two stated orders that differ, before pattern and extent; `shared` keeps the first stated. A defect map states none.

```rust
// crates/lens/src/astro/config/sensor.rs
impl SensorChoice { pub(crate) fn decode(self, full_scale: FullScale) -> DecodeConfig; }  // `ingest` calls it
```
The one place a node's Sensor and Full Scale become a `DecodeConfig`.

### Raw files and `simd`

```rust
// crates/libraw/src/sensor_data.rs   (new, private module)
/// Where a file's sensor data lies and how its blocks are coded, as LibRaw's open settled it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SensorData {
    pub(crate) offset: i64,
    pub(crate) size: i64,              // as the file states it; 0 where it states none
    pub(crate) panasonic_encoding: c_int,
    pub(crate) panasonic_bpp: c_int,
    pub(crate) load_flags: c_uint,     // Panasonic's split: 0 where a block is stored in order
}

/// The most bytes a decoder asks past the last one it needs.
const LOOKAHEAD_BYTES: u64 = 24;
const PANASONIC_BLOCK_BYTES: u64 = 0x4000;

impl SensorData {
    /// The end of the data of a decoder that reads whole blocks blindly; `None` for any other, whose reads are counted.
    pub(crate) fn stated_end(self, decoder: &[u8], raw: USize2) -> Option<u64>;
}
/// Whether `missing` bytes asked past the end are more than a decoder's look-ahead.
pub(crate) const fn cut(missing: u64) -> bool;
```
Decides, from plain numbers, whether a file holds its sensor data. No invariant: the values are the file's. Arithmetic is saturating.

`stated_end`:
- `olympus_load_raw()`: `offset + size` (a stated size of 0 therefore refuses nothing);
- `panasonic_load_raw()`: `offset + bytes`. Encoding 5: `bytes = height * width.div_ceil(p) * 16`, `p` = 10 at 12 bpp, else 9. Any other
  encoding: `bytes = height * width * 8 / 7`. With `load_flags != 0`, `bytes` rounds up to `PANASONIC_BLOCK_BYTES`;
- else `None`.

```rust
// crates/libraw/src/shim/mod.rs
/// `libraw_unpack` with the handle's input replaced for the call by one over the `len` bytes at `file` that counts what is asked past
/// them; the count goes to `missing`.
pub(crate) fn libraw_lumos_unpack(lr: *mut libraw_data_t, file: *const c_void, len: usize, missing: *mut u64) -> c_int;
pub(crate) fn libraw_lumos_sensor_data(lr: *mut libraw_data_t, out: *mut SensorData);
/// The DNG ActiveArea's origin in the raw buffer, of the directory whose offset is the sensor data's; 0, 0 where none matches.
pub(crate) fn libraw_lumos_active_origin(lr: *mut libraw_data_t, top: *mut c_int, left: *mut c_int);
```
```cpp
// crates/libraw/shim/internal.cpp, anonymous namespace
class CountingInput final : public LibRaw_buffer_datastream {
public:
  CountingInput(const void *file, size_t len);
  int read(void *ptr, size_t size, size_t count) override;  // adds size * count less the bytes tell() advanced
  int get_char() override;                                  // adds 1 where the base returns -1
  uint64_t missing = 0;
};
```
Counts bytes asked past the end. A plain integer: LibRaw's OpenMP decoders read under `omp critical`. One virtual call a byte, as before,
since it derives from the buffer stream and does not wrap it.

```rust
// crates/libraw/src/error.rs
pub enum LibrawError {
    /// The file ends before its sensor data does: a copy that stopped.
    #[error("the file ends before its sensor data does")]
    Truncated,
    // the rest as today
}
// crates/libraw/src/codec_facts.rs
pub struct CodecFacts<'a> { /* as today */ pub panasonic_encoding: i32 }   // the maker notes' RawFormat, 0 where none
// crates/libraw/src/capture.rs
pub struct Capture { pub focal_length_mm: f32, /* the rest as today */ }
// crates/libraw/src/libraw.rs
impl Libraw { pub fn active_origin(&self) -> USizeVec2; }  // DNG only means something; negative values read as 0
// crates/libraw/src/processed_image.rs
/// The samples `header` states, checked against the bytes it states.
fn sample_count(header: &sys::libraw_processed_image_t) -> Result<usize, LibrawError>;
```

```rust
// crates/lumos/src/io/raw/raw_decoder/mod.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RawDecoder { Lossy, PhaseOne, FloatingPoint, FiltersAtDecode, Other }
impl RawDecoder { pub(super) fn classify(facts: CodecFacts<'_>) -> Self; }
```
What lumos treats apart; `lossy()` goes, its caller compares with `Lossy`. `Lossy`: the codec quantizes past one ADU without `curve`.

```rust
// crates/lumos/src/io/raw/mod.rs
fn admitted(super_ccd: bool, decoder: RawDecoder) -> Result<RawDecoder, RawError>;
fn header_readable(decoder: RawDecoder) -> Result<(), RawError>;   // MosaicSetAtDecode for FiltersAtDecode

// crates/lumos/src/io/raw/black_level/mod.rs
pub(crate) struct LibrawBlack<'a> {
    /// Where the visible area starts in the spatial pattern's own coordinates: a DNG counts it from ActiveArea, LibRaw's other
    /// patterns from the visible area, 0.
    pub(crate) pattern_origin: USizeVec2,
    // the rest as today
}
struct BlackRepeat { size: USize2, origin: USizeVec2, values: Box<[f64]> }   // origin < size, reduced once in from_libraw
```

```rust
// crates/simd/src/isa.rs, trait Isa
fn round_clamped_f32_to_i32(self, values: Self::F32, scale: FullScale) -> Self::I32;
fn round_clamped_f64_to_u16(self, f64s: [Halves<Self::F64>; 2]) -> Self::U16;   // clamped to [0, 65535]
fn round_clamped_f64_to_u8(self, f64s: [Halves<Self::F64>; 4]) -> Self::U8;     // clamped to [0, 255]
// round_clamped_f64_to_i32 leaves the trait. The two f64 ops lose their default body; each backend writes both.

// crates/simd/src/backend/avx2_fma/gather.rs, crates/simd/src/backend/neon/gather.rs   (new, private)
pub(super) struct Reads { /* as today */ }
pub(super) fn gather_u32_le(..); pub(super) fn gather_pair_f32::<SPLIT>(..); pub(super) fn gather_pair_u16::<SPLIT>(..);
// avx2 alone:
pub(super) fn lookup_f32(table: &[f32], idx: Avx2F32) -> Avx2F32;
fn f32_octet_at(table: &[f32], start: usize) -> __m256;   // debug_assert!(start + 8 <= table.len())
fn widened_at(table: &[u16], start: usize) -> __m256;      // the same
```
Every read of a slice at a computed index, with no lint exception, so each unsafe block states its own SAFETY. The `Isa` methods call them.

### Combining and calibration

```rust
// crates/lumos/src/calibration/subtraction/mod.rs
/// What a master is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtractionTarget { Light, Master(MasterRole) }   // Display: "the light", "the flat-dark master"

/// `master` without `bias` where both are of one stated setting; else as it is, bias and all.
pub(super) fn without_own_bias(role: MasterRole, master: CfaImage, bias: Option<&CfaImage>)
    -> Result<CfaImage, CalibrationError>;
/// What a flat loses: its flat-dark, and the bias unless that flat-dark still holds it.
pub(super) fn flat_subtractors<'a>(bias: Option<&'a CfaImage>, flat_dark: Option<&'a CfaImage>)
    -> ArrayVec<Subtractor<'a>, 2>;

// crates/lumos/src/calibration/calibration_masters/mod.rs
impl CalibrationMasters {
    /// Whether the dark still holds its bias, so it fits lights of its own exposure alone.
    pub const fn dark_holds_bias(&self) -> bool;
}
```
Responsibility: the one rule for which masters a flat loses. Invariant "the bias leaves a flat once": the flat-dark's own `CalibrationState` says whether it holds the bias, and `MasterSubtraction::new` still refuses an overlap. Another sensor or domain is refused as today; only `SensorSetting` disagreement keeps the bias in.

```rust
// crates/lumos/src/calibration/error.rs
CalibrationError::MasterMismatch { component: MasterRole, target: SubtractionTarget, source: MasterMismatch }
CalibrationError::SampleDomainMismatch { target: SubtractionTarget, /* fields as today */ }
```
`Subtraction::resolve` takes the target; `MasterSubtraction` keeps the one `new` is given.

```rust
// crates/lumos/src/combine/normalization/measured_gain.rs  (new; replaces `StarGain`'s fields and `pair_fit::MeasuredGain`)
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeasuredGain { pub(crate) gain: f32, pub(crate) relative_error: f64 }
impl MeasuredGain {
    /// Each slot's own gain, or the one of the slot that measured best; `None` when none did.
    pub(crate) fn shared(measured: &[Option<Self>]) -> Option<ArrayVec<Self, 3>>;
}
// crates/lumos/src/combine/normalization/pair_fit.rs
#[derive(Debug)]
struct PairGains { slots: ArrayVec<f32, 3>, source: GainSource }
impl PairFit<'_> { fn gains(&self, scratch: &mut FitScratch) -> Result<PairGains, StackError>; }
fn lever_gain(..) -> Result<Option<MeasuredGain>, StackError>;   // None under MIN_LEVER_PAIRS
```
Responsibility: a pair's gains, decided once. Invariant "one source a pair": the type holds one `source`, so the `max` over slots goes. `StarGain::of` becomes `star_gain::measured(..) -> Option<ArrayVec<MeasuredGain, 3>>` through the same `shared`.

```rust
// crates/lumos/src/ingest/set_facts.rs
pub(crate) struct SetFacts {
    /// The first frame that states a domain, the first of an assumed scale, the first of another
    /// scale than the first's, and the first that states a unit.
    domains: ArrayVec<Stated<SampleDomain>, 4>,
    row_order: Option<Stated<RowOrder>>,
    cfa_type: Stated<Option<CfaType>>,
}
impl SetFacts {
    /// Check one light against the reference it is to be combined with; the error names both by their idx.
    pub(crate) fn check_pair(reference: (usize, &FrameFacts), light: (usize, &FrameFacts))
        -> Result<(), AdmissionError>;
}
```
Invariant "every two admitted frames convert": `check` asks `conversion_to` of each witness. The four are enough: a set relates pairwise exactly when all scales are equal or all are declared, the pedestals are all known or all unknown, and the stated units are one.

```rust
// crates/lumos/src/combine/rejection/trim_config.rs
pub(crate) fn counts(self, n: usize, min_survivors: usize) -> EndCounts;
```
Invariant `n − low − high ≥ min(min_survivors, n)`: gives one back from the end that drops more, from both when equal. `Trim` then never reaches `SortedSamples::nearest`.

```rust
// crates/lumos/src/memory/stage.rs, crates/lumos/src/memory/run_plan.rs, crates/lumos/src/frame_store/storage_tier.rs
pub(crate) struct Stage { /* as today, and */ pub(crate) set: FrameSet }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameSet { Stored, Read }          // stores a set of its own, or reads the one before

pub(crate) struct RunPlan { stages: ArrayVec<StagePlan, MAX_STAGES>, pub(crate) budget: Budget,
                            pub(crate) other_overcommit: u64, pub(crate) peak_bytes: u64 }
pub(crate) struct StagePlan { pub(crate) width: Width, pub(crate) resident_frames: usize }
impl RunPlan {
    /// `before_bytes`: what an earlier plan already keeps in memory until the first stage took it.
    pub(crate) fn of(frame_count: usize, before_bytes: u64, stages: &[Stage], budget: Budget) -> Self;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End { First, Last }
pub(crate) struct StorageTier { scratch: Option<RunScratch>, combine: CombineBudget }
pub(crate) struct SetTier<'a> { tier: &'a StorageTier, resident: Range<usize> }
impl StorageTier { pub(crate) fn set(&self, frame_count: usize, resident_frames: usize, end: End) -> SetTier<'_>; }
impl SetTier<'_> { pub(crate) fn store<B: FrameBuffers>(&self, place: usize, buffers: B, admitted: Admitted, set: SetKind)
    -> Result<Stored<B>, FrameStoreError>; }
```
Invariant "a frame's place alone says where it lies": residency is by the frame's place in the stage's order, no counter and no lock, so a run repeats exactly. `scratch` is `None` only when every set is whole in memory (made by `StorageTier::for_plan`). `StoredFrame` states per plane whether it is mapped, as today.

```rust
// crates/lumos/src/frame_store/stored_layout.rs
/// The bytes a frame nothing warped writes at most: its samples, a flag byte a pixel, each slot's stratified samples.
pub(crate) fn unwarped_write_bytes(info: &FrameInfo) -> usize;

// crates/lumos/src/frame_store/error.rs  (STO-4)
#[error("failed to use a scratch file in '{dir}'")] Scratch { dir: PathBuf, #[source] source: io::Error },
```

### Registration, detection and the color filter array

```rust
// crates/lumos/src/registration/final_fit/fit_catalogs.rs
/// `fitted`: the parameters the residuals were fitted with, 0 where they are about the seed.
fn excess_variance(candidates: &[Candidate], fitted: usize, scratch: &mut Vec<f64>) -> f64;
```
The unbiased excess: `max(0, median(dᵢ²·N/(N − fitted)/(2 ln 2) − vᵢ))`, `N = 2·candidates.len()`; 0 when
`N <= fitted`, where the residuals say nothing.

```rust
// crates/lumos/src/registration/ransac/sampling/mod.rs
pub(super) fn adaptive_iterations(
    inliers: usize,
    pairs: usize,
    sample_size: usize,
    confidence: f64,
    max_iterations: usize,
) -> usize;
fn guided_phase_iterations(pool: usize, sample_size: usize, config: &RansacConfig) -> usize;
```
Iterations that draw one all-inlier sample of distinct pairs with `confidence`. `debug_assert!(inliers <= pairs)`.

```rust
// crates/lumos/src/star_detection/deblend/mod.rs
/// Whether two peaks are nearer than `min_separation`, whose square saturates.
const fn too_near(a: USizeVec2, b: USizeVec2, min_separation: usize) -> bool;
```
The one separation test of both deblenders.

```rust
// crates/lumos/src/star_detection/centroid/covariance.rs
#[derive(Debug, Clone, Copy)]
struct PrincipalVariances { major: f64, minor: f64 }
impl Cov2 { fn principal(self) -> PrincipalVariances; }
```
The eigenvalues, `major >= minor` by construction.

```rust
// crates/lumos/src/image/error.rs, XTransPatternError
/// Markesteijn takes the other of red and blue three rows or three columns away.
#[error("invalid X-Trans colors: row {row}, column {col} does not swap red and blue three pixels on")]
ColorSwap { row: usize, col: usize },
```
`XTransPattern`'s only way in is `checked`, so a held pattern swaps both ways.

`DetectionDiagnostics` (`crates/lumos/src/star_detection/star_detector/detection_result.rs`) loses `median_snr`.

### The drizzle and the pipeline

```rust
// crates/lumos/src/drizzle/outlier_mask.rs
enum Verdict { Kept, LeftOut, Suspect, Hit }          // `Bound` renamed: a trail's pixel takes it too

impl<S: Samples> PixelTest<'_, S> {
    /// The verdict on a pixel at a bound the stack does not carry there.
    fn at_bound(&self, bounds: QualityFlags, around: QualityFlags, at: USizeVec2, stack: &BlotRows) -> Verdict;
    /// Whether the pixel's samples, on the stack's scale and summed over its slots, are at or below the blot's.
    fn at_or_below(&self, at: USizeVec2, stack: &BlotRows) -> bool;
}
```
The rule of `PixelTest::row`, after the coverage, excluded and weight checks. `under` is the flags of the stack pixel at `on_stack` (the `nearest` that `compare` already takes), `around` is `stack.flags(y)[x]`, `bounds` the frame pixel's `RESAMPLE_CARRIED` flags:
1. `bounds` not empty: `missing = bounds & !under`. `LeftOut` when `missing & !around != 0`, or when `missing != 0` and `at_or_below`. Else `Kept`.
2. `bounds` empty: `Kept` when `under` holds a carried flag, else `compare`.

`around` holds `under` unless its tap has weight 0, so case 1's first half is today's `Bound`. `PixelTest` borrows `stack.flags()` in `new`. `BlotRows` and its price stay.

```rust
// crates/lumos/src/image/metadata/image_metadata.rs
impl ImageMetadata {
    /// This image's metadata on another grid, `jacobian` the step in its pixels of one pixel there.
    pub(crate) fn on_grid(&self, jacobian: DMat2) -> Self;
}
```
Restates `pixel_size_x/y`: with `s = (x, y)`, a missing side standing in for by the other, the new x is `|jacobian.x_axis · s|` and the new y `|jacobian.y_axis · s|` (component products, then the length). A side that was `None` stays `None`. It is the one way the warp and the drizzle take metadata, so neither can copy the old size.

```rust
// crates/lumos/src/registration/resample/mod.rs
pub struct WarpResult { pub image: LinearImage, pub coverage: Buffer2<f32>, pub confidence: Buffer2<f32>,
    /// The source pixels one pixel of the image covers, at its middle.
    pub pixel_area: f64 }
// crates/lumos/src/frame_store/frame_buffers.rs
pub(crate) trait FrameBuffers { /* … */ fn pixel_area(&self) -> f64; }
pub(crate) struct NewFrame<I> { /* … */ pub(crate) pixel_area: f64 }
// crates/lumos/src/frame_store/stored_frame.rs, crates/lumos/src/combine/stack_frame.rs
pub(crate) struct StoredFrame { /* … */ pub(crate) pixel_area: f64 }
pub struct StackFrame { /* … */ pub(crate) pixel_area: f64 }
// crates/lumos/src/combine/combined.rs
pub(crate) struct FrameTerms { pub(crate) slots: ArrayVec<SlotTerms, 3>, pub(crate) pixel_area: f64 }
```
`|det J|` of the frame's warp, 1 for a frame stacked as it is. Written by `WarpResult::warp_into` alone; `WarpResult::new` starts it at 1. `SlotTerms::noise` stays in the light's own pixels: an interpolated sample has the noise of a light's pixel, so weights and bands must not move.

```rust
// crates/lumos/src/combine/combined.rs
pub(crate) struct Combined { /* … */ /// The samples the trail growth left out.
    pub(crate) trails: Option<TrailMasks> }
// crates/lumos/src/drizzle/stack_rejection.rs
pub(crate) struct StackRejection { pub(crate) bands: BlotRejection, scatter: Option<QualityMap>, trails: Option<TrailMasks> }
impl StackRejection { pub(crate) fn on_trail(&self, frame: usize, at: USizeVec2) -> bool; }
// crates/lumos/src/combine/measured_set/trail_masks.rs
impl TrailMasks {
    /// The bytes the marks alone hold.
    pub(crate) const fn marks_bytes(size: USize2, frame_count: usize) -> usize;
    pub(crate) fn marked_at(&self, frame: usize, at: USizeVec2) -> bool;
}
// crates/lumos/src/drizzle/planned_drizzle.rs
pub(crate) struct PlannedDrizzle { /* … */ /// The frames whose trails the drizzle reads, 0 for none.
    pub(crate) trail_frames: usize }
```
In `StackRejection`, so a drizzle asked to leave no outlier out ignores trails too.

```rust
// crates/lumos/src/drizzle/accumulator/input_map.rs, only if DRZ-3's run asks for it
impl SipPolynomial { /// No correction inside the box is longer.
    pub(crate) fn reach_over(&self, min: DVec2, max: DVec2) -> f64; }
```
`Outline` (the enum), `Outline::Rows` and `SIP_BOUNDARY_STRIDE` go; `BandScan::new` takes `Option<Corners>`.

### Image ops and the astro nodes

```rust
// crates/lumos/src/image_ops/stretch/mod.rs
pub enum StretchMethod {
    Auto { curve: AutoStretch, shadow_sigmas: f32, target_bg: f32 }, // unchanged
    Ghs {
        black_point: f32,
        /// `ln(D + 1)` of the published curve's `D`, in `[0, 10]`; 0 is the identity.
        strength: f32,
        local_intensity: f32,      // the published `b`, in [-5, 15]
        symmetry_point: f32,       // SP
        shadow_protection: f32,    // LP
        highlight_protection: f32, // HP
    },
}
```
What a caller sets. Ranges held by `Stretch::validate`. `GhsShape { d, b, sp, lp, hp }` stays as it is, the
formula's own letters, and is built in `Curve::of` alone, with `d: strength.libm_exp_m1()`.

```rust
// crates/lumos/src/image_ops/error.rs
pub enum OpError {
    // … unchanged …
    /// Every pixel measured holds `value`, so an auto stretch finds no background to tell from it.
    #[error("the image holds one value, {value}, and has no background to stretch")]
    Flat { value: f32 },
}
```

```rust
// crates/lumos/src/math/wavelet/data_smoother.rs
/// The starlet's smoothing over the pixels that hold data: normalized convolution
/// (Knutsson and Westin, CVPR 1993).
#[derive(Debug)]
pub(crate) struct DataSmoother {
    /// 1 at data, 0 at a fill.
    mask: Buffer2<f32>,
    /// The mask smoothed at the step in work.
    weight: Buffer2<f32>,
}
impl DataSmoother {
    pub(crate) fn new(size: USize2, is_fill: impl Fn(usize) -> bool + Sync) -> Self;
    /// Set `plane` to 0 at the fills, which `smooth` asks of its input.
    pub(crate) fn zero_fills(&self, plane: &mut Buffer2<f32>);
    /// `S(src)/S(mask)` at data, 0 at a fill; `S` is `atrous_smooth` at hole spacing `step`.
    pub(crate) fn smooth(&mut self, src: &Buffer2<f32>, dst: &mut Buffer2<f32>, step: usize);
}
```
The one smoothing that leaves fills out. The weight at data is at least (6/16)², its own share, so nothing
divides by 0. `math` does not import `image`, so fills come as a closure.

```rust
// crates/lumos/src/image_ops/denoise/mod.rs
struct Smooths {
    fine: Buffer2<f32>,
    smooth: Buffer2<f32>,
    coarse: Buffer2<f32>,
    /// `Some` for an image with `NO_DATA` fills alone.
    data: Option<DataSmoother>,
}
```
With `data`, every plane is 0 at a fill, so its coefficient is 0 and each rule removes exactly 0 there.

```rust
// crates/lumos/src/bg_mesh/nearest_ring.rs
/// For each tile of a grid, the measured tiles on the nearest square ring around it that holds any.
#[derive(Debug)]
pub(crate) struct NearestRing<'a> {
    size: USize2,
    measured: &'a [bool],
    radii: Vec<usize>,
}
impl<'a> NearestRing<'a> {
    /// `measured` holds a tile a place, row by row, and some tile is measured (debug assert).
    pub(crate) fn new(size: USize2, measured: &'a [bool]) -> Self;
    /// The idxs of the measured tiles on the ring of the unmeasured tile `idx`, never none.
    pub(crate) fn tiles(&self, idx: usize) -> Vec<usize>;
}
```
`BgMesh::distances_to_measured` and the ring walk of `fill_bad_tiles`, moved; each caller keeps its own rule
for joining the values (a median there, a mean here).

```rust
// crates/lumos/src/image/linear_image.rs, in place of `remap_intensity`
impl LinearImage {
    /// Move every pixel to its intensity in `mapped`, its hue kept.
    pub(crate) fn set_intensity(&mut self, mapped: &Buffer2<f32>);
}
```

```rust
// crates/lumos/src/pipeline/error.rs
pub enum AlignStackError {
    // … unchanged …
    /// A failure `source` states by a light's idx, with that light's file and, where it was
    /// compared with another light, that one's.
    #[error("light frame '{}'{}", path.display(), /* " against '…'" when `against` is some */)]
    Light { path: PathBuf, against: Option<PathBuf>, #[source] source: Box<AlignStackError> },
}
impl AlignStackError {
    /// The error with the files of the lights it names by idx; any other error as it is.
    pub(super) fn with_paths(self, lights: &[&Path]) -> Self;
}
// the idxs each error holds, matched in full so a new variant must be judged
pub(crate) struct LightIdxs { pub(crate) idx: usize, pub(crate) against: Option<usize> } // ingest/error.rs
impl AdmissionError { pub(crate) const fn light_idxs(&self) -> Option<LightIdxs>; }
impl StackError     { pub(crate) const fn light_idxs(&self) -> Option<LightIdxs>; }
```
`Light` is made at the two path entry points alone, so it never nests.

```rust
// crates/lens/src/astro/light_names.rs
/// The name a run's log gives each light: the shortest end of its path no other light's path has.
#[derive(Debug)]
pub(crate) struct LightNames(Vec<String>);
impl LightNames {
    pub(crate) fn of<P: AsRef<Path>>(paths: &[P]) -> Self;
}
impl Index<usize> for LightNames { type Output = str; }
```
Grows a colliding name by one folder at a time, bounded by the path's components; one path listed twice
keeps the same name twice.

### `common`, manifests and names

```rust
// crates/common/src/introspect/mod.rs
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Int,
    Float,
    Bool,
    Enum { /* type_id, display_name, variants, labels: as today */ },
}

#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue { Int(i64), Float(f64), Bool(bool), Enum(String) }

#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum IntrospectError {
    Integer { field: &'static str, value: i64, target: &'static str },
    Float { field: &'static str, value: f64, target: &'static str },
}

pub trait Introspect: Default {
    // the other items as today
    /// # Panics
    /// Unless `values` holds one value of its kind for each field, in field order.
    fn from_fields(values: &[FieldValue]) -> Result<Self, IntrospectError>;
}
```
Responsibility: a config's fields as data. A number outside its field's type is the one error; a wrong count, kind or variant name breaks the caller's contract and panics in the generated code. Keep each derive and message today's items have where the block does not differ. `IntegerKind`, `FloatKind`, `IntegerValue`, `IntrospectInteger`, both integer macros, `FieldKind::{Str, Option}`, `FieldValue::{Str, Null}` and `FieldDesc::required` go. `IntrospectFloat` keeps its two impls without `KIND`.

```rust
// crates/common-derive/src/kind.rs
pub(crate) enum Kind { Int(syn::Type), Float(syn::Type), Bool, Enum(syn::Type) }
```
Responsibility: how one field is described and read. Replaces `Kind` + `Scalar`. An `Option` or `String` field is a compile error naming the types the derive takes.

```rust
// crates/common/src/rng.rs, in `mod internals`
impl Rng {
    pub fn unit_f32(&mut self) -> f32; // beside `standard_normal`, body unchanged
}
```

### Tests

```rust
// crates/darkroom/src/core/io/document/mod.rs
/// All of `reader`, a document of at most `limit` bytes.
fn read_within(reader: impl Read, limit: u64, path: &Path) -> Result<Vec<u8>, DocumentLoadError>;
```
The one bounded read of a document. It reads to `limit + 1` and refuses that byte, so no size field is trusted.

```rust
// crates/lens/src/astro/nodes/stacking.rs
#[derive(Debug, PartialEq)]
struct StackRequest {
    config: AlignStackConfig,
    cosmic_ray: Option<CosmicRayConfig>,
    ingest: IngestConfig,
}
impl StackRequest {
    fn of(inputs: &mut [_], demand: &[_]) -> Result<Self, _>; // the types the lambda has, its error too
}
```
What the node's inputs ask for but the lights. It states every field of `AlignStackConfig`, without `..default()`, so a new field is a
compile error here. If a type lacks `PartialEq`, the tests compare its fields.

```rust
// crates/lumos/src/frame_store/disk_root.rs
/// Refuses `path` when `memory_backed` names the file system that keeps it in memory.
fn on_disk(path: &Path, memory_backed: Option<String>) -> Result<(), FrameStoreError>;
```

## Ownership graph

Every line is the target. `(new)` and `(changed)` mark what the plan does; what a line does not say is unchanged.

```text
main                                       crates/darkroom-app/src/main.rs
├─ owns the rayon pool `par-<idx>`, for the life of the process
└─ owns one front end: Window | McpWindow | McpHeadless

App                                        the frame thread owns it whole
├─ owns Session                            replaced whole with the document
│  ├─ owns OpenDocument
│  │  ├─ owns Document { GraphSet, views, sides, layout }
│  │  ├─ owns on_disk: Option<OnDisk { path, stamp, format (new) }>
│  │  └─ owns UndoHistory, revisions, the step buffer
│  ├─ owns MainWindow
│  │  ├─ owns BTreeMap<GraphId, GraphUi>
│  │  │  ├─ owns recorded_at (new) ─ by value → CanvasGeometry::rebuild
│  │  │  ├─ owns CanvasGeometry ─ owns measured: NodeId → Measured (changed)
│  │  │  └─ owns Gestures ─ owns CameraGesture ─ owns HeldDrag (new)
│  │  │     └─ shared Rc<[DragStart]> with the frame's intent and the undo step
│  │  └─ owns HashMap<ViewTarget, ImageViewer>
│  ├─ owns awaited: Option<Awaited { Open | Quit }> (changed, was opening)
│  └─ owns dialog: Option<DocumentDialog>
├─ owns RuntimeHost
│  ├─ owns RuntimeLibrary { Library ─ owns CustomType ─ owns picks (new);
│  │                        shared Arc<WorkerOutbox> → the preview func's lambda }
│  ├─ owns events_asked (new)
│  ├─ owns WorkerBridge
│  │  ├─ owns Worker { JoinHandle, shared Arc<Mailbox> → WorkerTask, each event task }
│  │  ├─ shared Arc<WorkerOutbox> → the worker's callback
│  │  └─ owns Option<BgRuntime>            joined, or abandoned after the patience
│  └─ owns Compiler
├─ owns RunState
│  ├─ shared Arc<CompiledGraph> → the worker, reports
│  ├─ owns nodes: ProgramId → NodeRunState { func (new), status, logs, ram }
│  ├─ owns instances: InstancePath → InstanceRunState { from: RanNode (new) }
│  └─ owns PreviewStore
│     ├─ owns entries ─ a replaced source ┐
│     └─ shared Arc<Shared> { Mutex<Queue { jobs, retired (new) ◄┘ }>, Condvar } → thread `preview`, which drops them
├─ owns LibraryScanner ─ owns Option<Followed { folder, FolderWatch, Option<OffFrame<Landed>> (changed) }>
├─ owns FileJobs { running: Option<FileJob ─ owns OffFrame<JobResult> (changed)>, next: Option<NextOpen> (new, one slot) }
├─ owns Option<ImageSave ─ owns OffFrame<Result<(), ViewCaptureError>>> (new)
├─ owns Recovery                           at most one write in flight
├─ owns handed_over: Option<PathBuf> (new) one slot, the last wins
└─ owns Requests { DocumentQueue, VecDeque<AppCommand>, held: Vec<HeldAsk> (new, empty between passes) }

palantir Ui state
└─ owns SessionField (new)                 one row a window

OffFrame<T> (new)
└─ channel Receiver<thread::Result<T>> (one message) ← its thread, which sends and then wakes

WorkerTask                                 a task on `darkroom-worker`, two threads
├─ shared Arc<Mailbox> { Mutex<Pending { sealed: VecDeque<BatchIntent> (new), intent, .. }>, Notify, CancelToken }
├─ owns ExecEngine
│  ├─ shared Arc<CompiledGraph> with the host
│  ├─ owns RuntimeCache { a RuntimeSlot a node, DiskStore, PathIdentities }
│  └─ owns Executor { a NodeRuntime a node ─ shared SharedAnyState with that node's event task }
├─ owns EventLoop: Off | Owed | Running(ActiveEventLoop ─ JoinSet, a task an armed event)
│  └─ a watch's task owns Unfired<'_> (new) ─ borrows the watch's Notify for the quiet window
└─ owns RunEpoch ─ channel watch::Sender<u64> → the event tasks

FolderWatch                                one for the library, one a Watch Directory node
└─ channel Sender<Infallible> → thread `folder-watch`, which ends when it closes

serve_headless | serve_window              the main thread
├─ owns SessionThread                      `mcp-session`; no longer waits for its session (changed)
│  └─ owns Session ─ owns Driver
│     ├─ owns the backend: a headless App, or a handle to the window's
│     └─ owns SessionDir { TempDir, FileLock } (new) ─ ShotFiles write under it
├─ detached thread `mcp-sweep` (new)       holds nothing of the session
└─ the reader and the writer ─ bounded channels, shared Arc<Unanswered>

AlignStackRun<'a>                          a call on a blocking thread; borrows its config
├─ owns StorageTier { Option<RunScratch>, CombineBudget } (changed)
│  ├─ the prepare stage borrows SetTier { places 0..r } (new)
│  └─ the warp stage borrows SetTier { places n−k..n } (new)
├─ owns DetectedLights, FrameRegistrar ─ MasterGrid ─ WarpScratch
├─ owns StoredSet ─ Vec<StoredFrame>, each in memory or mapped
│  └─ ChunkCopy for the mapped frames alone; `lumos-prefetch` and `lumos-reader` borrow the CancelToken (new)
├─ owns Combined ─ Option<TrailMasks> (new), moved into StackRejection for the drizzle
└─ owns DrizzleStage ─ Drizzler, MaskScratch, StackRejection { bands, scatter, trails (new) }
CalibrationMasters                         borrowed by the lights' workers
└─ PreparedFlat ─ shared Arc<FlatGain> with each calibrated light

Denoise | Hdr                              a call
└─ owns Option<DataSmoother> (new)         frames with fills alone
LocalContrast::map                         a call
└─ owns Vec<TileLut>, Vec<bool> measured ─ borrowed by NearestRing<'_> (new)

Libraw::unpack                             a call into C++
└─ owns CountingInput (new, on the stack) ─ borrows Libraw.file; LibRaw's input points at it for the call,
   marked as not LibRaw's to free, and the original is put back, or freed where LibRaw let it go on an error
```

What crosses a thread is an owned value, but for the shared cases below. An `OffFrame` closure takes its document,
folder or image by value and gives one result back, a panic included.

### Every shared case

Searched in shipped code for `Rc`, `Arc`, `Weak`, `RefCell`, `Cell`, `Mutex`, `RwLock`, `OnceLock`, `LazyLock`, atomics,
`static`, `thread_local` and channels. There is no `Weak` and no `RwLock`. Three change; `crates/simd` has none.

| Where | Who holds it | Verdict |
|---|---|---|
| common/src/cancel_token.rs:17 `Arc<AtomicBool>` | caller, run bodies, LibRaw hooks | keep | lifetimes overlap across threads; a flag alone, Relaxed right |
| common/src/logging/log_ring.rs:15 `Arc<Mutex<VecDeque<String>>>` | process logger, driver | keep | capped at 200 lines; only a push or drain under the lock |
| common/src/par/mod.rs:136,139 two `AtomicUsize` | the loop's workers, on the stack | keep | index claim and lowest failure; joined before the read |
| common/src/par/mod.rs:204 `Vec<Mutex<Option<T>>>` | the loop's workers | keep | each taken once, uncontended; moves items out in safe code |
| common/src/par/per_worker.rs:23 `Slot(Mutex<S>)` | one worker each, one outside slot | keep | `try_lock` on workers, so nesting fails instead of waiting |
| common/src/par/worker_pool.rs:9 `thread_local Cell<bool>` | tests' pool workers | keep | test-only mark of top-level code |
| common/src/fs/folder_watch.rs:71 `mpsc::Sender<Infallible>` | the watch, its `folder-watch` thread | keep | the drop is the end signal; not joined, by its doc |
| common/src/fs/folder_watch.rs:101,165 `Arc<dyn Fn>` | keeper thread, each system watcher's callback | keep | the system's watcher owns its callback and is replaced |
| common/src/fs/folder_watch.rs:157 `Arc<AtomicBool>` | callback, keeper | keep | one flag a watcher; polled |
| common/src/fs/mod.rs:298, fs/temp_dir.rs:52 `static AtomicU64` | whole process | keep | unique names in one process need one counter |
| common/src/platform/unix.rs:38 `child-reaper` thread | itself | keep | detached; waits on one child |
| common/src/task.rs:24, bg_runtime.rs, thread.rs | their callers | keep | counts and names are stated; a panic is resumed |
| simd | none | none | no shared state |
| scenarium/src/worker/mod.rs:30 `Arc<Mailbox>`; mailbox/mod.rs:21 `Mutex`, `Notify`, `CancelToken` | host, worker task, each event task | keep | three kinds of thread; one lock, no nesting, short |
| scenarium/src/worker/run_epoch.rs:9 `watch<u64>` | worker task, event tasks | keep | latest value wins; marks seen before firing |
| scenarium/src/worker/active_event_loop/mod.rs:21 `JoinSet` | worker task | keep | single owner; one task a source |
| scenarium/src/worker/worker_task/mod.rs:87 `Arc<dyn Fn(WorkerReport)>` | task, step sinks | keep | a blocking body can outlive the task |
| scenarium/src/runtime/node_step.rs:19 `Arc<dyn Fn>` | engine, blocking bodies | keep | same |
| scenarium/src/worker/run_summary/mod.rs:28 `Arc<RunSummary>` | worker, posted report | keep | `get_mut` reuses the buffer once the UI let go |
| scenarium protocol.rs:15,39,51, batch_intent/mod.rs:28, exec/engine/mod.rs:36 `Arc<CompiledGraph>` | host, mailbox, engine, `RunState` | keep | immutable, large, read on two threads |
| scenarium protocol.rs:119, batch_intent/mod.rs:50 `oneshot` | tests | keep | `cfg(test)` alone |
| scenarium/src/runtime/shared_any_state.rs:9 `Arc<Mutex<AnyState>>` | node runtime, its event task | keep | the guard is not `Send`, so none crosses an await |
| scenarium/src/decl/func/func_lambda.rs:59, event_lambda.rs:12,33 `Arc` closures | library, programs, tasks | keep | one body in many programs, called from `'static` futures |
| scenarium/src/data/dynamic_value.rs:39 `Arc<dyn CustomValue>` | cache, inputs, outbox, previews | keep | large immutable values with no last owner by rule; `ram_counter.rs` counts each address once while all live |
| scenarium data/codec/mod.rs:31,38, custom_type.rs:18, library/mod.rs:73, compiled_graph.rs:145, blob_target/mod.rs:66,86,134 `Arc` codecs | library, program, blocking jobs | keep | moved into `'static` blocking jobs |
| scenarium/src/graph/node/special/run_sinks.rs:21 `static LazyLock<Func>` | process | keep | constant data |
| scenarium `run_blocking`: disk_store/mod.rs:92,110; blob_target/mod.rs:69,89,141; path_identities.rs:63 | worker task awaits each | keep | one at a time; the job state moves in and back, no sharing |
| imaginarium/src/gpu/mod.rs:31-33 `OnceLock<ComputeKernel>` | the `Gpu` | keep | lazy pipelines behind `&self` |
| imaginarium/src/gpu/gpu_image.rs:116 `sync_channel(1)` | map callback, reader | keep | wgpu's callback shape; one message |
| libraw/src/libraw.rs:73 `AtomicBool` in boxed `Hooks` | LibRaw's OpenMP threads, decoder | keep | a C callback; read after the join |
| lumos/src/progress/progress_callback/mod.rs:13 `Arc<dyn Fn>` | stages, loop workers | keep | cloned into stages that each own a monitor |
| lumos/src/progress/stage_counter/mod.rs:20-23 atomics | one stage's workers | keep | one reporter at a time with no lock held in the callback |
| lumos/src/scratch_pool/mod.rs:87,178 `Arc<Mutex<Shelf>>` | pool, leases | keep | a lease outlives its stage; build and drop outside the lock |
| lumos/src/image/flat_gain/shared_gains.rs:13 `Mutex<Vec<Arc<FlatGain>>>`; frame_gain.rs:13, stored_gain.rs:22, prepared_flat/mod.rs:32 | frames of a set, loaders | keep | one plane for many frames; the key is computed before the lock |
| lumos/src/image/flat_gain/mod.rs:46 `OnceLock<GainKey>` | holders of the gain | keep | a cache of its own content; serial init |
| lumos/src/ingest/file_set.rs:39,56 `Mutex`, `Vec<Mutex<Probed>>` | loop workers | keep | one worker an index, so uncontended |
| lumos/src/ingest/frame_intake.rs:42 `OnceLock<FrameFacts>` | loop workers | keep | one writer a frame |
| lumos/src/frame_store/run_scratch.rs:23 `AtomicU64` | loaders | keep | names of files in one run's folder |
| lumos/src/frame_store/decode_cache/mod.rs:56 `Mutex<Vec<GainKey>>` | loaders | keep | held over one write on purpose, so a gain is written once |
| lumos/src/math/lanczos/lanczos_lut.rs:30, pixel_quadrature/mod.rs:153 `static OnceLock` | process | keep | constant tables too long to solve at compile time |
| lumos/src/combine/stored_set/mod.rs:350 `lumos-prefetch`, frame_read/frame_chunk.rs:129 `lumos-reader` | scoped threads | keep | joined in the scope; borrow, share nothing mutable |
| lumos/src/unsafe_send_ptr.rs `Send`/`Sync` pointer | loop workers | keep | disjoint writes, each use states it |
| lumos `PerWorker` users (dark_scale, defect_map, mrs_noise, norm_fit, mosaic_view, star_balance, prepared_frame, black_level, denoise, wavelet, cosmic ray, deblenders) | one worker a slot | keep | scratch reuse; no nested loops |
| lens/src/fs_watch/mod.rs:33 `Arc<Notify>` | watch callback, node state, event task | keep | one stored permit collapses a burst; the callback is the system's |
| lens/src/astro/nodes/calibration/mod.rs:212 `Mutex<Vec<CacheError>>` | one build | keep | the build is serial, but the `&dyn MasterCache` seam is a settled decision in lumos/AGENTS.md; a push alone under it |
| lens/src/config_node.rs:66 `Arc<[FieldKind]>` | the func's futures | keep | a `'static` future each call |
| lens `run_blocking`: fs_watch/mod.rs:116, astro/nodes/runtime.rs:37,67, image/nodes/io.rs:75,114 | awaited by the node | keep | values move in and back |
| darkroom/src/core/wake.rs:8 `Arc<dyn Fn()>` | worker, scan, watch, jobs, preview thread | keep | overlapping threads, none last by rule |
| darkroom/src/core/worker_outbox/mod.rs:33 `Mutex<Drained>` | worker thread, UI thread | change | replaced values move out and drop after the guard (SHR-2) |
| darkroom `Arc<WorkerOutbox>`: runtime_host/mod.rs:101, runtime_library.rs:20, worker_bridge/mod.rs:51, preview_func/mod.rs:43 | registry, preview lambda, bridge, worker callback | keep | the lambda must own its end; an undrained report closes a cycle through it, which one `App` a process holds until it exits (SHR-3, declined) |
| darkroom/src/core/shared_library/scanner.rs:34 `Arc<AtomicBool>` | watch callback, scanner | keep | one coalesced fact |
| darkroom/src/core/shared_library/scanner.rs:143 `mpsc`, `library-scan` thread | scan, scanner | change | becomes `OffFrame`: no wake on a panic today, and its cause is lost (SHR-1) |
| darkroom/src/core/io/document/file_job.rs:66,199 `Arc<JobProgress>` | job thread, UI | keep | two display counts and a cancel; Relaxed right |
| darkroom/src/core/io/document/file_job.rs:200 `mpsc`, `resource-job` thread | job, UI | change | becomes `OffFrame`: no wake on a panic today (SHR-1) |
| darkroom/src/core/recovery/mod.rs:159 `recovery-write` thread | recovery | keep | polled on a timer; joined |
| darkroom/src/gui/state/preview_store/job_queue.rs:14,20,40 `Arc<Shared>`, `Mutex`, `Condvar` | store, `preview` thread | keep | a waiting job is replaced in place, which a channel cannot do |
| darkroom/src/gui/state/preview_store/preview_converter.rs:131 `mpsc` | `preview` thread, store | keep | at most one result a job; wakes on its own end |
| darkroom/src/gui/app/quit_flag.rs:13, gui/dialogs/mod.rs:48 `Arc<AtomicBool>` | app, host or dialog | keep | one flag each; Relaxed right |
| darkroom/src/platform/macos/open_files.rs:30 `thread_local RefCell` | main thread | keep | an AppKit callback with no user data |
| darkroom `Rc<[DragStart]>`: graph_intent/mod.rs:101, group_drag/mod.rs:50, preview_drag/mod.rs:62, tie_widget.rs:260 | gesture, each frame's intent, undo | keep | no copy a frame; not serialized |
| darkroom/src/gui/state/run_state/mod.rs:210 `Option<Arc<CompiledGraph>>` | UI, worker | keep | the program the reports are of |
| darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/node_palette.rs:54, lib.rs:107 `static` | process | keep | constant data |
| darkroom-app/src/mcp/connection.rs:80-83 `sync_channel` 17 and 0 | reader, session, writer | keep | bounded by the 16 requests plus the end |
| darkroom-app/src/mcp/connection.rs:81,131,133,146,180 `Arc<Unanswered>`, two `Mutex`, `Condvar` | reader, writer, permits | keep | a permit travels with its answer; locks never nest |
| darkroom-app/src/mcp/mod.rs:67,71, server_end.rs:59, session_thread.rs:132,148,149,176 `sync_channel` | mcp threads | keep | each bounded: 1, 0, tellers, 16 |
| darkroom-app/src/mcp/session_thread.rs:23,298 `thread_local Cell`, `static Once` | session thread, panic hook | keep | the hook is process-wide and takes no user data |

## Call graph

One tree per entry point the plan touches. `[I/O]` marks a read or a write, `[alloc]` an allocation. An entry point that is
not here keeps its calls.

### The edit gate and the constant

```
GraphSet::reconcile / admit_binding
└── Library::const_satisfies(&InputDecl, &ConstValue) → bool
    └── InputDecl::accepts_const        non-finite → false; span; then
        └── DataType::accepts_const     Enum | Custom → Library::has_variant(data_type, name)

run output check: DynamicValue::fits(DataType) → DataType::accepts_const
                  with |t, _| matches!(t, DataType::Enum(_)), so a Custom output takes no name

Document::preview_stretch(ProgramId) → DisplayStretch
└── GraphSet::constant_at(path, Display) → Option<&ConstValue>   no alloc, at most 7 steps out

paste / place / update
└── Entered::parse → reconcile [alloc], one warn a repair
    └── bring_into → NewCompound.ghosted ┐
    └── take       → Taken.ghosted       ┴→ step → EditFacts.entered_ghosts → Requests::land → status bar
```

### Edits, clips and what a run said

```
RunState::apply_progress / replace_results → CompiledGraph::func_id(program_id) → FuncId  (absent: panic, a protocol violation)
  └ nodes entry: new(func) when absent or of another func, then the status, logs, ram   [alloc: map entry]
NodeCtx::resolve → run_state.node(id, decl.func()?.id()) | run_state.instance(document, library, path)
  └ instance → Document::program_func(library, from.program_id) == Some(from.func)       (≤ 8 map lookups, no alloc)
driver Report::run → the same two calls; NodeRun::of names a port by decl.ports().input(id)
dock_panes viewer → Document::program_func → run_state.node → status, else ExecStatus::None

Clip::copy → Carried::of per placed compound; carried.manifest(library).with_types(document's types)
Clip::paste → Entered::parse(.., CarriedFrom::Clip, ..) → bring_into → Plan::bring → trial commit → Plan | PasteError
NodePalette::placed → Entered::parse(.., CarriedFrom::Library, ..) → BroughtIn → Plan::bring
CompoundIntent::Update → Entered::parse → library_digest(id), take(id), bring_into; learns `brought.type_names`
is_held(document, entering, entered, theirs, from):
    held == entered || held == theirs.digest(id) || (from == Library && SyncState::of(..) == InSync)
```

### The worker and how the editor asks

```
Mailbox::post(msgs) → Pending::push(msg)
├ Clear        → each batch wind_down; if intent.owes_cache_work(): sealed.push_back(take(intent)); intent.push(Clear)
├ SetDiskStore → if intent.owes_cache_work(): sealed.push_back(take(intent)); intent.push(msg)
└ else         → intent.push(msg)                   Update no longer touches seeds.events

Mailbox::take_into(intent) → Taken
├ shutdown: each batch wind_down; an `intent` owing no cache work is cleared; the token is NOT reset
├ sealed.pop_front(), else swap with `intent`
├ empty → Shutdown if shutdown, else Nothing
└ posts are left, or shutdown → wake.notify_one(), so the next wait ends at once

WorkerTask::apply_intent
├ transition; Stop|Rebuild → end_event_loop (joins the tasks; voids nothing by itself)
├ transition == Stop || cleared → void events, batch's and mailbox's
├ clear
├ install(compiled) → retain events, batch's and mailbox's, by compiled.keeps_event(engine.compiled(), e); engine.install
├ store, prune, headroom, evict, flush              unchanged
├ kind = intent.run_kind(); refresh joins the seeds
└ execute(transition, kind) → Activity { run: Some(kind), event_loop }

App::spend_run → run(Previews) → RuntimeHost::refresh
├ worker.cancel_refresh()                           always, also when nothing is sent below
├ !has_live_preview && !events_asked → return       no compile
├ compile_for_run; seeds
├ seeds.is_empty() && !events_asked → return
└ send_run(program, RunAsk::Refresh(seeds))         no seeds: the install re-arms the loop, the fence answers

RuntimeHost::run_once → worker.cancel_refresh(); compile_for_run; send_run(.., Sinks)
```

### The engine, its cache and memory

```
ExecEngine::execute
  resolve::sweep
  RuntimeCache::release_dead_outputs(compiled)      new, before the run
  Executor::run
  RuntimeCache::release_dead_outputs(compiled)      stays: values the run made without a key

RuntimeCache::evict(program, seeds) → CacheEviction
  seeds → their slots' digests → every slot holding one of them → Cone::of → remove_nodes [I/O]

StampJob::stamp(path) → FsPathId, StampError
  fs::metadata [I/O] → dir: collect_files | file: FileIdentity::of(path) [I/O]
  collect_files, per entry: link to a file → FileIdentity::of(entry.path())
                            else           → FileIdentity::of_entry(entry)

SystemMemory::available → os::available_memory
  host_statistics64, pressure() → reclaimable_pages × page size

Image::take_interleaved / take_planar(value)
  last holder → moved | shared, same layout → par_clone [alloc] | other layout → repacked, as now

PreviewStore::{land, remove, clear, reconcile} → Jobs::retire(values)
Inbox::next: lock → take retired → unlock → drop → lock → pop job or wait
```

### Files, recovery and jobs

```
document::write(FileRef, SaveTarget, extra, progress) → Result<SaveReport, DocumentSaveError>
├─ bundle (ZippedRon) · SavedPaths::apply(format) · encode_text                       [alloc]
├─ AtomicFile::new → DocumentFormat::write(&mut AtomicFile, …)                        [I/O]
├─ AtomicFile::seal → SealedFile                                                      [I/O: metadata, full sync]
├─ check_replaced(path, replace) → DocumentWriteError::ChangedOnDisk                  [I/O: one stat]
└─ SealedFile::replace                                                                [I/O: rename, folder sync]

prepare_destination(file, destination, mode) → io::Result<()>
├─ the write open as today (a read-only file still refuses)
├─ set_permissions only where the modes differ; its error is the save's
└─ Durable: File::open(destination) → platform::carry_metadata; an unreadable destination is passed over

Recovery::open(folder) → io::Result<OpenedRecovery>
├─ FileLock::lock_within(folder.lock, CLAIM_WAIT_MAX); None or Err → left and unread empty
├─ claim_left: each session alone; an error is an UnreadCopy, and the loop goes on
└─ RecoveryCopy::claim(own new id)?

App::load_document(path, remember) → Transition
└─ needs_unpack → session.awaited = Open(remember); jobs.open(path, decoded) → Started
   FileJobs::open: none runs → start. Else next = this one, and the running job is cancelled if it takes one.
   FileJobs::poll: a job ended → start `next` if there is one. The ended job's result is returned, except that of
   a pack or an open which `next` superseded: None.

App::quit → Transition
├─ jobs.is_exporting(): jobs.cancel(Open); awaited = Quit; the status word; → Started
└─ else save_preferences, end_recovery, raise → Done
App::land_job: Exported(Ok) with no missing line, and awaited Quit → the revision stands and no dialog is up:
               carry_on(Waiting{Quit, dont_ask_again}); else guard_discard(Quit)
               Exported otherwise → awaited Quit is dropped; the message stands in the window
```

### The open field, the status bar and the session

```
App::record(pass)
├─ sweep, run_commands                                    land_job → land_open: hold(LandOpen) where it would carry on unasked
├─ pass != Second: handed_over.take() → hold(App(OpenAt))     handed back → guard_discard at once
├─ First: answer_close_request → keep_open, hold(App(Quit))   handed back → guard_discard at once
├─ Session::open_pass → read_chords → keeps_edit ? raise : hold(Chord)   handed back → raise at once
├─ run_commands, dialog if asked
├─ Session::record → the field commits → document tier → drain
├─ release_held                                           [new] before the pass's own app commands; [I/O] as each command does
│   ├─ Chord(c)  → Session::raise → drain                 availability and GraphCtx read here, after the commit
│   ├─ App(c)    → run_command
│   ├─ LandOpen  → land_open                              content_revision now tells the draft
│   └─ any ran   → Requests::owe_relayout                 pass B paints the result
└─ run_commands, dialog if not asked, spend_relayout …    as today
```
With no field in session every ask runs where it runs today, in one pass.

### The canvas

MainWindow::input(ui, stage)
      Gestures::escape_scope(panes shown)                       once, as today
      per pane: Gestures::pointer_claim(the other panes shown)  inside the loop, so a latch of this frame counts
      GraphUi::input(ui, escape, others, stage)
        read_input → CanvasInput
        CameraGesture::input → Viewport                         `follow` first, ahead of the Esc
        before_geometry
        CanvasGeometry::rebuild(ui, graph_ctx, recorded_at)
        Gestures::input                                         every latch, `added` and `act_on` behind `may_act`
        finish_geometry
        answer_ask(ui, graph_ctx, stage.out)                    Rename: SetViewport when hidden, then start_editing
    GraphUi::settle: open_pass → rebuild → Gestures::settle → finish_geometry
    GraphUi::record: owe_relayout when `recorded_at` changes → as today
    Requests::owe_after(facts): owes the relayout for `facts.definition`

`rebuild`, per id of `view().node_placements`, with `cur` the current revision:

    body has a layout rect: store the size; resolve the node; record its glyphs;
                            if laid_out == cur and of.definitions != cur, stamp (cur, NodeShape::of(node))
    no rect, no entry:      unmeasured, as today
    no rect, of.definitions == cur: nothing (one lookup, one compare, no resolve)
    no rect, else:          the shape matches → stamp cur; differs or `of` is None → remove the entry

A removed entry makes the cull keep the node, which records hidden, and `has_unmeasured` owes the pass that
measures it: the path a new node takes.

### The driver

```
mcp::serve_headless(document, size, scale, log) → ExitCode
├─ threads::spawn("mcp-sweep", session_dir::sweep_left)            [I/O off every path]
├─ SessionThread::start(make, ends) → SessionThread                returns at once
│   └─ on `mcp-session`: install_hook → catch(make)
│       ├─ Ok(Ok(driver))  → Session::Live
│       ├─ Ok(Err(error))  → logged as an error, Session::NotStarted(why), ends ← NotStarted
│       └─ Err(panic)      → Session::Ended(Panic), ends ← Session(Panic)
│       then run(tasks, session): the calls taken in meanwhile
├─ Connection::stdio().serve(tasks, ends, SessionOrClient) → ServerEnd
└─ NotStarted | Session(Panic) → FAILURE, else SUCCESS

mcp::serve_window(config, log) → ExitCode
└─ run_driven's closure, on the main thread:
    SessionThread::start(Driver::window) → sessions.send(session) → spawn("mcp-server", serve(tasks))

Driver::over(backend, log) → Result<Driver, DriverError>
├─ SessionDir::create_in(env::temp_dir())                          [I/O], DriverError::Io
└─ backend.settle("the launch")
    ├─ Err(Quit | WindowClosed) → Err
    ├─ Ok | Err(WindowHidden)   → Ok(driver)
    └─ Err(other)               → tracing::warn!, Ok(driver)

State::of(app, ui, detail, nodes) → State
├─ Room::default()
├─ report.graph(active, &mut room)        the active graph first, so it is the last to be cut
└─ report.graph(each other, &mut room)    placed in the order as today: main, then compounds by id
```

### imaginarium and the image nodes

```
RasterFormat::decode(source, max_bytes) → Result<InterleavedImage, CodecError>
└─ load_tiff
   ├─ file_len = seek to end, seek back                         [I/O]
   ├─ Decoder::new(input)                                       default limits, 256 MiB
   ├─ TiffHeader::read(&mut decoder, file_len, max_bytes)       [I/O] all tags; Oversized, Unallocatable, TiffChunkRange, TiffExtraSamples
   ├─ decoder.with_limits(header.limits)
   └─ read_image → tiff_image → oriented                        [I/O][alloc ≤ max_bytes]

LoadCtx::{preview, linear}(path) → raster::read(source, format) → RasterLoadError

Image::preview_rgba8(size, Auto) → Result<InterleavedImage, DisplayStretchError>
├─ planar()                       borrowed when planar; [alloc] one planar copy when interleaved
├─ AUTO.method.fit_channels(planes, flags)          ≤ 1,000,000 samples a channel
└─ Preview::mapped_planes_to_rgba8(planes, |c, row, out| curves.map_row(c, row, out))

Convert, Save Image → Image::converted(format)
├─ interleaved: InterleavedImage::convert_to
└─ planar: PlanarImage::convert_to                 a row buffer per worker
```

### Loading frames

```
LoadCtx::linear / preview (TIFF)  → LinearImage | LoadError
└ raster::linear | preview                       [I/O] [alloc]
  ├ FloatScale::resolve(FloatHeader::default())  → SampleScale | ScaleRefusal
  ├ SampleScale::check_maximum(largest sample)   → () | ScaleRefusal
  └ divide the planes in place where divisor ≠ 1, state the domain

SelectedFits::of → SelectedFits | FitsLoadError
├ domain_keywords::read only where image.tiles() is None
└ FitsHduDesc::plan → FloatScale::resolve(FloatHeader { DATAMAX, PEDESTAL })
SelectedFits::read → read_planes, one plane at a time where no tile spans planes [I/O]
└ SampleScale::check_maximum, then decoded(SATURATE)

Load Astro Image → SensorChoice::decode(FullScale) → LoadCtx::preview
└ FitsFile::preview → refuse_mosaic where the pattern is Inferred
```

### Raw files and `simd`

```
Libraw::unpack(&mut self, threads) → Result<(), LibrawError>            libraw.rs
├─ shim::libraw_lumos_sensor_data → SensorData
├─ SensorData::stated_end(decoder name, raw size) → Option<u64>
│  └─ Some(end) > file.len() → Err(Truncated), before any decode
├─ shim::libraw_lumos_unpack(handle, file, &mut missing) → code         code ≠ 0 → Err(Unpack), as today
├─ stated_end was None and cut(missing) → Err(Truncated)
└─ tiles unreadable or hooks.corrupt → Err(CorruptData), as today

BlackLevel::from_libraw(&LibrawBlack) → Result<BlackLevel, BlackLevelError>
├─ masked means, where they truncate to black + cblack    (any file)
└─ else DNG levels, where each is within one ADU
```

### Combining and calibration

```
MasterBuild::run
├─ master(Bias), master(FlatDark)                       [I/O]
├─ subtraction::without_own_bias(FlatDark, ..) → CfaImage | CalibrationError
├─ subtraction::flat_subtractors(bias, flat_dark) → ArrayVec<Subtractor, 2>   (subtractors and cache key both)
└─ master(Flat, ..)                                     [I/O]
CalibrationMasters::from_images → the same two, then its filter of what the flat already lost
└─ subtraction::without_own_bias(Dark, ..); a dark that still holds its bias drops the bias from the set → Additive::of

FrameRegistrar::park
├─ SetFacts::check_pair((idx, reference), (idx, light)) → AdmissionError   (new, before the warp)
├─ warp
└─ PairFit::fit → FrameNorm | StackError
   ├─ gains: stars → else every slot's lever_gain, MeasuredGain::shared → else conversion_to(reference).gain
   └─ per slot: gather again, BgFit
AlignStackRun::detect → …, SetFacts::check_set(all lights) → AdmissionError   (new, before any warp)

StoredSet::process_chunks
├─ ChunkCopy::fill(frames, range, cancel) → Result<(), Cancelled>   [I/O]
└─ reduce(views)
```

### Registration, detection and the color filter array

```
ModelSearch::select_by_gric(sip) → Result<FinalFit, RegistrationError>
├─ FitCatalogs::fit(seed, model, radius) → FinalFit            per candidate
│  └─ excess_variance(candidates, 0 | model.parameter_count(), scratch) → σₑ²   0 on the first pass
└─ scale = σₑ² of the most general fit with 3·k <= 2·matches, else of the simplest fit

prepared_frame::channel_noise(image) → [Option<f32>; 3]         every Some is above 0, both routes
└─ inverse_variance_weights(sigmas, shares) → [f32; 3]

StarBalance::measure(mosaic) → Option<StarBalance>
├─ unflagged = derived.unflagged_saturation(), step = derived.quantization_sigma()   read once
└─ TileCells::measure   a cell is out where flagged or at or above `unflagged`;
                        σ of a color = max(σ of its MAD, step/√(its photosites a cell))
```

### The drizzle and the pipeline

```
WarpResult::warp_into(image, warp, scratch)
├─ jacobian = warp.jacobian(middle of the output)
├─ metadata = image.metadata.on_grid(jacobian); derived.after_resample() where the method interpolates
└─ pixel_area = |det jacobian|

MeasuredSet::process_chunked → CombineOutput { …, trails }     Combiner::reduce → Combined { …, trails }
EffectiveGain::add(&FrameTerms)      electrons × pixel_area
DrizzleStage::finish                 metadata = stack.metadata.on_grid(diagonal(1/scale)); the gain's 1/scale² stays

OutlierMask::of(frame, idx, stack, terms, rejection, scratch) → Option<OutlierMask>
AlignStackRun::stack(lights)         a one-file run → detect → register_warp_and_stack
```

### Image ops and the astro nodes

```
LocalContrast::apply(&self, &mut LinearImage) → Result<(), OpError>
├─ map(Intensity) → Result<Buffer2<f32>, OpError>           [alloc 1 plane]
│  ├─ TileGrid::luts(Intensity, clip_limit) → Result<Vec<TileLut>, OpError>   NoData: no tile measured
│  │  └─ NearestRing::tiles(idx) → Vec<usize>               only for unmeasured tiles
│  └─ TileGrid::apply(…) → Buffer2<f32>                     unchanged
└─ LinearImage::set_intensity(&mut self, &Buffer2<f32>)     was remap_intensity(closure)

Denoise::denoise_channel
└─ starlet_step(data: &mut Option<DataSmoother>, src, dst, step)
   ├─ None → wavelet::atrous_smooth                         today's path, same bits
   └─ Some → DataSmoother::smooth

AlignStackConfig::{align_stack_paths, calibrate_align_stack_paths}
└─ run.stack(files).map_err(|error| error.with_paths(&light_paths))

Stack Lights node, after the run
├─ LightNames::of(&lights) → summary, dropped_warning
├─ fallback_warning("lights", &Combine, count) → Option<String>, also called by Build Masters for each role
├─ combine_notes(&CombineReport, light_count) → Vec<Note>    (and the sample count, for VOP-2)
└─ drizzle_warning(&DrizzleReport) → Option<String>         from result.drizzled's report
```
`Note` is a private `enum Note { Info(String), Warn(String) }` in `stacking.rs`.

### `common`, manifests and names

```
Introspect::from_fields(&[FieldValue]) -> Result<Self, IntrospectError>   [generated]
├─ let [v0, v1, ..] = values else panic!("`Knobs` has N fields, given {len}")
├─ Int:   <T>::try_from(*n)      -> Err(IntrospectError::Integer { target: stringify!(T) })
├─ Float: IntrospectFloat        -> Err(IntrospectError::Float { .. })
├─ Enum:  T::from_variant(name)  -> None => panic!, naming field and variant
└─ any other kind                -> panic!("field `name` holds {other:?}, not a ..")
```
The default of an integer field leaves as `i64::try_from(..).expect(..)` in the derive; lens's own `expect` at `config_node.rs:189-192` goes.

### Tests

`read_text(path)` and `unzip(archive)` → `read_within(reader, MAX_DOCUMENT_BYTES, path)`; `encode_text` keeps its `fits`.
The stacking lambda → `StackRequest::of(inputs, demand)` → the run.

## Module layout

The crates and their arrows stay:

```text
common        → common-derive
simd          → nothing
scenarium     → common
libraw        → common
imaginarium   → common, simd
lumos         → common, simd, imaginarium, libraw, fits-well
lens          → common, scenarium, imaginarium, lumos
darkroom      → common, scenarium, imaginarium, libraw, lens, palantir
darkroom-app  → common, darkroom, palantir
```

Three rings are cut, each within one crate:

```text
crates/imaginarium/src     color ← error ← interleaved ⇄ planar ← codec, gpu ← ops        (MOD-4: each error by its module)
crates/darkroom/src/gui/pane/graph_ui                                                      (MOD-1)
  canvas, canvas_input, selection, wid ← canvas_bg, empty_hint, scene ← draw_ctx, unsettled_ctx ← canvas_ctx
    ← probe ← draw ← gesture ← node_ui ← pane_header
crates/darkroom/src/gui
  dialogs, node_key, path_type, state ← format, port_ref ← theme ← frame ← graph_ctx ← command ← widgets ← pane
    ← main_window ← app
crates/darkroom/src/core/io/document                                                       (MOD-5)
  job_progress ← resources, document_format ← file_jobs
```

`ModuleOrder` tests hold the two orders of `gui` once MOD-1c lands. The rings that stay are each one unit: a type with
its satellites, its conversions or its errors (`simd`'s vector types, `interleaved` and `planar`, scenarium's `graph_set`
and `disk_store`, common's `fs` and `platform`), an entry point that is a method of its config by a recorded decision
(lumos's `combine`, `drizzle` and `pipeline`), lumos's `image` and `io`, which its `ModuleOrder` test keeps, and the `mcp`
folder of `darkroom-app`, one private unit.

### Files, by area

#### The edit gate and the constant

- Deleted: `crates/scenarium/src/decl/value_domain/value_variant.rs` and its export in `crates/scenarium/src/lib.rs:46`.

#### Edits, clips and what a run said

No file added, split or deleted. `node_name` moves from `crates/darkroom/src/gui/format/mod.rs` into `Document`, its test with it.

#### The worker and how the editor asks

- added: `crates/darkroom/src/core/off_frame.rs`; `crates/darkroom/src/internals/module_order.rs` lists it in core's second tier, after `wake`.
- nothing moved or split.

#### The engine, its cache and memory

- added: `crates/lumos/src/internals/metadata.rs`
- moved: `FileId` from `crates/common/src/fs/file_identity/mod.rs` to `crates/common/src/platform/mod.rs`

#### Files, recovery and jobs

- `crates/darkroom/src/core/io/document/file_job.rs` → `file_jobs.rs`, and `job_progress.rs` with `JobProgress` out of it.
- `crates/darkroom/src/gui/app/opening.rs` → `awaited.rs`. New: `crates/darkroom/src/gui/app/image_save.rs`, `crates/darkroom/src/gui/dialogs/dialog_start.rs`.
- Nothing is deleted. `common::fs` needs no new file.

#### The open field, the status bar and the session

Added: `crates/darkroom/src/gui/frame/held_ask.rs`. None moved or deleted.

#### The canvas

- New: `crates/darkroom/src/gui/graph_ctx/node_shape.rs`; `crates/darkroom/src/gui/pane/graph_ui/probe/mod.rs`.
- Moved: `gesture/breaker_ui/breaker_probe.rs`, `gesture/breaker_ui/scribble/`, `gesture/tie_ui/tie_probe.rs`,
  `gesture/tie_ui/tie_line.rs`, `gesture/segments.rs` to `crates/darkroom/src/gui/pane/graph_ui/probe/`. Their `pub(super)` items become `pub(crate)`.
- Moved: `band_wid`, `zoom_control_wid` from `pane_header/mod.rs` to `wid.rs`, `pub(crate)`.

#### The driver

- Added: `crates/darkroom/src/driver/session_dir.rs`, `crates/darkroom/src/driver/listed.rs`.
- No file moved or split.

#### imaginarium and the image nodes

- added: `crates/imaginarium/src/codec/tiff_header.rs`, `crates/imaginarium/src/planar/plane_mut.rs`,
  `crates/scenarium/src/decl/func/refused_value.rs`, `crates/lens/src/inputs.rs`
- moved: `CodecError`, `TiffSampleType` → `crates/imaginarium/src/codec/error.rs`; `GpuError` → `crates/imaginarium/src/gpu/error.rs`;
  `run_blocking_op`, `run_cancellable` → `crates/lens/src/blocking.rs`
- deleted: `ops/{affine_warp,blend,contrast_brightness}/pipeline.rs`

#### Loading frames

- Added: `crates/lumos/src/io/sample_scale.rs`, with the constants and scale types moved from `io/fits/decode/plan.rs` and `FitsFloatScale` from `io/fits/fits_load_config.rs`.
- `StackProduct::fill_where` and its test move to `drizzle/gated_product.rs`.

#### Raw files and `simd`

- Added: `crates/libraw/src/sensor_data.rs`, `crates/simd/src/backend/{avx2_fma,neon}/gather.rs`.
- Deleted: `is_bound`, `compare_swap_max`, `compare_swap_min` in `crates/simd/src/backend/portable/mod.rs`.

#### Combining and calibration

- Added: `crates/lumos/src/combine/normalization/measured_gain.rs`. Nothing moves or splits.

#### Registration, detection and the color filter array

No file is added, moved, split or deleted.

#### The drizzle and the pipeline

No file is added, moved or deleted.

#### Image ops and the astro nodes

- added `crates/lumos/src/math/wavelet/data_smoother.rs`, `crates/lumos/src/bg_mesh/nearest_ring.rs`,
  `crates/lens/src/astro/light_names.rs`
- deleted: `WeightingChoice`, `LinearImage::remap_intensity`, `smooth_data` of `hdr/mod.rs`, `file_name` of
  `nodes/stacking.rs`, two `From<…LinearImage> for InterleavedImage`

#### `common`, manifests and names

- deleted: `crates/common/clippy.toml`
- moved with their type (DOX-2): lumos `registration/warp_transform/footprint.rs` → `warp_footprint.rs`, `memory/footprint/` → `memory/memory_footprint/`, `memory/stage.rs` → `memory/memory_stage.rs`, `combine/measured_set/median_rows.rs` → `band_medians.rs`; darkroom `gui/frame/framing.rs` → `view_framing.rs`; lens `node_spec.rs` → `node_listing.rs`, `astro/config/full_scale.rs` → `fits_full_scale.rs`

#### Tests

No file is added, moved or deleted but the snapshot of TSL-15.

## Decisions

Each choice, what was refused, and the source. "Own reasoning" says that no outside practice settled it. "The
owner's answer" marks one that was put to the owner; the rest follow from the research.

### The edit gate and the constant

- **An entered graph is a level, whatever it holds**: refused, a gate on path length beside the one on levels, two bounds on one thing. Own reasoning.
- **A config type's picks sit on the type**: the reason `EnumVariant`'s doc gives for labels (`enum_type.rs`: "a document that exposes a port would keep it") holds for the picks. A search finds `Preset::input` as the only shipped maker of a `ValueVariant`, always a name on a `Custom` type. Refused: narrowing each interface's copy at load, which keeps two lists to compare; following an interface port to the inputs it feeds, a second gate; a fallback in `Preset::resolve`, which runs with a pick nobody made.
- **No binding is the one spelling of "not set"**: refused, teaching each reader `Null`, which the next reader forgets. Own reasoning.
- **An unnamed port always moves to an id derived from its old one**: the module already says a port id is a key only within one declaration. Derived, not random, as `Entered` compares digests of definitions it has just moved. Refused: keeping the id until it clashes, which a later version does. Own reasoning.
- **Finiteness is asked of an input's constant, not of a type's value**: `DynamicValue::fits` shares `DataType::accepts_const`, and a node that computes an infinity would fail as mistyped. Own reasoning.
- **A view value out of reach is reset, not clamped**: as `GraphView::repair` treats a non-finite one. Bounds hold at the load alone for positions; an edit keeps its finite check, as gestures add screen distances to a value in range. Own reasoning.
- **Ghosts made on entering are counted on the step**: facts already flow from steps to the status bar. Refused: a second channel from each of the three callers; counting every ghost the definition holds, which warns about the author's own.
- **The picks and `Null` leave the file format in one change** (the owner's answer), as `AGENTS.md`, "No backward compatibility", has it. Refused: keeping both, with `reconcile` dropping picks the fed func lacks and `accepts_const` refusing `Null`, which leaves two lists of one thing and a dead variant that each new reader must know. Cost, once: a project whose compound exposes a preset input does not open, and saved `synced` digests stop matching, as both changes renumber enum variants in the binary form they hash (bitcode 0.6.9, `src/serde/ser.rs:241-253`), so each library copy reads as changed until it is updated or published.

### Edits, clips and what a run said

- **A run's row holds the func that ran, and shows only where that func stands.** The row, not the program, is asked: after an install the program holds the new func while the row is still the old run's. An undo of the Replace brings the result back, as `run_state/mod.rs` wants of an edit ("Sweeping on delete would make delete-then-undo the one edit that discards results"). Refused: clearing the row on Replace, which that undo loses; `CompiledGraph::func_id` read at lookup, wrong once a new program installs; a new node id on Replace, against the recorded decision that it keeps the id. Own reasoning.
- **An instance shows its fold while the node its status came from stands.** Make Unique keeps the inner node ids and funcs, so its results stay. Refused: the compound's id in the fold, which Make Unique changes while each node inside keeps its result; asking every folded node, a walk per instance per frame. Cost: a delete of that one inner node hides the instance's status until the next run. Own reasoning.
- **A missing port is named by its `PortId`**, as every wire, constant and saved declaration names it. Refused: the position with a bounds check, which would name a wrong port of the new func. Own reasoning, from `scenarium`'s port-id rule.
- **Expand hands on what the compile hands on.** From a disabled instance, a value or an event that only passes through joins nothing; a wire from a node that was inside stays, as that node is placed disabled. The consumer keeps its declared default, as when the instance is deleted. Refused: a ghost, which the next load makes live again. Own reasoning, from `lower` and `collect_triggered` in `crates/scenarium/src/exec/compile/mod.rs`.
- **A constant becomes a default through the coercion a run reads with**, so each instance goes on as it ran. Refused: `Strictness::Authored` for defaults, which lets a library declare a `Bool` default on an `Int`, what `accepts_const` states it is there to catch. Own reasoning.
- **A definition is held when the held one equals either form, the file's or the entered one.** Refused: comparing with the output paths taken out of both, a third form to compute and to keep in step with `entering_paths`. Own reasoning.
- **One struct is what travels**, serialized as it is. Refused: adding `locked` to `ClipCompound`, which leaves the two lists that lost it. `follows`, `shared` and `synced` stay behind on a paste: they speak of a library folder the receiver may not have, and `Synced` is not true of a copy no library gave.
- **A clip names the types its whole document names.** Refused: a walk of the fragment's own ghosts, a second `named_types`; the cost is a few names nothing in the clip uses, which `type_names.rs` calls unseen.
- **The lowest free number is found in one pass** over the held names, into a set of the numbers on the base. Refused: a counter kept beside the graph, a second source for what the titles say. Own reasoning.
- **A paste is centered on the pointer, or on the pane's center where the pointer is outside it, and steps by (32, 32) while a node already stands at exactly that place** (the owner's answer): the rule Add Node has here, and Blender puts the center of the copied nodes' bounds at the cursor ([`clipboard.cc`](https://github.com/blender/blender/blob/main/source/blender/editors/space_node/clipboard.cc)). Refused: the place it was copied from, stepped, and the view's center when that is out of view, as [Figma](https://help.figma.com/hc/en-us/articles/4409078832791) has it, two rules with an "in view" to define; today's offset, stepped, which still lands out of view in another graph. Cost: a paste no longer lands beside its original; Duplicate does.
- **Replace keeps a node disabled where the new declaration is one the editor can switch**, a sink (the owner's answer), so a disabled Save replaced by another does not write on the next run; any other comes in enabled, as nothing could enable it. Refused: a replacement that is always a new node, enabled. Own reasoning.
- **A retyped interface port converts its default by `ConstValue::to_kind`** (the owner's answer), `Int(3)` to `Float(3.0)`, the conversion a run reads with; one the new type cannot take goes. Refused: clearing it, by which each instance on the default changes. Cost: `Float(2.7)` to `Int` keeps 2, a cut the person sees in the row they edit. Own reasoning.

### The worker and how the editor asks

- **A batch merges only messages that give what they would give one by one.** One that replaces the program or the store
  closes a batch that owes cache work. Refused: one slot for the outgoing program's work, which loses the eviction of a
  program that came and went inside one run; ids turned into paths at the post, which gives the mailbox the store's
  layout; dropping the work, which loses what a person saved. A swap behind a refresh may now install the old program to
  evict its unshown previews, as an idle worker does today. Own reasoning.
- **A shutdown still does the cache work it owes, and starts no run.** `QUIT_PATIENCE` bounds it, as it bounds a flush
  under way today.
- **A fired event lives as long as its emitter, not as the loop's tasks.** A stop, a clear and a cancel end it; an
  install keeps it while the emitter and its subscription stand. Refused: event tasks that outlive a rebuild, as the
  source runs again and may replace the state they wait on.
- **A watch gives an unfired change back to its signal.** tokio does the same for a waiter it notified that is dropped
  before it saw it (`Notified::drop_notified`, `tokio-1.55.0/src/sync/notify.rs:1330`). Refused: a counter of answered
  changes beside the signal, a second record of one fact.
- **The worker says whether a run was asked for.** Kept from DAS6: not the editor.
- **Run takes a refresh back before it asks for the sinks**, which include every enabled preview. Run to Selected Node
  does not, as its cone may miss a preview.
- **In On Change an edit reaches a running event loop, with or without a preview.** What fires next should use what the
  canvas shows: TouchDesigner cooks a node with the changed parameter when its data is next asked for
  ([Cook](https://derivative.ca/UserGuide/Cook)). In Manual the loop keeps its program until a run, as Node-RED restarts
  nodes on a deploy ([N. O'Leary](https://discourse.nodered.org/t/does-deploy-stops-currently-running-flows/26157)).
  Refused: a loop that keeps its program in On Change while the previews move, which needs two installed programs; an
  install at each edit whatever runs, which compiles for nobody and prunes the store at an open. Goes into `RunMode`'s doc.
- **A background thread hands its panic over as its result.** Refused: `preview_converter::Outbox`'s guard here, which
  needs a drop order and a join handle to say the same; it stays there, for a stream of results.
- **The Run chip is Cancel Run, and lit, only for a run a person asked for** (the owner's answer): while a refresh or an event runs it is Run, unlit, and a press takes the refresh back and runs. Cancel Run stays in the menu, and the running node shows its own timer. ComfyUI's Run stays pressable too, and turns to Stop only in its continuous mode ([ComfyQueueButton.vue](https://github.com/Comfy-Org/ComfyUI_frontend/blob/main/src/platform/queue/components/run/ComfyQueueButton.vue)). Refused: Run but lit, as a lit chip has meant "press to cancel"; Cancel Run as today, by which the chip and Ctrl+R differ. Cost: the chip does not show a long refresh.
- **The event loop stays on until it is stopped, whether or not anything can fire** (the owner's answer), as `EventLoop`'s doc says: "on from a start until a stop". The next edit that lets something fire is then enough. Refused: turning off, as today, by which an edit put right leaves Events off without a word. Cost: the chip is lit over a graph with no event. Own reasoning.

### The engine, its cache and memory

- **A persisted key holds no device number or inode.** `st_dev` is given at mount; Linux exFAT and FAT also number inodes per mount ([exfat inode.c](https://github.com/torvalds/linux/blob/master/fs/exfat/inode.c), `iunique`). Git compares `st_dev` only under `USE_STDEV`, since it "breaks on network filesystems" ([statinfo.c](https://github.com/git/git/blob/master/statinfo.c)). The change time covers what the id caught, as a rename or a write moves it. Refused: a stable volume id, one call per system for a redundant field, with an unstable inode still beside it. Cost: Linux FAT and exFAT set the change time from the modification time, so there a same-length replacement with a restored time goes unseen. Every kept master, decode and blob is rebuilt once.
- **`of_entry` beside `of`, not one constructor with a flag.** A folder walk must see a link itself: a broken one, or one to a folder. On Unix it stays the listing's one `stat` and joins no path; on Windows it opens one handle a file, with `FILE_FLAG_OPEN_REPARSE_POINT`. Accepted because the walk is off the frame and no pure node reads a folder today. Own reasoning.
- **Dead values go right after the sweep.** Refused: teaching `relieve` to prefer dead slots, which leaves the stack's plan wrong and adds a second rule for the same fact. Own reasoning.
- **An eviction reaches equal digests known in this session.** Slots know a digest once a run has stamped them; before the first run after opening, only the wire cone goes. Refused: reading every blob's header for that corner. Own reasoning; the doc of `evict` states the limit.
- **Parallel copy, not `applied` on each op.** Lumos's ops run in place and need the copy anyway, and a second entry point per op is a second route to one result. Cost: two passes over the memory instead of one. Own reasoning, on the run below.
- **256 KiB a piece.** Coreutils measured eleven systems and takes 256 KiB; the curve is flat from there ([ioblksize.h](https://github.com/coreutils/coreutils/blob/master/src/ioblksize.h)). Refused: blake3's `rayon` feature, which starts loops outside `common::par`.
- **The converter thread frees.** Refused: a rayon task, which can wait behind a stack; a thread of its own, one more for the thread list. Cost: during a conversion a replaced image lives until it ends. Own reasoning.
- **A decode's version is raised by hand and guarded by references**, as a func's revision is (root `AGENTS.md`, `func_outputs.ron`; [Dagster's `code_version`](https://dagster.io/docs/guides/build/assets/asset-versioning-and-caching)). Refused: references alone, which see neither refusals nor RAW in the gate.
- **On macOS "available" is free, file-backed and purgeable pages; under kernel pressure free and purgeable alone** (the owner's answer). The sum is XNU's own "available page count" ([memorystatus_notify.md](https://github.com/apple-oss-distributions/xnu/blob/main/doc/vm/memorystatus_notify.md)) without secluded pages, near Linux's `MemAvailable`; the level is the one [Chromium](https://chromium.googlesource.com/chromium/src/+/main/components/memory_pressure/system_memory_pressure_evaluator_mac.cc) reads. It is read because XNU keeps the file cache at about 37 % of non-compressed memory and compresses programs' pages first (`vps_calculate_filecache_min`, [vm_pageout.c](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/vm/vm_pageout.c)), so no page sum alone falls under a 2 GiB headroom in time. One reading gave 5.2 GiB where today's sum gives 14.1, 8.9 of them programs' live memory. Refused: inactive and free, psutil's figure, which counts programs' inactive memory; today's sum with the level for relief alone, by which stacks still plan on memory in use. Cost: more stacks spill to disk, and the figure jumps where the level changes.

### Files, recovery and jobs

- **A durable save keeps what the system lets it keep**: extended attributes, ACL, creation time on macOS;
  `user.*` attributes and the ACL on Linux; the creation time on Windows. What a file system refuses is passed
  over. Vim copies every attribute and passes over ENOTSUP, EACCES and EPERM
  ([`mch_copy_xattr`](https://github.com/vim/vim/blob/master/src/os_unix.c)); Apple's `replaceItemAtURL` keeps "the
  creation date, permissions, Finder label and color, and Spotlight comments" (macOS SDK, `NSFileManager.h`).
  Qt keeps the mode alone ([`qsavefile.cpp`](https://github.com/qt/qtbase/blob/dev/src/corelib/io/qsavefile.cpp)), and
  GLib warns that ACLs and metadata "may be lost"
  ([`gfileutils.c`](https://github.com/GNOME/glib/blob/main/glib/gfileutils.c)). git keeps nothing but a mode it is given
  ([`tempfile.c`](https://github.com/git/git/blob/master/tempfile.c)). SQLite writes its database in place and so has
  nothing to carry ([`os_unix.c`](https://github.com/sqlite/sqlite/blob/master/src/os_unix.c)).
- **macOS: `fcopyfile` with `COPYFILE_ACL | COPYFILE_XATTR`, then `FileTimesExt::set_created`.** `libc` is a
  dependency already. Refused: `COPYFILE_STAT`, which copies the modification time a conflict is told by;
  `exchangedata`, whose man page says APFS does not support it and points to `rename`; `replaceItemAtURL`,
  which needs the Objective-C runtime in a leaf crate for the same result.
- **Windows: the creation time alone; the doc of `carry_metadata` names the DACL and the streams as lost.** The
  file takes its folder's inherited rules. Refused for now: copying the DACL, which needs a further feature of the
  `windows` crate. Own reasoning.
- **An ACL that cannot be set closes the group bits** (`mode & !0o070`), as those bits were the ACL's mask
  ([acl(5)](https://man7.org/linux/man-pages/man5/acl.5.html)): too little access is seen, too much is not.
- **Hard links are not kept.** GIO writes such a file in place
  ([`glocalfileoutputstream.c`](https://github.com/GNOME/glib/blob/main/gio/glocalfileoutputstream.c)); that gives up a save that is
  whole or not at all. Own reasoning.
- **A mode is set only where it differs, and a failure there still fails the save**, as Qt records it. gvfs's
  SMB backend sets modification times and no mode
  ([`gvfsbackendsmb.c`](https://github.com/GNOME/gvfs/blob/master/daemon/gvfsbackendsmb.c)).
- **`PermissionDenied` is the folder-open rule**: std maps both EACCES and EPERM to it
  (`library/std/src/sys/io/error/unix.rs`). Apple's forum states EACCES for BSD permissions and ACLs, EPERM for the
  rest ([thread 678819](https://developer.apple.com/forums/thread/678819), read as a search excerpt: the page
  refused the fetch). Refused: passing over every open error, which would hide EIO.
- **The conflict check is the last step before the rename, without a lock.** VS Code checks time and size just
  before it writes, also without one
  ([`fileService.ts`](https://github.com/microsoft/vscode/blob/main/src/vs/platform/files/common/fileService.ts)), and GIO compares its etag before
  the replace. Refused: a lock file beside the project as git's, which only Darkroom would honor.
- **A path is written relative only if the load reads it back as the same path.** The predicate sits in the
  writer. Refused: bundling `resources/<hex>/…` by its name, which trusts a digest no one checked. Own reasoning.
- **Recovery offers what it can and names the rest once.** Refused: a dialog for a copy that does not load,
  which a person can do nothing in. Own reasoning.
- **A later open wins, and an export is never cancelled.** The pack an archive's open cancels changed nothing yet, as
  a plain file's open does already. Cost: that pack has to be asked again if the archive then does not load.
  Refused: a queue of more than one, whose earlier entries nobody would see. Own reasoning.
- **A hand-written relative path in the preferences is taken against that file's folder.** Refused: the working
  directory, which differs between a terminal and a desktop launch. Own reasoning.
- **The image save has its own thread, an `OffFrame`.** Refused: `FileJobs`, whose one job at a time would refuse an image
  during an export; a faster PNG level, which leaves the sync in the frame. Cost: one copy of the pixels, 32 MiB at 4K.
- **Save writes the form the file was read in, whatever its name says** (the owner's answer), so an archive named `.darkroom` stays one and keeps its files. It amends "The document file" in `crates/darkroom/AGENTS.md`: the extension names the form of a file that Save As or an export makes. Blender keeps an opened file's compression flag for later saves ("Keep flag for existing file", [`wm_files.cc`](https://github.com/blender/blender/blob/main/source/blender/windowmanager/intern/wm_files.cc)). Refused: plain text after a question that names the files it drops, a question at a plain Save; refusing to open the file, which reads well. Cost: the name stays wrong until a Save As.
- **Quit during an export waits, says so, and closes once the file is there; a failure keeps the window open** (the owner's answer). Refused: closing at once as now, by which a failure is in the log alone; asking whether to cancel the export, a question and an export that can be cancelled. Cost: the window outlives the click by the rest of the export. Own reasoning.

### The open field, the status bar and the session

- **An ask commits the open edit first, through one gate**: `Requests::hold`. As AppKit has the document track "which editors have uncommitted changes" and send them `commitEditing` "to force the editor to submit … their values", and `NSDocument` conforms ([NSEditorRegistration](https://developer.apple.com/documentation/appkit/nseditorregistration)); a WPF shortcut that skips this loses the edit, with the bindings updated before the submit as the cure ([Microsoft](https://learn.microsoft.com/en-us/archive/blogs/ryantrem/globally-updating-binding-sources-in-wpf)). Refused: a commit call in each command, which the next command forgets; a live commit on every key, an undo step and a rerun per letter; counting a draft as dirty, which prompts but still saves the old value.
- **The edit goes on after the commit**, so typing continues after Ctrl+S. Palantir keeps Accelerator chords out of a field's scope for that ("so Ctrl+S still saves mid-edit", `text_edit/mod.rs`). Own reasoning.
- **The gate commits by default; only the zooms are exempt.** Show Preferences and Close Tab can hide the field's tab, which drops the draft. Own reasoning.
- **Asks are held within one pass, not to the next frame**: the field records between the ask and its release, so nothing waits on a frame that may not come. Own reasoning.
- **The focus is never cleared ahead of the record**: a field without it reads no keys, so "7" then Ctrl+S in one frame would lose the 7 (`text_edit/input_pass.rs`, `takes_keys`).
- **The desktop's document waits for a frame**: `open_document_at` runs between frames, where no field can commit. It stays immediate for `AppCommand::OpenAt`.
- **palantir gains `TextEdit::commit_in_session`** (the owner's answer): one pass, and the field keeps its caret, selection and focus. Refused: taking the focus away for a second pass and giving it back, which closes a number field or a rename on Ctrl+S, leaves the focus on the chip, where Backspace deletes the node, and reads `ime_area` for "a text field is edited". As AppKit's `commitEditing` ([NSEditorRegistration](https://developer.apple.com/documentation/appkit/nseditorregistration)). It goes into `palantir/docs/API_SURFACE.md` where that lists the type's methods.
- **The status bar stays as it is until it is redesigned**, maybe as a status log (the owner's answer): the work stands in `docs/TODO.md`, with the two defects found here, a standing message that hides the job, the run line and its link, and a long one that pushes the readout out of the window. Refused for now: the message beside the job or the run line; one place where the newest wins.
- **A focused number chip takes Backspace and Delete, and opens its editor empty** (the owner's answer), as a typed digit opens it. Refused: leaving the keys to the app, by which a correction typed one key late deletes the node. Cost: Delete removes the node again only after a click on the canvas. Own reasoning.

### The canvas

- **A record says which definition it drew**: `GraphUi::record` owes a pass when the revision moved, as
  `MainWindow::recorded_size` does for the window's size. The drain's debt gets the edit recorded, this one
  gets it measured; palantir carries a debt of the second pass to the next frame. A stale wire lasts one
  frame at most. Refused: an enum of debts each caller must place in a pass; `Ui::tracked_size`, which misses a
  row that moves in a card of one size and buys a pass for the elapsed-time label; finer facts, the list that
  had the holes. Cost: one more frame after an edit a widget raised, and a second pass after a disabled flag or
  a cache mode. Own reasoning, from palantir's `request_relayout`.
- **The port's double click stays in the record**: reading it in the input stage would save its one stale frame
  and leave the menus' and the inspector's. Own reasoning.
- **A culled node is measured again when its shape changed**: refused, recording every culled node after an
  edit, a frame that draws the whole graph; edits naming the nodes they reshape, as each step must then be
  right about it and a batch folds to `Several`. The shapes of the culled nodes are walked once per definition
  edit, not per frame. Own reasoning.
- **A held camera drag follows the camera**: compared with what it left, so any mover counts, Rename's
  included. Refused: a call each mover must remember; scaling a zoom drag's anchor, which jumps where the drag
  had run past the range's end. Own reasoning, after `pan_drag::fold`, which does so for the scroll.
- **A second button starts nothing while a gesture holds the pointer**, a click as a drag, in any pane; the
  camera alone moves under it. As W3C Pointer Events, which fire no second `pointerdown` for a chorded button
  ([Pointer Events 3](https://www.w3.org/TR/pointerevents3/)).
- **The pane a gesture starts in is settled by the window**, beside the Esc scope and computed for each pane from
  the others. Refused: a claim threaded in and out of each pane's call. Own reasoning.
- **What a stroke crosses sits below what draws it**: `probe/`, which `draw` and `gesture` both import.
  Refused: a kept edge in the order, which leaves the ring. Own reasoning.

**The open decision in `docs/ISSUES.md`** (three palantir workarounds) fits either way:
- `space_above_results`: not touched here.
- the probe chord in `crates/darkroom/src/gui/format/gesture_keys.rs`: not touched; `ShortcutMods` does implement `Display` in the checked-out palantir.
- the port hit test by rect. Removed: `PortLayer::first_containing` and `PortInfo::screen_rect` go, and the snap
  scans (`wire_ui`, and `subscription_ui.rs:184,196`, which the entry does not name) compare `Ui::drop_target` with the
  glyph's id. `rebuild` still reads each glyph for its offset, hover and drag. Kept: nothing here changes.
- **Rename of a node out of view moves the camera to it and opens its field** (the owner's answer): the zoom stays, and the title lands at the pane's center. The web does so: [`focus()`](https://developer.mozilla.org/en-US/docs/Web/API/HTMLElement/focus) scrolls the element into view by default. Refused: greying the command out, by which its availability follows the camera with no word why, and needs a geometry the check has not. Cost: the view moves on a command that did not move it before.

### The driver

- **A session's folder is swept by a later start, by its lock** (`crates/darkroom/AGENTS.md`, "The editor
  harness"). rustc clears its incremental session folders so: a lock the system frees when the process dies,
  and only folders "older than a few seconds", as a new one is not locked yet
  ([`rustc_incremental::persist::fs`](https://doc.rust-lang.org/nightly/nightly-rustc/rustc_incremental/persist/fs/index.html));
  the recovery copies here follow the same rule. Refused: a signal handler alone, which SIGKILL, a crash and
  Windows' `TerminateProcess` pass by, and which has about half a second before this client's SIGKILL to stop
  a worker and a GPU device; `tempfile`, which has the same hole, "destructors may fail to run if the process
  exits through an unhandled signal" ([docs](https://docs.rs/tempfile/latest/tempfile/)); a process id as
  the test, which another process takes later; pytest's age of the lock, which removes a long session's
  folder ([`ensure_deletable`](https://raw.githubusercontent.com/pytest-dev/pytest/main/src/_pytest/pathlib.py));
  one parent folder for all sessions, which on a shared `/tmp` belongs to the first user. Cost: the last
  session's folder stays until the next start, or until the system cleans its temp folder.
- **The sweep is the binary's, on a thread of its own, `mcp-sweep`**: one leftover can be 20,000 files. Refused:
  in `Driver::over`, where every test would sweep the person's temp folder. Own reasoning.
- **stdin's end stays the graceful end.** The protocol calls it "the primary graceful-shutdown signal and
  the only portable one"
  ([stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)), and the server
  already ends on it.
- **The server reads from its first moment; the editor is made behind it.** `initialize`, `ping` and the tool
  list need no editor. A client may give up on any request in time
  ([timeouts](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)). Refused: a progress
  notice, which not every client counts.
- **A launch that does not settle still has a driver.** Each later call meets the same reason itself, and stops
  meeting it once it passes. Only a window that is gone ends the start.
- **A report's limit is the report's**, with room by kind, the active graph served first. Refused: a limit per
  graph, which a document of many compounds multiplies; one budget for all kinds, by which 100 nodes hide a
  ghost; plain arrays beside counts, which drift. Own reasoning.
- **A quit has one text in every session.** The flag says that the editor quit, not who asked. Refused: a
  second flag for the close button, which AGENTS.md, "A session ends by `App::quit` alone", rules out in spirit.
- **`BUNDLE_DIR` is where a script writes its result, on both systems**; staging stays under `target/`.
  Refused: a better guard before the `rm`, which must know every folder a person may name.
- **A driven window writes a recovery copy, and no driven start offers one** (the owner's answer): the next ordinary launch does, with at most 30 s lost, as [Blender](https://docs.blender.org/manual/en/4.2/troubleshooting/recover.html) and [Krita](https://docs.krita.org/en/user_manual/autosave.html) write theirs in every session. A client that kills its server otherwise takes a person's edits with it, and no handler runs past a SIGKILL. A headless session writes none. "A driven session leaves the preferences file alone" in `crates/darkroom/AGENTS.md` gains the exception. Refused: stating the loss in the docs. Cost: the next launch may offer what only the agent did.

### imaginarium and the image nodes

- **A resample weighs color by alpha**, in `crates/imaginarium/AGENTS.md`: mix what a pixel covers, not what a clear one hides,
  as `Preview` already does. GEGL's transform samples color images as premultiplied `RaGaBaA float`
  ([transform-core.c](https://raw.githubusercontent.com/GNOME/gegl/master/operations/transform/transform-core.c));
  Nuke's Merge "expects premultiplied input images"
  ([Merge](https://learn.foundry.com/nuke/content/reference_guide/merge_nodes/merge.html)); OpenImageIO's readers turn
  unassociated alpha into associated by default
  ([oiiotool](https://openimageio.readthedocs.io/en/latest/oiiotool.html)), so its resize and warp treat all channels
  alike ([source](https://raw.githubusercontent.com/AcademySoftwareFoundation/OpenImageIO/main/src/libOpenImageIO/imagebufalgo_xform.cpp)).
  Skia is the exception: its image shader converts to premultiplied after sampling
  ([SkImageShader.cpp](https://raw.githubusercontent.com/google/skia/main/src/shaders/SkImageShader.cpp)). Blender's
  manual refused the fetch, so nothing is claimed for it. Refused: premultiplied storage crate-wide, which loses the
  color of integer pixels at low alpha.
- **The weight is folded into the fractions** (own reasoning): three divides a pixel, and a footprint of equal alphas
  keeps today's bits, so opaque pictures do not move. Refused: `Σ w·a·c / Σ w·a`, a divide a channel, which rounds an
  opaque pixel differently from the RGB kernel.
- **A misread TIFF layout is refused, not repaired** (own reasoning: refusing beats a wrong picture). image-tiff's
  [changes](https://raw.githubusercontent.com/image-rs/image-tiff/main/CHANGES.md) list the tile half as fixed in 0.12.0,
  unreleased, and name nothing for the predictor half: on that upgrade the tile clause goes and the predictor clause
  stays until a test shows it right. Refused: a fork or an own decoder.
- **TIFF limits come from the file**: a chunk is never larger than the file that holds it. Refused: `unlimited()`, and a
  fixed cap, which refuses a large mosaic the machine holds.
- **PNG keeps `image`'s default limits** (512 MiB): the decode of pixels does not count against them, only chunks, the
  profile and one output line do. Refused: a few MiB, as a very wide line is reserved from the same budget.
- **A refused value is a closed enum** (own reasoning). Refused: `impl Debug`, the cause; `impl Display`, under which a
  float loses its short form.
- **An unset path is refused where a foreign one is.** Refused: each node's own check; counting it as a missing input,
  which would also stop Watch Directory, whose empty path is valid.
- **GPU loss and exhaustion panic**, stated on `Gpu` and `GpuImage`, until a shipped caller exists.
- **Blend lays its Source over the destination, by the Source's transparency** (the owner's answer): clear parts leave the destination, and the result's alpha is the union. The [W3C](https://www.w3.org/TR/compositing-1/) formula, and GIMP's union composite ([source](https://raw.githubusercontent.com/GNOME/gimp/master/app/operations/layer-modes/gimpoperationlayermode-composite.c)). Refused: a cross-fade by the one Alpha input, as Nuke's [Dissolve](https://learn.foundry.com/nuke/content/reference_guide/merge_nodes/dissolve.html), under which no node lays a cut-out over a picture. Cost: saved graphs that blend RGBA images change, and the RGBA shader is dispatched per pixel.

### Loading frames

- **The header picks the divisor, the samples can only refuse it.** Refused: deciding on the measured maximum, as Siril ([`image_format_fits.c`](https://gitlab.com/free-astro/siril/-/blob/master/src/io/image_format_fits.c) :897-905) and ASTAP ([`astap_main.pas`](https://github.com/han-k59/astap) :2742-2770) do, which gives frames of one set different divisors; the code's docs already refuse it.
- **A `DATAMAX` the samples contradict is refused, not overridden.** Siril overrides it with the measured one ([`fits_keywords.c`](https://gitlab.com/free-astro/siril/-/blob/master/src/io/fits_keywords.c) :1291-1299). A true `DATAMAX` above 10 never meets the refusal, as it is the samples' own maximum.
- **A header level past 10 beside normalized samples is in source units**, one reading for `PEDESTAL`, `SATURATE` and a `DATAMAX` read as saturation. Own reasoning: neither Siril's star finder nor ASTAP reads a `SATURATE` card, so there is no practice to follow.
- **`Full Scale` = 1 is `Normalized { unit: None }`; above 1 and up to 10 is refused.** Own reasoning: no converter counts to 10, and 1 is what a person types for 0..1.
- **A stated Full Scale beats `DATAMAX`** (LNA-6): `DATAMAX` is a maximum, not a scale. Only the words change.
- **A master is never turned over to match a light.** Siril: `ROWORDER` "shall not be used to unflip the image data for stacking", or "new images would become incompatible with older darks and flats" ([docs](https://siril.readthedocs.io/en/stable/file-formats/FITS.html)).
- **A compressed image holds no lumos record**, as lumos writes none; it reads as any program's. Refused: comparing `ZHECKSUM`, which says nothing of a lossy step.
- Not confirmed: PixInsight's rule for float samples. One search found no official page; only this repository's docs state `[0, 1]`. astropy's `ccddata.py` holds no scale or saturation handling.
- **What the allocator refuses at a decode is an error that names the file** (the owner's answer): the stated bytes are asked for with [`Vec::try_reserve_exact`](https://doc.rust-lang.org/std/vec/struct.Vec.html#method.try_reserve_exact), and no ceiling is added, so no file that loads today is refused. It amends one sentence of `crates/lumos/AGENTS.md`, Memory, "No decode or stage is refused for its size": a decode's allocation that is refused fails the load, and any other still stops the process. Refused: leaving it, by which one damaged file of a few KiB ends the editor with the work in it. Cost: on a system that promises more memory than it has, a size it promises and cannot back still ends the process.
- **Full Scale S over samples within 10 reads them as normalized, one unit worth S** (the owner's answer): one number serves files in ADU and normalized ones, and answers a wrong `DATAMAX`. Siril and ASTAP tell the two apart by the measured maximum too (the sources above). It is not their rule refused above: the person states the scale, and the samples only say which side of the division it stands on. Refused: an input for the kind of samples, one more pick on three nodes; leaving it, by which these masters have no use in the editor. Cost: such a file is read twice, and a frame in ADU that never passes 10 is misread, where today it is refused.
- **Load Astro Image refuses a float TIFF past 10 with no Full Scale, as it does a FITS** (the owner's answer): one rule for both formats, and Load Image still opens HDR photographs. Refused: showing it undivided, by which each pixel above 1 reads as saturated. Cost: a TIFF that opens today needs the input set.
- **A file with no `ROWORDER` states no order, and only two stated orders are compared** (the owner's answer), as `crates/lumos/AGENTS.md` counts a side that states nothing as unverified. The check between a set's lights reads it the same way. Refused: `TOP-DOWN`, what that check assumes today, which refuses older masters beside `BOTTOM-UP` lights with no way out in the editor. Cost: a silent file that is upside down passes, and the rule "a frame of no source order is written `TOP-DOWN`" becomes "writes no card".

### Raw files and `simd`

- **The input counts what is asked past the end**, for every decoder but two. Refused: a size per decoder, as each decoder left off the
  list is silent again, which is how six were missed; throwing from the stream, as decoders peek past a whole file's end; no allowance, for
  the same reason. RawSpeed bounds its bit stream the same way: "we must allow to over-read past-the-end a bit", then
  `ThrowIOE("Buffer overflow read in BitStreamer")`
  ([BitStreamer.h](https://raw.githubusercontent.com/darktable-org/rawspeed/develop/src/librawspeed/bitstreams/BitStreamer.h)).
- **The allowance is 24 bytes**: `getbithuff` takes one byte a call, uses at least one bit a call and peeks at most 25; packed rows ask 3 past,
  `ph1_bits` 4. Cost: a file cut by its last 24 bytes or fewer passes with a few wrong photosites in its last row.
- **Olympus and Panasonic are checked by where their data ends**, as they read 64 KiB and 16 KiB blocks blindly, so a whole file ends inside
  one. RawSpeed does both: `if (!mFile.isValid(offset, count)) ThrowRDE("Truncated file")`
  ([OrfDecoder.cpp](https://raw.githubusercontent.com/darktable-org/rawspeed/develop/src/librawspeed/decoders/OrfDecoder.cpp)), and the
  Panasonic size rounded up to a block where the block is split
  ([PanasonicV4Decompressor.cpp](https://raw.githubusercontent.com/darktable-org/rawspeed/develop/src/librawspeed/decompressors/PanasonicV4Decompressor.cpp)).
- **A cut file is `Truncated`, not `CorruptData`**, whose text speaks of values the format cannot hold. Own reasoning: a person copies the file again.
- **`/EHsc`**, what Microsoft recommends and LibRaw's own makefile passes: "The default exception unwinding code doesn't destroy automatic C++
  objects outside of try blocks" ([/EH](https://learn.microsoft.com/en-us/cpp/build/reference/eh-exception-handling-model)). `_CPPUNWIND` is
  defined only with such an option
  ([predefined macros](https://learn.microsoft.com/en-us/cpp/preprocessor/predefined-macros)), so an `#error` keeps the flag from being lost.
- **A DNG's black pattern starts at ActiveArea**: "The origin of this pattern is the top-left corner of the ActiveArea rectangle" (the specification
  as quoted on [LibRaw's forum](https://www.libraw.org/comment/reply/2485/5313)); Adobe's `dng_linearize_plane::Process` shifts by
  `fActiveArea.TL()` before it takes the phase
  ([dng_sdk](https://android.googlesource.com/platform/external/dng_sdk/+/refs/heads/pie-gsi/source/dng_linearization_info.cpp)).
- **A Nikon keeps LibRaw's guess, `maximum / 1.07`.** RawTherapee's measured 14-bit white level is 15500 for the D700 and 16383 for the D750, D810 and
  others ([camconst.json](https://raw.githubusercontent.com/Beep6581/RawTherapee/dev/rtengine/camconst.json)). With black near 0 the 95%
  rule gives 15564, above the D700's clip, and flags nothing; the guess gives 15311 less its margin. Cost: other bodies flag their top 7%.
  Refused: a table of measured levels per camera, a data set to keep for a flag.
- **A bound with two values is `FullScale`**, or the output type where that settles it. Own reasoning: it removes contracts, not checks.

### Combining and calibration

- **A master loses its bias to a bias of its own sensor setting alone**: a flat-dark of another one stays whole and takes the offset out of the flat itself. Siril puts the offset in the dark and pairs settings as dark with light and bias with flat ([calibration](https://siril.readthedocs.io/en/stable/preprocessing/calibration.html)). Refused: dropping the bias whenever flat-darks exist, which loses the scaling of a flat-dark to the flat's exposure where the settings do agree.
- **A pair's gain has one source**: stars, else bright pixels, each lending its best channel's gain to a channel that measured none, else the ratio the two domains state, 1 where either states none. It extends the AGENTS.md entry "A light's gain comes from its matched stars" to its second route; own reasoning.
- **A gain pass before the background pass gathers a slot's samples twice**, on the pixel route alone. Refused: holding every slot's samples, which triples what `PlannedPair` charges a worker; own reasoning.
- **A set is admitted when every two of its frames relate**, whatever the order and the reference. Refused: the maps checked against the chosen reference in `StoredSet`, under which `Auto` picking another light turns a good set into an error. Cost: such a mix with a declared frame first, which an unregistered stack takes today, is refused; own reasoning.
- **A trim meets `min_survivors` by cutting less at both ends**, and takes the median under five. Refused: exempting it from the minimum, as five cut 2+2 leave one sample and no dispersion.
- **A cancel in a chunk read polls every `CancelToken::POLL_CHUNK` samples** (64 KiB). Refused: a 4 MiB block of its own, a second constant for one promise.
- **The parked lights in memory are the first the warp takes, the warped ones the last it stores**: what waits falls linearly and what stays rises, so the peak is the larger of the two sets, never their sum. Replayed for 40 lights of 312 and 504 MB in 18 GB, work aside: 35 warped ones stay, against 28 when the first warped stay. Refused: a tier a stage with no part of a set, simpler, which still writes all 20.2 GB there.
- **A set stays whole where the narrowest step fits beside it, as now; a part of one gets only what the widest step leaves.** Refused: the most frames at any width, which always ends at one worker.
- **The fallback warning is computed in `lens`** from the configuration and the count, not carried in a report. Refused: `into_cfa_master` returning a `CombineReport`: a master from the cache has none, and a new report field changes the FITS keywords.
- **A cache entry is named by path, decoder and options; its commit keeps the whole key.** Two lumos versions on one folder replace each other's frames; accepted. Not covered: entries of deleted sources, and gain files of replaced ones (`gain-<key>.bin`, one small grid each).
- **A dark of another setting than the bias keeps its bias and is subtracted whole, with a warning** (the owner's answer): the bias then serves the flats alone and leaves the set. Siril works so by hand, its darks hold the offset and its bias calibrates the flats ([calibration](https://siril.readthedocs.io/en/stable/preprocessing/calibration.html)). Refused: refusing the set as today, by which the person leaves the bias out and the flats lack one; a field on `CalibrationMasters` for the case, as the caller knows whether it gave a bias and `dark_holds_bias` says the rest. Cost: such a dark is not scaled to another exposure, and hot pixels are found with the bias pattern in.

### Registration, detection and the color filter array

- **The excess variance is unbiased for the parameters fitted**: `dᵢ²` is scaled by `N/(N − k)`, `N = 2n`. The factor
  stands on `dᵢ²`, not on `vᵢ`: `vᵢ` is stated, not fitted. Kanatani divides the residual by `rN − p` for the same
  reason ([Model Selection for Geometric Inference](https://iim.cs.tut.ac.jp/member/kanatani/papers/acmodel.pdf), §4.7),
  and Torr and Murray widen their robust scale by `1 + 5/(n − p)`
  ([IJCV 1997](https://www.robots.ox.ac.uk/~phst/Papers/IJCV97/ijcv97.zip)). Replayed bias over the models: raw 0.29–0.71 of the
  truth at 9–10 pairs, scaled 0.87–1.08. Refused: `1 + 5/(n − p)`, 1.24–1.69 for small models and 0.67–0.82 for SIP orders 3
  and 4; a factor per pair from its leverage, no nearer in the replay.
- **The GRIC's scale comes from the most general fit with three numbers a parameter** (`3k <= 2n`), where the estimator
  is within 8 %. The GRIC takes the σ of the noise itself on each coordinate, estimated apart from the candidate it scores
  ([Torr 2002](https://www.robots.ox.ac.uk/~phst/Papers/IJCV03-model/ijcv03.zip), eq. 43 and 47;
  [Torr's review](https://ora.ox.ac.uk/objects/uuid:1186f50a-5a64-4d32-be79-d8f16087d13f/files/rzs25x9744)), and Kanatani takes it
  from the general model. Refused: the most general fit always (9 pairs: rigid kept 67 %, against 87.5 %); no candidate
  under three numbers a parameter, the same without a lens and worse with one; a score of `ν·ln(1 + ΔS/ν)`, which loses
  lenses of 6σ at 14–40 pairs; BIC with an unknown variance, 65 % at 9 pairs. **Cost**: a lens in a field of 9–10 pairs is no
  longer corrected (20σ at the corner: median corner error about 15σ, was 4–7); from 12 pairs on it is as before or better.
- **A noise of 0 is no noise measured**: `None`, as the mosaic route has it. Refused: a floor on σ, a guess of the noise; the
  limit of 1/σ² (today), which gives a channel its weight for holding nothing. Own reasoning.
- **The balance tests saturation where it reads the samples**, as `dark_scale.rs:159` and `CalibrationPass::apply` do. Refused:
  flagging inside `demosaic`, a flag plane and other flags for previews. Own reasoning.
- **The floor of a balance tile's σ is the stated quantization σ, `step/√12`**, over the root of the photosites averaged.
  Computed exactly over σ 0.2–1.0 steps and every sky phase: at most 10 false cells in a 24-megapixel frame, under the
  64 a balance needs. Refused: half a step, no false cell but a second constant for one quantity.
- **`Star::fwhm` from moments is a Gaussian's width and says so.** Refused: scaling it to a Moffat's half maximum, as the ratio
  moves with β and the width (1.18 at FWHM 2.5, 1.17 at 4 and 6), so it would be a guess. Own reasoning.
- **RANSAC counts a sample as drawn, without replacement**: `p = Π (I − i)/(n − i)`. Refused: wⁿ, the large-n limit. Fewer
  inliers than a sample run to the cap. Own reasoning, elementary probability.
- **A lens in a field of nine or ten matched stars may go uncorrected** (the owner's answer): the cost stated above for the GRIC's scale is taken. Refused: today's estimate, by which a frame of few stars and no lens is bent by its own noise; with 12 pairs it kept the plain model in 47 % of the replays, the unbiased one in 88 %.

### The drizzle and the pipeline

- **The mask reads the one stack pixel under the frame's, and the window's flags only to spare a brighter bound.** Refused: the window's flags for both (today); the nearest flag for both, which loses sharp cores in the replay and in PERF.md's spike; comparing every pixel as drizCR does, which leaves out true samples where the stack is itself a bound. Source: the replay, drizCR.py.
- **A bound inside a flagged window leaves by the sum of its slots.** A pixel's flag does not name its channel. Refused: any channel below, true of noise alone; every channel below, false of it. Own reasoning.
- **The pixel size follows the measured Jacobian, on an anchor too.** Siril divides by the registration's scale and takes an external reference's own size where there is one ([applyreg.c](https://gitlab.com/free-astro/siril/-/raw/master/src/registration/applyreg.c)). Refused here: the anchor's header, a second route that is absent for an anchor that states none.
- **The pixel area scales the stated gain and not the noise model.** Refused: scaling the warped light's `egain`, which would enlarge its photon noise when it is weighed. Own reasoning.
- **The test states its worker count.** Refused: larger lights, whose inequality moves with each price; a parameter in `begin` that only a test sets.

### Image ops and the astro nodes

- **Strength is `ln(D + 1)`, defined in lumos and not in the node.** The GHS authors name the control "Stretch
  factor (ln(D + 1))" with `D = e^x − 1`
  ([reference](https://ghsastro.co.uk/doc/tools/GeneralizedHyperbolicStretch/GeneralizedHyperbolicStretch.html));
  Siril takes the same, `params->D = (float) expm1(D)` (`src/core/command.c:3582`). Refused: converting in lens
  alone, which leaves two meanings of one number.
- **Strength ends at 10, local intensity runs −5 to 15.** Siril's
  [`ghs`](https://siril.readthedocs.io/en/stable/processing/stretching.html) states both, and the GHS tool the
  same local intensity. With both held, `b·D` cannot overflow into the silent identity. Refused: the GHS tool's
  20, a D of 4.9e8 that adds nothing to a stretch from a 16-bit sky (own reasoning).
- **A refused setting is named by its lumos field, and the field by what it does.** `InvalidConfigField` already
  states the field's name; the GHS letters go from the public type. Refused: a table from field to label in
  lens, a second name to keep in step (own reasoning).
- **Fills are left out by normalizing each smoothing step.** `S(c)/S(mask)`, re-masked each step. The
  reconstruction telescopes for any smoothing, as the op subtracts only what it removes. Refused: carrying
  numerator and weight through the scales, three planes more in Denoise; painting the fills in first, which
  invents data the noise measure then reads (own reasoning; replayed).
- **An unmeasured tile takes the mapping of its nearest measured ones**, as SExtractor fills a bad mesh from
  its neighbours and `BgMesh` does here. Refused: renormalizing the blend over measured tiles, a branch in the
  per-pixel loop.
- **A tile is measured from `min(4·BIN_COUNT, half its pixels)` data pixels.** 4 a bin is the floor
  `LocalContrast::map` already asks of a tile; half serves an image of one small tile (own reasoning).
- **A map of each sample by itself treats a fill as any sample.** So `NeutralizeBg`, the stretches and the color
  gains stay; a filter or a model, which mixes pixels, keeps the fill. To `crates/lumos/AGENTS.md` with the rule
  for statistics and filters.
- **A measured spread of 0 takes the quantization σ, else 0.001.** Siril guards both auto stretches so
  (`src/filters/mtf.c:330, 350, 448, 465`). A channel of one value keeps σ = 0, so a linked stretch still
  averages it in, and a σ of 0 at the curve is the flat image's own error.
- **A node tells what makes the result other or weaker than asked.** Told: gains assumed or taken from pixels,
  the rejection replaced by the median, input the drizzle dropped. Not told: measurements but the rejected share, memory, and
  `variance_bg_only`, as the node asks for no inverse variance. Each report struct is destructured in full, so
  a new field must be judged (own reasoning, the form of `calibration_warnings`).
- **A light's file is added at the path entry points.** Refused: a path in each `StackError` and
  `AdmissionError` variant, which image sets and the frame store do not have.
- **A folder keeps one master a role** (the owner's answer): the names stay `master_flat.fits` and its siblings, and the node's description says that each filter's flats go into a folder of their own. Refused: a digest of the frames' names in the file's name, less readable and a leftover file for each selection tried. Cost: flats of several filters in one folder replace each other's master, and each switch stacks again.
- **Stack Lights logs the share of samples its rejection took, in one info line** (the owner's answer), the one measurement a node tells, as no other figure judges Sigma. Siril prints it for each channel, "Pixel rejection in channel #%d: %.3lf%% - %.3lf%%" (`src/stacking/median_and_mean.c:1824`). Refused: a log of what went otherwise than asked alone. Cost: a line on every run.

### `common`, manifests and names

- **One lint file, and an `expect` on each module that is the route**: the exception stands where the call is, and fails once nothing needs it, as `mutex_ext/mod.rs:3` does. Refused: copying the missing bans, which has drifted already. Clippy walks up to the first configuration file it finds ([Clippy configuration](https://doc.rust-lang.org/clippy/configuration.html)); it names no merging, and `common`'s own header already relies on there being none.
- **A broken field contract panics**: `AGENTS.md`, "A document is parsed once, at load", and the two neighbours that read the same fact, `Choice::of` and `Preset::resolve`, already stop. Refused: an `IntrospectError` case, which no caller could act on.
- **Each manifest states what its crate uses**: Cargo builds a dependency "used by multiple packages" with "the union of all features enabled" ([feature unification](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)), so no build of the workspace shows a missing one.
- **A name clash is judged on both sides past their module**: private and `pub(super)` types keep their short names, as `Moments`, `Lanes`, `Band`, `Clip`, `Job`, `Waiting`, `Sample`, `Gathered`, `BandScratch`, `OutputPlanes`, `MosaicView`, `Profile`. The side with fewer users, or the one bound to an app, takes the longer name. Own reasoning.
- **A column of a FITS table stays `column`**: the short forms leave "a term of another meaning" alone, and it is fits-well's word (`ColumnData`, `WriteColumn`).

### Tests

- **A bound is a derived error, or it is an exact value.** Refused: a bound loosened until it passes. The review's own rule; own reasoning.
- **A matching fixture orders its answer against its indices.** Refused: a second symmetric field, where a tie still decides. Own reasoning.
- **An error a cheap input cannot provoke is listed, not faked.** `InspectArchive`, `OverlappingEntries`, `OpenDocumentEntry`, resources'
  `TooLarge` and `WrongLength`, `FramedSize`, `SectionLen`, `NoRawImage`. Refused: a seam in the code for each. Own reasoning.
- **The thin-plate spline's tests stay and get exact**, as lumos's AGENTS.md keeps the type without a caller.
- **A preset's literals are not copied into a test.** `config_presets` stays a validity test. Refused: a second copy of each number. Own reasoning.

## Runs made

On a 10-core laptop unless another machine is named.

| Run | Question | Answer |
|---|---|---|
| the test of PIP-4 with `RAYON_NUM_THREADS=32` | is the worker count the cause of the failure on 32 threads? | Yes: it fails with "the larger master needs more" |
| `integration/image_ops` | does an op pass 1 s at 60 MP? | No: Denoise 172 ms at 24 MP, the next 42 ms. RUN-7 is one doc line |
| `atomic/image/demosaic/frame` | does a second X-Trans demosaic beat 192 MB written and read, about 130 ms? | No: 209 ms at one pass, 572 ms at three. RUN-4 is for Bayer alone, 93 ms |
| `pixel_quadrature/sufficient_order`, `centroid/gaussian_fit` | do two `sufficient_order` calls take 5 % of a fit? | No: 2 × 1.49 µs of 61.9 µs, 4.8 %. CEN-6 is dropped |
| `atomic/frame/frame_stats/frame/measure/mono` | the "before" of LIO-2 | 25.5 ms |
| one exFAT image mounted twice, another between | does `st_dev` change over a remount? | Yes, and the inode does not. CIO-1 is proven |
| a copy of a touched 288 MB buffer, serial and on 8 to 10 threads | does a parallel copy take under half? | Windows desktop 82 and 28 ms, Linux laptop about 100 and 33 ms, macOS 9 to 16 and 9 to 19 ms. RUN-5 lands |
| the drop of that buffer | over 1 ms? | Windows 13 to 18 ms, Linux 7 to 14 ms, macOS under 0.01 ms. FRM-3 lands whole |

### Runs that go with an item

Each needs the item's own edit first. Run one at a time.

| Item | Run | What it settles |
|---|---|---|
| RAW-1 | `cargo real-data raw` | no whole camera file is refused as `Truncated`; for one that is, widen `LOOKAHEAD_BYTES` or add its `stated_end` |
| SMD-1b, SMD-3 | imaginarium's bench with the filter `'/cpu/'`, before and after | the convert, blend, contrast and affine cases hold; for a slower one, look first whether the splat left the loop |
| RAW-2 | `cargo build -p libraw -vv` on Windows, before the edit | whether a `cl.exe` line holds `/EHsc` today; if so the item is a safeguard alone |
| IMO-1 | `cargo bench-all -- 'integration/affine_warp/cpu'`, before and after | slower by more than three divides explain: take the plain mix for eight pixels of one alpha; else no such branch |
| OPS-1 | `cargo gate-test ghs_matches_an_f64_reference_through_both_limits` | whether 64ε holds at D = 147 and 22,025. If not, derive the bound at the failing `b` and state it for those D alone |
| LIO-2 | `cargo bench-all -- 'atomic/frame/frame_stats/frame/measure/mono'` | under 10 ms, from 25.5: keep it; else drop it |
| RUN-4 | `cargo bench-all -- 'integration/pipeline/calibrate_align_stack'`, after RUN-3 | `rggb/spilled` as fast or faster: land it for Bayer |
| DRZ-1 | `cargo gate-test clean_stars_keep_their_flux` and `cargo gate-test a_satellite_trail_in_one_frame_is_rejected` | if the first fails, drop the `at_or_below` half and keep the second case |
| DRZ-3 | `cargo bench-all -- 'drizzle/accumulate/frame'`, with new cases of `Geometry::Sip` at 10° and 90° | over 1.5 times `sip`: land it; else correct the docs alone |
| FRM-2 | `cargo bench-all -- '/edit/cpu/'`, its new cases at 1,000 nodes, after FRM-1 | over 8 ms: land it |
| TSL-12, TSL-9 | their tests with the new bounds | a failure is a finding of its own: state the distance, do not move the bound to fit |
| CDT-1 | `cargo gate-lint`, `gate-lint-nogpu` and `gate-ship`, and the CI lanes of the other two systems | each new `expect` holds in every build |

# Part 2: Plan

The batches run in this order, most impactful first, each after what it needs. Each leaves the build and the tests
green and ends with the gate of `AGENTS.md`. Whoever addresses an item deletes it.

- **A title that starts with `[move]`** marks renames, file moves and splits: names, paths, imports and the visibility
  the new place needs, with no change in behavior, in a commit of its own. An item marked `[move]` inside another batch is
  a commit of its own too.
- **Revisions and formats.** A revision an item names is the one at `084805798`. A batch that moves a func's result
  raises that func's revision by one from where it stands, once a batch, and writes
  `crates/lens/snapshots/func_outputs.ron` anew. After PER-1, a batch that changes a decode raises `DECODE_REVISION` too.
- **Paths.** A path that does not start at `crates/` is the end of one file's path, in the crate the item names. Lines are
  those of `084805798`; an earlier batch may have moved them.
- **A test that states numbers states derived ones.** Where a first run disagrees, derive the number again; never paste
  it from the output.
- **Other gates.** A change in `simd` also runs `cargo lint-x86` or `cargo lint-aarch64`; one in lumos's results
  `cargo real-data`; one in `palantir` that folder's own gate.
- **A decision an item makes** goes to the `AGENTS.md` of its crate, or the doc comment of its type, in the same commit.

## Batch 1: An ask commits the open field first

Files: `crates/darkroom/src`, `palantir/src/widgets/drag_value`, `palantir/src/widgets/editable_label`, `palantir/src/widgets/text_edit`.

The first three items change palantir, so they run from its folder, with its gate.
`palantir/docs/review-palantir.md` plans work on the same lines, and either may land first:
- its DUP-5 makes the closing rule of the two inline editors one `TextEdit::is_over`; the rule PAN-1b and PAN-1c state, `ended.is_some() || !in_session`, is then written there once;
- its TED-3 puts `DraftHold` in place of `draft_edited`; an asked commit leaves a buffered draft where Enter does, `Committed`;
- its TED-2 asks for a repaint where an editor closed, which an asked commit does not do.

- [ ] **PAN-1a** `palantir/src/widgets/text_edit/{mod,session}.rs` — no way to ask for a commit from outside. Target: `TextEdit::commit_in_session`, `SessionField` written at the end of each pass in session, `EditSession::{commit_asked, ask_commit}`; calls `request_repaint`. Doc of `committed` names the third cause. Test, in `a_session_commits_once`: asked → `(false, false, true)`, then blur → `(false, true, false)`; asked, changed, blur → the blur commits again; asked while disabled → no commit. Field at "3", "7" and the ask in one frame → `committed_text == Some("37")` once with the caret at the end, focus unchanged; no field → `false`; own edit menu open → `true`.
- [ ] **PAN-1b** `palantir/src/widgets/drag_value/mod.rs:485` — an asked commit would close the editor. Target: `closed = edited.ended.is_some() || !TextEdit::in_session(ui, id)`; on a commit that does not close, `draft.base = value.stored()` and `draft.typed = false`. Test: 3, type 7, ask → value 7, `committed`, `is_editing`; then Escape → still 7. "abc", ask → value 3, no commit. (PAN-1a)
- [ ] **PAN-1c** `palantir/src/widgets/editable_label/mod.rs:258` — same. Target: `ended.is_some() || !in_session`. Test: ask mid-rename → `committed_text` once, `is_editing`. (PAN-1a)
- [ ] **PAN-1** `crates/darkroom/src/gui/app/session/mod.rs:197`, `crates/darkroom/src/gui/app/mod.rs:471`, `crates/darkroom/src/gui/frame/requests/mod.rs`, `crates/darkroom/src/gui/command/mod.rs` — chords and the close request act before the field commits. Target: `HeldAsk`, `Requests::{hold, take_held}`, `Command::keeps_edit`, `Session::raise`, `App::release_held` as in Calls; `SessionHarness`'s own record loop releases held chords too. Test, `crates/darkroom/src/gui/app/tests.rs`, a table over a clean saved document, Int input at 3, its inspector field focused with all selected, "7" typed, no Enter: Ctrl+S → the file holds `Int(7)` and the field still edits; Ctrl+Q, Ctrl+N, Ctrl+O and a close request → the discard dialog is up, the document holds `Int(7)`, the quit flag is down; Ctrl+W on the inspector's tab → `Int(7)`, tab closed; Ctrl+, over a node's field → `Int(7)`; Ctrl+R → the compiled constant is 7; Ctrl+D with the node selected → the copy holds 7; "7" and Ctrl+S in one frame → 7; Ctrl+0 → `Int(3)`, still editing. Preferences' library folder typed, then Ctrl+Q → the preference holds the text. (PAN-1a, b, c)
- [ ] **VSE-1** `crates/darkroom/src/lib.rs:100`, `crates/darkroom/src/gui/app/mod.rs:465` — a desktop hand-over drops the draft. Target: `App::hand_over` routed there, taken in `record` through `hold`. The between-frames call in `a_prompt_over_an_open_menu_takes_one_pass_and_the_focus` moves to `hand_over`, still one pass. Test: clean document, draft "7", `hand_over(other)`, one frame → dialog up, `Int(7)`, document not replaced. (PAN-1)
- [ ] **VSE-2** `crates/darkroom/src/gui/app/mod.rs:~690` — a landed archive drops the draft. Target: `land_open` takes `ui`; where `given_up` and no dialog is up, `hold(LandOpen)` before `opening.take()`, and on release judge again. Test: extend `an_archive_unpacks_beside_the_open_document`: draft "7" as the unpack lands → dialog up, `Int(7)`; without a draft it opens unasked, as now. (PAN-1)
- [ ] **VSE-4** `crates/darkroom/src/driver/backend.rs:177` — the window's open does not see a draft. Target: before `open_driven`, in `UnsavedEdits::Refuse`, `TextEdit::commit_in_session` in `with_app` (its closure takes `&mut Ui`, which palantir's `query` already hands over), then `settle`. (PAN-1a)

## Batch 2: The stretch

Files: `crates/lumos/src/image_ops/stretch`.

- [ ] **OPS-1, LNA-4** `crates/lumos/src/image_ops/stretch/mod.rs:92,189,225,492` — the strength is raw D and the
  fields are formula letters. Target: `StretchMethod::Ghs` as in Data structures; `Curve::of` builds
  `GhsShape { d: strength.libm_exp_m1(), b: local_intensity, sp, lp, hp }`. `validate` names and ranges:
  "ghs strength" finite and in [0, 10]; "local_intensity" finite and in [-5, 15]; "symmetry_point" finite and in
  [0, 1]; "shadow_protection" "at least 0 and at most symmetry_point" and "highlight_protection" "at least
  symmetry_point and at most 1", both against `symmetry_point`; "target_background" becomes "target_bg".
  In lens, `From<&HyperbolicStretchKnobs>` (`config/processing.rs:224`) passes each knob to its namesake; the help
  of `strength` adds "On the logarithmic scale of GHS tools and Siril."; Hyperbolic Stretch gets `.revision(1)`
  (`crates/lens/src/astro/nodes/processing.rs:53`) and its entry in `crates/lens/snapshots/func_outputs.ron` is written anew with
  `LENS_SNAPSHOTS=update`. Callers that state a D take `ln(D + 1)`: 3 → 1.386294, 5 → 1.791759, 20 → 3.044522,
  100 → 4.615121, 5000 → 8.517393 (`stretch/tests/mod.rs:472,622,647,794,901`, `stretch/tests/real_data.rs:61,105`,
  `image_ops/bench.rs:109`, `internals/characterization/mod.rs:415`); `crates/lumos/snapshots/stretch.ron` is written anew
  if its bits move. Test: strength `ln 3`, b 0, sp = lp = 0, hp 1 gives `f(0.5) = 0.632121/0.864665 = 0.731059`
  within 16ε (today 0.633975); `ghs_matches_an_f64_reference_through_both_limits` adds d = 147.41316 and 22025.465
  to its three; the refusal table (`image_ops/tests.rs:281`) takes the new names and adds strengths −1 and 10.5 and
  local intensities −5.5 and 15.5; `crates/lens/src/astro/nodes/tests.rs:860` states `strength`, and `:984` asserts that the message holds
  "shadow_protection" and "symmetry_point".
- [ ] **OPS-4, VOP-1** `crates/lumos/src/image_ops/stretch/mod.rs:279,343` — a MAD of 0 fails an image that is not
  flat. Target: `Bg::of_channel` notes before `MedianMad::of_mut` whether all samples are equal; if so σ is 0, else
  `max(measured, image.metadata.derived.quantization_sigma().unwrap_or(0.0))`, and 0.001 where that is still 0
  (`const UNMEASURED_SIGMA: f32 = 0.001`). `AutoBg::new` first returns `OpError::Flat { value: median }` for σ = 0.
  Auto Stretch's revision 2 → 3 and its `func_outputs.ron` entry. Correct the docs of `UnreachableBg` and
  `DisplayStretchError::Stretch` where they name the flat case. Test: 100 samples, 60 of 0.08, 20 of 0.07, 20 of 0.6:
  `auto_stf()` and `auto_asinh()` put 0.08 on 0.25 within 1e-5 (today `UnreachableBg`); 0.08 throughout gives
  `Flat { value: 0.08 }`; an RGB image with that plane twice and one plane of zeros stretches color-preserving.
- [ ] **TSL-14a** `crates/lumos/src/image_ops/stretch/tests/mod.rs:590` — delete `ghs_d_controls_strength`, held by the
  f64 reference. (After OPS-1.)

## Batch 3: File identity and the decode's version

Files: `crates/common/src/fs/file_identity`, `crates/lens/src/image/codec`, `crates/lumos/src/frame_store/decode_cache`, `crates/lumos/src/io/decoder`, `crates/scenarium/src/exec/cache`.

CIO-1 goes before PER-2 and VEN-1, so `SIDECAR_PIN` moves once.

- [ ] **CIO-1** `crates/common/src/fs/file_identity/mod.rs:20` — a remount moves every persisted key. Seen: one exFAT image mounted twice, with another between, had two `st_dev` numbers and one inode. Target: `FileIdentity`, `FileId`, `Observed` as above; `file_id` and its bytes in `write_to` go; `FolderId::of` (`folder_watch.rs:144`) reads `Observed::file_id`; `lib.rs:61` exports `FileIdentity` alone. Raise scenarium's `DOMAIN` to `scenarium-cache-v10`, set lumos's `SIDECAR_PIN` to the new digest. Docs: `FileIdentity`, the trust boundary in `digest/mod.rs:27` ("on a system that states no change time, or states the modification time as it, as FAT on Linux"), `FileStamp`'s refusal keeps only the change time. Test: `write_to` layout 8 + 16 + 1 = 25 bytes unstated, 41 stated; `a_rewrite_that_restores_the_mtime_moves_the_identity` ends with the renamed replacement, its modification time restored too, differing in `changed_ns`; the `file id` rows leave `file_identity_folds_every_field`, whose base layout ends in one `0`.
- [ ] **SCA-2** `crates/scenarium/src/exec/cache/stamp_job/mod.rs:143, :214` — Windows identities leave out the change time, so an edited file is served stale. Target: delete `from_metadata` and `platform::stated`; `stamp` and `collect_files` as under Calls; add `platform::observe_entry`. `FileStamp::of` takes `Metadata`'s length and modification time itself, through `common::epoch_offset_ns`, made `pub`. Test, `stamp_job/tests.rs`, on every system: write `aaaa`, stamp; wait 20 ms, write `bbbb`, set the modification time back, stamp: the identities differ; the same for the file inside a stamped folder. (With CIO-1.)
- [ ] **PER-2** `crates/lens/src/image/codec/tests.rs:343` — the record pin sees nothing inside an absent `Option`. Target: `full_metadata()`, moved from `frame_spill/tests.rs:104`, `pub` through `lumos::internals`; lens's pin and lumos's sidecar pin both hash it; `a_planar_image_round_trips_whole` compares the metadata's RON. `VERSION` stays, as the layout does not move; the pin's text says so for a change of fixture. Test: the pin; swapping `total_exposure_s` and `end_mjd` fails it.
- [ ] **VEN-1** `crates/lumos/src/frame_store/decode_cache/frame_spill/tests.rs:197` — the fixture leaves `temperature_difference: None`. Target: `full_metadata` sets it (`Sensor`, frame -10.0, dark -5.0). Test beside it: the fixture's RON holds no `None`. (With PER-2, after CIO-1, so `SIDECAR_PIN` moves once.)
- [ ] **PER-1** `crates/lumos/src/io/decoder/decode_version.rs:6` — a changed decode keeps old frames and masters valid. Target: `DECODE_REVISION` first in `fingerprint`'s pins; new `metadata_snapshot(snapshot, name, &ImageMetadata)` digests the RON, called for the four decode references (not in `image_snapshot`, which other stages share). Doc of `DECODE_VERSION`: "raised by hand; the references catch who forgot, but hold no refused file, and RAW only under `cargo real-data`"; `fingerprint`'s doc loses "rather than a number bumped by hand". Rewrite with `LUMOS_SNAPSHOTS=update cargo gate-test decode_snapshot`, and `raw_cfa` with `LUMOS_SNAPSHOTS=update cargo real-data raw_decode_snapshot`. Test: `decode_snapshot` fails with the linear read's `domain.scale` forced to 1.0; today it passes.

## Batch 4: Raw files

Files: `crates/libraw`, `crates/lumos/src/io/decoder`, `crates/lumos/src/io/raw`.

Run `cargo real-data raw` as well: a whole file of each camera has to load as before.

- [ ] **RAW-1** `crates/libraw/src/libraw.rs:243`, `crates/libraw/shim/internal.cpp` — a RAW cut short decodes as `Ok`, its lost rows repeated or
  all ones, in every decoder that drops `fread`'s count or uses `get_char`'s -1. Target: `CountingInput`, `libraw_lumos_unpack`,
  `libraw_lumos_sensor_data`, `SensorData`, `LibrawError::Truncated` and the order under Calls. The shim fn calls `raw->unpack()` after the swap and
  restores as under Ownership; it takes the thread count as today through `libraw_lumos_set_decode_threads`. `libraw_lumos_tiles_readable` stays, for
  damaged tiles, and runs after the original input is back. Tests:
  - `stated_end`, offset 100: Olympus size 50 → 150, size 0 → 100; Panasonic encoding 4, raw 28 × 2, flags 0 → 100 + 64 = 164, flags 0x2008 →
    100 + 16384 = 16484; encoding 5, raw 20 × 2, 12 bpp → 100 + 2·2·16 = 164, 14 bpp → 100 + 2·3·16 = 196; `sony_arw2_load_raw()` → `None`.
  - `cut(24)` false, `cut(25)` true.
  - In libraw.rs `tests`: 864 zero bytes as a 24 × 24, 12-bit dump (`Libraw::init`, then `sys::libraw_open_bayer` with the arguments of
    `shim/tests.rs`), `codec_facts().name` `packed_load_raw()`. Whole → `Ok`. `file.truncate(864 - 30)` after the open → `Truncated`: the last row
    starts at 828, so LibRaw's own end check, made at a row's start, passes, and today it is `Ok`. `truncate(864 - 24)` → `Ok`, the allowance.
  - A synthetic ARW: `synthetic_dng::file` takes the make and whether to write tags 50706 and 50708; make `SONY`, compression 32767, 64 × 64, 12 bits, one
    strip of 4096 bytes, name `sony_arw2_load_raw()`. Whole → `Ok`; cut by 1024 → `Truncated`, today `Ok`. If LibRaw does not identify the
    file so, drop this case; the packed one holds the mechanism.
- [ ] **RAW-1b** `crates/lumos/src/io/decoder/decode_version.rs` — RAW-1, RAW-3, RAW-4 and RAW-6 change what a decode accepts or states, and the snapshots see
  none of it, so a kept master made from a cut dark stays valid. Target: raise PER-1's `DECODE_REVISION` once for the batch. (After PER-1.)
- [ ] **RAW-2** `crates/libraw/build.rs:41` — MSVC compiles LibRaw with no unwinding model, so each throw leaks and is undefined behavior. Target:
  `.flag_if_supported("/EHsc")` in the chain, with its reason; in `shim/internal.cpp`, `#if defined(_MSC_VER) && !defined(_CPPUNWIND)` / `#error`.
  Test: the `#error`, on the Windows lane.
- [ ] **RAW-3** `crates/lumos/src/io/raw/raw_decoder/mod.rs:33` — Panasonic's lossy codecs, and Samsung's third (**VRW-1**), state a quantization of one ADU.
  Target: `RawDecoder` as above; `CodecFacts::panasonic_encoding` from `SensorData`; `quantization_sigma` tests `decoder != Lossy`. `Lossy`: CR3
  and compressed Fuji as today; `panasonic_load_raw()` unless the encoding is 5; `panasonicC6_load_raw()`; `panasonicC8_load_raw()`;
  `samsung3_load_raw()`. Test, rows of `a_decoder_classifies_by_its_name_and_codec`: `panasonic_load_raw()` at 4 → `Lossy`, at 5 → `Other`; C6 and C8 →
  `Lossy`; C7 → `Other`; `samsung3_load_raw()` → `Lossy`; `samsung_load_raw()` → `Other`; the CR3 and Fuji rows as `Lossy` or `Other`. (After
  RAW-1, for `SensorData`.)
- [ ] **RAW-7** `crates/lumos/src/io/raw/raw_decoder/mod.rs:49` — names five decoders this build cannot select. Target: match `nokia_load_raw()` alone; name only
  Nokia in the variant's doc and in `RawError::MosaicSetAtDecode`'s (`error.rs:37`); drop the `rpi` and `pentax` test rows. (With RAW-3.)
- [ ] **TSL-4** `crates/lumos/src/io/raw/mod.rs:125` — no test holds the refusals made at identify. Target: `admitted`, called by `identified`, and
  `header_readable`, called by `frame_info`. Test: `(true, Other)` → `SuperCcd`; `(false, PhaseOne)` → `PhaseOne`; `(false, FloatingPoint)` →
  `FloatingPoint`; `(false, Lossy | FiltersAtDecode | Other)` → `Ok` of itself; `header_readable(FiltersAtDecode)` → `MosaicSetAtDecode`,
  `Lossy` and `Other` → `Ok`. (After RAW-3.)
- [ ] **RAW-4** `crates/lumos/src/io/raw/black_level/mod.rs:117` — a DNG with an odd ActiveArea origin gets its black pattern on the wrong channels. Target:
  `libraw_lumos_active_origin` (through `Access`, as `tiff_ifd` is protected: the entry whose `offset` is `data_offset`, its `t_tm`, `t_lm`),
  `Libraw::active_origin`, `LibrawBlack::pattern_origin`. In `unpack` it is `layout.margin - active_origin` per axis for a file with
  `dng_version != 0`, and zero for any other. LibRaw only moves the margin up; if it lies before the origin, use zero. The fold reads cell
  `((c / 2 + origin.y) % height) * width + (c % 2 + origin.x) % width`; `BlackRepeat::at` adds `origin` before its remainders. Test: filters BGGR with the second green as 3
  (`0x3636_3636`, as LibRaw leaves it), a 2 × 2 pattern `[100, 200, 300, 400]`, origin (1, 1): the levels at visible (x, y) = (0, 0), (1, 0), (0, 1), (1, 1) are 400, 300, 200,
  100; with origin (0, 0) they are 100, 200, 300, 400. A 3 × 1 pattern `[0, 10, 20]`, origin (1, 0): columns 0, 1, 2 add 10, 20, 0.
- [ ] **RAW-6** `crates/lumos/src/io/raw/black_level/mod.rs:89` — a DNG with MaskedAreas keeps truncated means. Target: test the masked means first, the DNG
  levels only where they do not match. Test, in `the_masked_mean_replaces_its_truncation`: the same input with
  `dng: Some(DngLevels { black: 0.0, cblack: zeros })` → common 2048.37, today 2048.
- [ ] **RAW-5** `crates/libraw/src/color_data.rs:16`, `crates/lumos/src/io/raw/unpacked_raw.rs:355` — docs call every limit a maker note's. Target: name LibRaw's
  `maximum / 1.07` for a Nikon that states none and a DNG's `LinearResponseLimit`, with the D700 reason. Test, a separate assertion: black 1008, limit 15311, maximum 16383 →
  15311 − 0.005 · 14303 = 15239.485.
- [ ] **TSL-5** `crates/libraw/src/sensor_layout.rs:27`, `processed_image.rs:36` — no test holds the bounds before two raw-pointer reads. Target: `sample_count`,
  which `samples` calls. The header struct has no `Default`; the test builds it by field. Test: raw 10 × 8, visible 6 × 4: margin (4, 4) → `Ok`;
  (5, 4), (4, 5), raw width 0, visible height 0 → `Geometry`. 2 × 3 pixels, 3 colors, 16 bits: `data_size` 36 → 18; 35 → `ProcessedSize { actual: 35, expected:
  36 }`; 8 bits → `ProcessedShape`; 0 colors → `ProcessedShape`.

## Batch 5: Depth, ids and constants that end the session

Files: `crates/darkroom/src/gui/graph_ctx`, `crates/scenarium/src/decl/ports`, `crates/scenarium/src/graph/graph_set`, `crates/scenarium/src/graph/remap`.

- [ ] **GAT-1** `crates/scenarium/src/graph/graph_set/program_shape.rs` `of_node` (SCS-1, THM-1, PNC-3): an instance of a compound with no func measures 1 level, so eight nested ones pass and the compile panics. Target: `levels: inner.levels.max(1) + 1`; doc as in Data structures. `node_count` stays. Test, beside `a_ninth_level_is_refused_and_detached`: empty compounds 1..=8, each placing the next. `admit_nodes(Main, [instance(1)])` = `Err(TooDeep { graph: Main, levels: 9 })`; `instance(2)` = `Ok(())` and the set compiles to 0 program nodes; with `instance(1)` inserted, `reconcile` ghosts it as `DetachReason::TooDeep`.
- [ ] **GAT-2** `crates/darkroom/src/gui/graph_ctx/node_ctx.rs` `NodeCtx::resolve` (THM-1): a ghost instance in a pane shown through a path of 7 ids calls `path.child` and panics. Target: take the instance arm only when `declaration.is_ok()`; a ghost has `RunView::None`. Test: a ghost instance resolved with `through` of 7 ids gives `RunView::None`.
- [ ] **GAT-3** `crates/scenarium/src/graph/remap/mod.rs` `Side::of` (SCS-2): an unnamed port's ghost keeps its old id, which the new func may declare later. Target: `Some(new) => Landing::Port(new)`, `None =>` always `Landing::Ghost(PortId::moved(old, taken))`, `taken` as in today's mint loop; drop the `declared.contains(&old) || …` condition; the module decision reads "an unnamed port moves to an id derived from it". Tests: in `remap/tests.rs`, `a_replaced_node_keeps_what_the_map_names_and_ghosts_the_rest` and `a_load_moves_a_redirected_funcs_nodes…` find the ghost by its saved name and assert its port is not 2. New: replace `blur` (1 `x`, 2 `y` = 0.5) by F v1 (input 1), then reconcile against F v2 (adds input 2 Float, default 9.0) with v1's manifest: input 2 is live at `Const(Float(9.0))`, and one ghost named `y` holds 0.5. Two runs from one set are equal.
- [ ] **GAT-4** `crates/scenarium/src/decl/ports/mod.rs` `InputDecl::accepts_const` (CNV-4): `Const(Float(inf))` on a Float input with no span loads, then `float_speed` gives `inf` and `DragValue::speed` panics. Target: first of all, return `false` for a `ConstValue::Float` that is not finite, for every type and both strictnesses. An interface default of `inf` then fails as `PortsError::InvalidDefault`, as any wrong default does. Test: infinity, negative infinity and NaN are refused on Float and `Any`, `f64::MAX` is taken; `DynamicValue` of infinity still `fits(Float)`; a set with `inf` on one input reconciles to one `GhostedBinding`.

## Batch 6: What a document's load lets through

Files: `crates/darkroom/src/core/document`, `crates/scenarium/src/decl`, `crates/scenarium/src/graph`.

- [ ] **GAT-8** `crates/darkroom/src/core/document/mod.rs` `preview_stretch` (SGR-1, PNC-7): a Display wired from a const-only `Inputs` port is admitted, then hits `unreachable!`. Target: `GraphSet::constant_at`, which follows a wire from an `Inputs` node to the same port id on `path.instance()` in the graph of `path.parent()`; `preview_stretch` reads it, else the default. Test: a compound whose const-only enum input feeds a Preview's Display; the instance bound to a stretch that is not the default gives that stretch; unbound gives the default; through two nested compounds the outer constant.
- [ ] **GAT-9** `crates/darkroom/src/core/document/viewport.rs`, `graph_view.rs` `repair` (PNC-9): a zoom of 1e-38, or a pan or position of 1e38, overflows to infinity and the next gesture panics as a malformed intent. Target: `is_valid` holds zoom to `CANVAS_ZOOM_MIN..=CANVAS_ZOOM_MAX`, which `pan_zoom::CANVAS_ZOOM` is built from; `repair` alone also resets a pan, node or tie position that is not `is_reachable` (`ViewportReset`, `PosReset`, `TiePosReset`). `GraphView::validate` keeps the finite check on positions. Test: zoom 1e-38 and pan 1e38 each load as `Viewport::default()` with one `ViewportReset`; zoom 0.1 and 5.0 stay; a node at 1e38 loads at the origin with `PosReset`, one at 16777216.0 stays; `SetViewport` with zoom 0.05 is `InvalidViewport`.
- [ ] **GAT-10** `crates/scenarium/src/decl/saved_decl.rs` (SDL-3): a manifest that lists one port id twice decodes, then panics in `PortMap::propose`. Target: `SavedDeclRepr` and `check_ids` over inputs, outputs and events. Test: inputs `1 "a"`, `1 "b"` fail with `DuplicateId { list: Inputs, idx: 1, port_id: 1 }`; the same id on an input and an output decodes.
- [ ] **VTS-2** `crates/scenarium/src/graph/mod.rs:764-803`, `exec/schedule/mod.rs:354`, `crates/darkroom/src/core/document/mod.rs:737` — a validator that
  always answers `Ok` passes every test that calls it. Tests, one table each, one corruption a row on a valid subject:
  - graph (`graph/tests.rs`, over `TestGraph::sample()`, an absent id `x`): a constant on an input of `x` → `BindingMissingNode`; a
    subscription whose event is on `x` → `MissingSubscriptionEmitter`; whose trigger is → `MissingSubscriber`; a ghost subscription and a
    ghost binding on `x` → `GhostMissingNode { x }`.
  - schedule (`schedule/tests.rs`, a planned chain a → b → sink): order plus one entry → `OrderTooLong`; `[a, a]` → `DuplicateNode`;
    `[b, a, sink]` → `BeforeDependency { b, a }`; an index one past the last → `NodeOutOfRange`; `RunSchedule::default()` →
    `SetLen { States, 0, 3 }`; the sink dropped from the order → `UnscheduledNodeDecided` with its state.
  - document (`core/document/tests.rs`): a compound's side removed → `SideMismatch`; `through` naming no instance → `StaleThrough`; `active` a
    compound with no tab → `ActiveMissing`; a tab on an absent graph → `MissingTab`; line 158's `is_err()` → `StaleActivePreview { plain }`.

## Batch 7: What a run said, by func and port

Files: `crates/darkroom/src/driver`, `crates/darkroom/src/gui/state`, `crates/scenarium/src/exec/executor`, `crates/scenarium/src/exec/report`.

- [ ] **THM-2, PNC-4 (a)** `crates/scenarium/src/exec/report/node_status.rs`, `exec/compile/compiled_graph.rs:39`, `exec/compile/mod.rs:~275`, `exec/executor/mod.rs:295`; a missing input is a position. Target: `ExecInput::port`, `NodeExecStatus::MissingInputs { ports: Vec<PortId> }`, filled with `input.port` where `schedule.input_missing(input)`; `CompiledGraph::func_id`; `internals::engine` `missing_ports -> &[PortId]`; `node_builder` numbers its inputs from 1. Test: change the expectations of `exec/engine/tests/missing_inputs.rs:63` and `compile_regressions.rs:144` to the id `sum`'s first input declares; add to the first a func with inputs under ids 5 and 2, both unbound and required: `[PortId::new(5), PortId::new(2)]`, the declared order.
- [ ] **THM-2, PNC-4 (b)** `crates/darkroom/src/gui/state/run_state/mod.rs:71,107,364-380,398-420,470-`; a row says nothing of the func that ran. Target: `NodeRunState::func`, `new`, `logs()`; `node(id, func)`; `assert_reported` becomes the lookup of `func_id`, with `expect`; a row of another func is replaced by `new(func)`; `exec_status(id)` and `logs(id)` go. Readers: `node_ctx.rs:84-93`; `inspector.rs:99-101` through a `NodeCtx::logs`; `dock_panes.rs:161` through `Document::program_func`; `crates/darkroom/src/driver/state.rs:~368`. `NodeCtx::missing_inputs -> &[PortId]`, and `InputCtx::missing` compares `declared.id`. `NodeRun::of` finds the name by `decl.ports().input(id)`, with `expect`: the func is the one that ran, and a func's ports are fixed for the session. `test_internals::{progress, complete}` take each node's func. Test: beside the context tests, a node of func A (inputs 1 and 2, both missing) completes; `missing()` is `[true, true]`; replaced by func B (one input, id 1): status `None`, `missing()` `[false]`, logs empty, `ram_bytes` 0; undo: `[true, true]` again; then an `Installed` report of B's program with no run: still `None`. In `crates/darkroom/src/driver/state.rs`: the same Replace reports `NotRun`, no panic. (After (a).)
- [ ] **VED-1** `crates/darkroom/src/gui/state/run_state/mod.rs:128-190,376`, `graph_ctx/node_ctx.rs:88-91`, `crates/darkroom/src/driver/state.rs:~370`; an instance put in place of another shows the old compound's result. Target: `InstanceRunState::{from, new}`, both folds start with `new` on the first node inside; `instance(document, library, path)`. Update the module's decision "An instance shows the worst status inside it". Test: instance of X whose inner node failed reads `Errored`, `failed()` that node; replaced by an instance of Y: none; undo: `Errored`; Make Unique instead: still `Errored`; the inner node replaced by another func: none. (After (b).)
- [ ] **SEN-2** `crates/scenarium/src/exec/executor/exec_frame.rs:185` — a twin of a failed node reads "Skipped · input failed". Target: `RunError::SkippedTwin` there; `ExecStatus::Skipped(SkipCause)`; map both in `run_state/mod.rs:474`, count both as skipped in `run_outcome.rs:42`; footer `run_status.rs:87`: "Skipped · input failed" or "Skipped · identical node failed". `NodeRun::Skipped`, the viewer's hint and the theme take either cause. Docs of `mark_skipped`, `ExecStatus::Skipped` and `RunOutcome::skipped_count` name both. Test: `a_failed_leader_skips_its_twin` expects `SkippedTwin` for `double` and `SkippedUpstream` for the sink reading it; `run_state/tests.rs` gets a `SkippedTwin` row: status `Skipped(Twin)`, `skipped_count` 1, `cause` the leader.
- [ ] **TSD-9** `crates/scenarium/src/exec/executor/exec_frame.rs:201` — a twin's write to the disk store is untested. Test: two twins under
  `CacheMode { ram: Keep::Never, disk: true }` with `TestEngine::with_disk_store`; a fresh engine on the folder with only the second twin serves it
  with 0 calls.

## Batch 8: What travels with a definition

Files: `crates/darkroom/src/core/clip`, `crates/darkroom/src/core/edit`, `crates/darkroom/src/core/shared_library`, `crates/darkroom/src/gui/pane`.

- [ ] **DOC-1** `crates/darkroom/src/core/clip/mod.rs:62-69,96-104,185-195`, `crates/darkroom/src/core/edit/bring_in.rs:36`, `crates/darkroom/src/core/shared_library/mod.rs:~336`; a paste drops the lock. Target: `Carried` as in Data structures, `Carried::of` in `Clip::copy` and `SharedLibrary::carried`, `CarriedFrom`, `Entered::library_digest`; `ClipCompound` and `Carried::library` go; `HEADER` is `"darkroom clip 4"`. A library file whose side is missing keeps `GraphView::new` and `locked: false`, inside `Carried::of`. Test: extend `a_paste_brings_its_compounds_by_digest`: the source locks `id` before `clip_of`; in the other document the side is locked and `read_only` is `Some(Locked)`. A second row locks only a nested compound: outer unlocked, inner locked. `shared_library/tests.rs:738` `carry` loses its digest argument.
- [ ] **USE-1** `crates/darkroom/src/core/edit/bring_in.rs:~205` `is_held`; a second paste makes a second compound with an empty Save path. Target: `is_held` as in Calls; module doc, first bullet: "equal by digest to the definition held under its id, as its file held it or as it enters". Test: extend the same test with a `Save` input holding `/data/out.tif`: pasted twice into its own document: one compound, `placed == [id, id, id]`, the constant kept; into another document: one compound, the input unbound; again: still one. The same with an empty path input whose func declares a default. (After DOC-1.)
- [ ] **DOC-2** `crates/darkroom/src/core/clip/mod.rs:106-113`, `crates/darkroom/src/core/edit/plan.rs`, `crates/darkroom/src/core/edit/compound_intent/mod.rs:101-145,244`, `crates/darkroom/src/core/edit/{make_unique.rs:56, collapse/mod.rs:322}`, `crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/{mod.rs:182, node_palette.rs:118-137,366}`; a clip loses the names of types this build lacks. Target: `scenarium` `Manifest::with_types` becomes `pub`; `Clip::copy` ends with `.with_types(document.graphs.manifest(library).types().clone())`; `BroughtIn::type_names`, `Plan::{type_names, bring}`; `Placed` and `PalettePick` hold a `BroughtIn` in place of `Vec<NewCompound>`; `NewCompound::type_names` goes with each `TypeNames::default()`. `Clip::paste` calls `bring` even with no compound. `Plan::commit` returns early only when it has neither edits nor names. Test: a document that learned "Mystery" for an unregistered type on a compound's interface port, copied, parsed and pasted into `Document::default()`: `type_name` is "Mystery"; a second row with the type on a ghost port of a plain node and no compound. (After DOC-1.)

## Batch 9: What enters is reported

Files: `crates/darkroom/src/core/edit`, `crates/darkroom/src/core/shared_library`.

- [ ] **GAT-11** `crates/darkroom/src/core/edit/bring_in.rs:69,87` (PNC-10): a pasted, placed or updated definition gets ghosts and nothing says so. (After DOC-1.) Target: `parse` logs repairs at `warn` and keeps `Repair::ghosts` counts per compound; `bring_into` puts each on its `NewCompound`, `take` hands back the update's own; `SetCompound` and `SetDefinition` give them as `EditFacts.entered_ghosts` (0 from Collapse and Make Unique, 0 for a removal); `BitOr` adds them; `Requests::land` warns "the definitions brought in hold N node(s), wire(s) or value(s) kept as ghosts". `DocumentRepair::ghosts` calls `Repair::ghosts`. Test: paste a compound with one node of an unknown func: `facts.entered_ghosts` = 1 and one Edit warning naming 1; a compound that fits: 0 and none; undo and redo: no warning.
- [ ] **GAT-12** `crates/darkroom/src/core/shared_library/publish.rs:195,229,248` (PNC-10): repairs made to the library file by a publish are logged at `info` and lost. Target: `log_repairs` warns and returns the count; `merged` returns it with the document; `Published.repairs`; `App::publish` joins "the publish made N repair(s) to the library file" to `missing_line` with `"; "`, as the document save joins its lines. Test: publish into a file that holds a node of an unknown func: `repairs` = 1; into a clean one: 0.

## Batch 10: Introspection

Files: `crates/common-derive/src`, `crates/common/src`.

- [ ] **CDT-2** `crates/common/src/introspect/mod.rs:43-310`, `crates/common-derive/src/kind.rs` — most of the model has no user. Target: the types above; update `pub use introspect::{..}` in `crates/common/src/lib.rs:82-85` and the docs of both modules; in `crates/lens/src/config_node.rs` drop the `Option`, `Str` and `Null` arms and always use `InputDecl::required`; the test at `crates/lens/src/astro/config/mod.rs:95-126` builds `FieldValue::Int` directly; in `field_config.rs`'s test `count: Option<u8>` becomes `u8`; the comment at `crates/scenarium/src/decl/ports/mod.rs:153-154` names lens's FITS full scale in place of `Option` fields. Test: `u8` field given 256 → `Integer { value: 256, target: "u8" }`, 255 → `Ok`; -1 → the same error; delete the tests of removed kinds.
- [ ] **CDT-3** `crates/common-derive/src/kind.rs:175-252` — an unreadable value becomes the default in silence. Target: "Calls" above; no `let d = Self::default()` in `from_fields`. Test, in place of `introspect/tests.rs:474-507`: `Knobs::from_fields(&[])` panics with the count; `Bool(true)` for `tile_size` panics naming `tile_size`; `Enum("nope")` for `mode` panics naming both. Today each is `Ok(default)`. (With CDT-2.)
- [ ] **CDT-5** `crates/common-derive/src/lib.rs:132-133,187-191,221`, `type_identity/mod.rs:79` — a variant's label is cased by a second rule, and a raw name keeps `r#`. Target: variant label `words::title_case(&name)`, `prettify` for fields alone; names from `ident.unraw().to_string()`, that literal used in place of `stringify!`. Test: variant `HTTPServer` → "HTTP Server" (today "Http Server"); field `r#type` → name `type`, label "Type".
- [ ] **TSD-7** `crates/common/src/libm_ext.rs:263` — in f32 and f64, within 1e-6, at 0.5: sin 0.479425539, cos 0.877582562, tan 0.546302490, asin 0.523598776, acos
  1.047197551, atan 0.463647609, sinh 0.521095305, cosh 1.127625965, tanh 0.462117157, asinh 0.481211825, atanh 0.549306144, exp 1.648721271, exp2
  1.414213562, exp_m1 0.648721271, ln −0.693147181, ln_1p 0.405465108, log2 −1, log10 −0.301029996, cbrt 0.793700526, erf 0.520499878, erfc
  0.479500122; acosh(2) 1.316957897; atan2(0.5, 2) 0.244978663; hypot(0.5, 2) 2.061552813; pow(0.5, 3) 0.125; log₃ 0.5 = −0.630929754; `sin_cos` as the
  two.

## Batch 11: The constant's shape

Files: `crates/darkroom/sample`, `crates/lens/src/astro/config`, `crates/scenarium/src/data`, `crates/scenarium/src/decl/value_domain`, `crates/scenarium/src/exec/cache`.

One change, so the digests move once; afterwards write the sample document anew from the editor.

- [ ] **GAT-5** `crates/scenarium/src/decl/value_domain/mod.rs`, `crates/lens/src/astro/config/preset/mod.rs` (SDL-1, PNC-5): an interface's copy of the picks admits a pick the func no longer has, and `Preset::resolve` panics. Target:
  - scenarium: `CustomType::picks`, `check_variants`, `Library::variants`, `Library::has_variant(DataType, &str)`; delete `ValueVariant`, `ValueDomain::Variants`, `ValueDomain::variants`, `InputDecl::variants`. `DataType::accepts_const`: `Enum(_) | Custom(_)` take `ConstValue::Enum(name)` that `variant(self, name)` admits. `type_default` and `has_type_default` read `Library::variants` for both, so `default_const` and `takes_const` follow. `DynamicValue::fits` passes `|t, _| matches!(t, DataType::Enum(_))`. Reword the module decision on pickers.
  - lens: `add_builder::<P: Preset>` registers `CustomType::new(P::Knobs::DISPLAY_NAME).picks(P::picks())`, called with the six presets (`BgMode`, `DetectionPreset`, `RegistrationPreset`, `CombineMethodChoice`, `AutoStretch`, `ScnrProtection`); `ConfigValue::builder` takes the `CustomType`; `Preset::input` drops `.variants`.
  - darkroom: `const_editor/mod.rs` `show` loses the picker at its top; `Enum(_) | Custom(_)` share the dropdown over `library.variants(data_type)`.
  - Tests adapted: scenarium `decl/func/tests.rs:134-167`, `decl/value_domain/tests.rs`, `library/tests.rs:426-457`; darkroom `core/edit/collapse/tests.rs:471`, `const_editor/tests.rs:418-454`; lens `preset/tests.rs`, `crates/lens/src/astro/nodes/tests.rs:230-255`.
  - Test: custom type with picks `a`, `b`; a compound exposing an input of it; an instance bound to `Enum("gone")`: `reconcile` gives one `GhostedBinding`; an interface default of `gone` gives `InterfaceDefaultDropped`; `Enum("b")` stays live; an output declared `Custom` refuses `Static(Enum("a"))`. (After GAT-4 and CDT-2.)
- [ ] **GAT-6** `crates/scenarium/src/data/const_value.rs` (SDL-2, PNC-6): `Null` on an optional input reaches lambdas that read only `Unbound` and panics. Target: delete `ConstValue::Null` and `Default`, with each arm: `decl/ports/mod.rs:166`, `data/dynamic_value.rs:109`, `exec/cache/digest/mod.rs:169`, `exec/cache/disk_store/format/mod.rs:450,488` (the other tags stay as they are), `internals/test_graph/mod.rs:384`; darkroom `gui/format/shown_value.rs:41`, `const_editor/mod.rs:244,363`, `core/edit/port_edit.rs:214`. `Field::unset` goes; its callers `expect` the kind the gate admitted. In lens `config_node.rs` nothing is left to do, as CDT-2 took `FieldValue::Null` and `Option` fields out. Tests drop their `Null` rows. New: RON `Null` does not decode as a `ConstValue`. (After CDT-2.)
- [ ] **GAT-7** `crates/darkroom/sample/sample.darkroom` (through the editor, by a person or its MCP server): save it once from the editor after GAT-5 and GAT-6, so its `synced` record holds the new digest; never by script. Test: the present sample tests.
- [ ] **TSD-13** `crates/scenarium/src/exec/cache/digest/mod.rs:167` — add to `digest_hasher_encodes_…` (tests.rs:613), through `bytes`: 
  `Float` [1] + f64 LE; `Int` [2] + i64 LE; `Bool(true)` [3, 1]; `String("a")` [4] + 1u64 LE + "a"; `FsPath` [5] and `Enum` [7] the same;
  `FsPaths(["a"])` [6] + 1u64 + 1u64 + "a"; all distinct. (After GAT-6, which leaves these tags as they are.)
- [ ] **TSD-17** `crates/scenarium/src/exec/cache/disk_store/format/tests.rs:404` — rows, each rehashed: a path count of `u64::MAX` →
  `PathListLenOverflow`; count 2 in 18 bytes → `PathCountExceedsPayload` (9 + 2·8 = 25 > 18); path length 9 in 18 → `PathLenExceedsPayload`
  (17 + 9 = 26 > 18); variant byte 200 → `UnknownConstVariant`; a string byte 0xFF → `InvalidUtf8`; `b[FIXED_LEN] = 0` on the Bool blob →
  `UnboundMetadata`; a nonzero version byte at `FIXED_LEN + 20` → `StaticMetadata`; the Bool blob's tag 3 → 0 →
  `PayloadLen { actual: 2, expected: 1 }`. (After GAT-6, which removes `Null`: the last row goes, as no other tag has no payload.)

## Batch 12: Expand, Expose, names and the paste's place

Files: `crates/darkroom/src/core/clip`, `crates/darkroom/src/core/document`, `crates/darkroom/src/core/edit`, `crates/darkroom/src/gui/command`, `crates/darkroom/src/gui/format`, `crates/darkroom/src/gui/frame`, `crates/darkroom/src/gui/graph_ctx`, `crates/darkroom/src/gui/pane`.

- [ ] **RGS-1** `crates/darkroom/src/gui/pane/graph_ui/gesture/wire_ui/mod.rs:~228`; exposing an input drops a constant of another scalar kind. Target: `ConstValue::to_kind`, and `value.to_kind(input.data_type)` before `admits_default`. Test, in scenarium: `Int(3)` on `Float` is `Float(3.0)`; `Bool(true)` on `Float` is `Float(1.0)`, on `Int` `Int(1)`; `Float(3.0)` on `Int` is `Int(3)`; `Float(NaN)` on `Int` is `None`; `Float(2.0)` on `Float` and `String("a")` on `String` stay. In `wire_ui/tests.rs`: a `Float` input holding `Int(3)`, exposed: the port's default is `Float(3.0)`, and the existing instance holds `Live(Const(Float(3.0)))`.
- [ ] **EDT-1, RGS-2** `crates/darkroom/src/core/edit/collapse/mod.rs:354,395-460,515`; Expand of a disabled instance makes live what passed through it. Target: `Expansion::disabled`; in `resolve`, at `Crossed::Out` with `disabled`, a state that names no node of `fresh` is `Unbound`; in `joined_subscriptions`, a subscription that both enters and leaves is skipped when `disabled`. Add to the doc of `expand`: "a disabled instance hands on nothing that only passes through it, as the compile reads it". Test: `an_expand_joins_a_wire_that_passes_through` gains a `disabled` row, each feed then `Unbound`, and a feed "constant inside" (`Int(5)` on the `Outputs` node): live gives `Const(Int(5))`, disabled `Unbound`. `an_expand_joins_the_subscriptions_that_cross_it` gains `disabled`: live is exactly `{tick → worker, worker → sink}`, no ghosts.
- [ ] **FRM-1** `crates/darkroom/src/core/document/free_name.rs`, callers `graph_intent/node_name/mod.rs`, `document/mod.rs:~421`, `port_edit.rs:171`; cubic in the copies of one name. Target: one pass over `held`, noting whether `wanted` is held and collecting each `n ≥ 2` of a name `"{base} {n}"` whose number is written canonically (`n.to_string()` equals the text, so "Light 02" and "Light +3" take no number, as today); then the lowest free from 2. The base is as today. Test: the table in `node_name/tests.rs` stays green; add "Light", "Light 2" to "Light 100": "Light 101", the iterator read 100 items; "Light", "Light 02": "Light 2"; "Light", "Light 3": "Light 2".
- [ ] **USE-5** `crates/darkroom/src/core/clip/mod.rs:43-45,~178`, `crates/darkroom/src/gui/command/{mod.rs:453, clip_commands.rs:34}`, `crates/darkroom/src/gui/frame/pane_ask.rs`, `crates/darkroom/src/gui/pane/graph_ui/mod.rs:161` — a second paste hides the first, and one into another graph can land out of view. Target: `Command::Paste` raises `PaneAsk::Paste`; `answer_ask` takes the stage's `out` and calls `clip_commands::paste` with the canvas place `NewNodeUi::open` computes, shared as one method on the pane. `Clip::paste` offsets by `at − center of the bounds of its nodes' positions`, then steps by the offset while any node of `graph` stands at exactly the place a pasted one takes, at most one step per held node. `PASTE_OFFSET` goes; `DUPLICATE_OFFSET` is `pub(crate)` and the one step. Test: nodes at (0,0) and (100,0) pasted at (500,300): (450,300) and (550,300); again at the same place: (482,332) and (582,332); a third: (514,364) and (614,364).
- [ ] **VED-2** `crates/darkroom/src/core/edit/graph_intent/mod.rs:392-413` — a disabled Save replaced by another writes on the next run. Target: `with.disabled` is the held node's (or ghost node's) flag when `with`'s declaration is a sink. Test: disabled sink by a sink: disabled; by a plain func: enabled; enabled sink by a sink: enabled.
- [ ] **RGS-1 (retype)** `crates/darkroom/src/core/edit/port_edit.rs:121-133` — a retyped port loses its default. Target: the default goes through `to_kind(data_type)` before `admits_default`; doc: "a default its new type cannot take goes with the old type". Test: in `each_edit_leaves_the_interface_it_names`, `Int(1)` to `Float` gives `Float(1.0)`, to `String` none, to `Any` `Int(1)`. (After RGS-1.)
- [ ] **DUP-1** `crates/darkroom/src/core/edit/collapse/mod.rs:~110`, `crates/darkroom/src/core/edit/replace_plan.rs:52-61`, `crates/darkroom/src/gui/format/mod.rs:46`; a refusal names a ghost node `""`. Target: `Document::node_name`; `collapse`, `ReplacePlan::propose`, `node_ctx.rs:131,481`, `inspector.rs:503` (its `""` fallback becomes an `expect`: a wire's source is held), `image_viewer/mod.rs:666`, `dock_panes.rs:77` and `status_bar/mod.rs:257` call it; `replace_dialog.rs:39` prints `from_name` as it is; `format::node_name` goes. The driver keeps raw titles, which it matches with typed names. Test: beside `a_ghost_that_crosses_the_selection_refuses_the_collapse`, a crossing ghost node with no name and `saved: None`: `GhostCrosses { name: "Unnamed", .. }`; the two asserts of `crates/darkroom/src/gui/format/tests.rs:105` move to `Document::node_name`.
- [ ] **DUP-3** `crates/darkroom/src/core/edit/fragment.rs:102`, `crates/darkroom/src/core/edit/collapse/mod.rs:98`, `crates/darkroom/src/gui/command/mod.rs:606`; one filter three times. Target: `fragment::movable`; `selects_copyable` is `movable(..).next().is_some()`. Test: none new, all three are covered.
- [ ] **PAN-6** `crates/darkroom/src/gui/command/mod.rs:587`, `crates/darkroom/src/gui/pane/inspector.rs:87`; one rule twice. Target: `GraphView::only_selected_node`; the inspector's test (~917) moves to `graph_view.rs`.
- [ ] **THM-3** `crates/darkroom/src/gui/graph_ctx/mod.rs:8-10`: "The ghost accessors scan the graph's ghosts, of which a healthy document has none."; `node_ctx.rs:~448`: "as a program id is 129 bytes"; `crates/darkroom/src/gui/format/elapsed.rs:24`: "`s` and `ms` with decimals, `µs` and `ns` whole".

## Batch 13: The worker's mailbox and the folder watch

Files: `crates/lens/src/fs_watch`, `crates/scenarium/src/worker/batch_intent`, `crates/scenarium/src/worker/mailbox`, `crates/scenarium/src/worker/worker_task`.

- [ ] **SWK-1, VWK-2** `crates/scenarium/src/worker/mailbox/mod.rs:29,60,93,102,139` — cache work is dropped by a
  clear or shutdown, and lands in the wrong store. Target: `Pending.sealed`, `Pending::push`, `take_into` as in Calls;
  `BatchIntent::{owes_cache_work, wind_down}`. Update the docs of `Mailbox` ("one graph op" is per batch), `BatchIntent`
  and `Worker::exit`. Tests, `crates/scenarium/src/worker/tests/cache.rs`: move `held` and `entered` from `crates/scenarium/src/worker/tests/event_loop.rs` to
  `crates/scenarium/src/worker/tests/mod.rs`; `disk_cached_graph` with `square` at `Keep::Always` + disk, plus a sink `gate` made by `held`; run
  `RunNodes([square])`, then enter `RunNodes([gate])`; table of posts, then release and `sync`:
  `[store(A), FlushAllCaches]`, `cancel()`, `[Clear, store(B)]` → entries A 1, B 0 (today 0, 0);
  `[store(A), FlushAllCaches, store(B)]` → A 1, B 0 (today 0, 1); with `square`'s blob already in A,
  `[EvictCache([square]), store(B)]` → A 0 (today 1). `crates/scenarium/src/worker/tests/shutdown.rs`: behind the same gate
  `[store(A), FlushAllCaches]`, then `tokio::join!(exit(PATIENCE), async { release.notify_one() })` → `Ok(())`, A 1
  (today 0), and no run completes after the gate's.
- [ ] **SWK-2** `crates/scenarium/src/worker/batch_intent/mod.rs:67`, `crates/scenarium/src/worker/worker_task/mod.rs:184-207,374` — an install throws away fires nothing
  repeats. Target: `keeps_event`, `retain_events`, `ExecEngine::compiled` in production, the void and retain order of
  Calls; delete `seeds.events.clear()` from `Update` and `void_events` from `end_event_loop`; rewrite the docs of
  `push_event` and the comment at `exec/schedule/mod.rs:312`. Tests: `tests/event_loop.rs`, loop running over `source`
  (event `on(&tick)`) and a counting `subscriber`: `settle([fire("source", 0), update()])` → subscriber count 1 (today
  0); the same with `StopEventLoop` added → stays 0. A table for `keeps_event`: same program true; emitter gone, another
  `func_ref`, no subscriber, each false. `batch_intent_graph_op_voids_the_events_fired_before_it` becomes: `Update`
  keeps `[event(0)]`, `Clear` leaves `[]`. Tests that send the first `update()` and a `fire` in one batch settle the
  update first (`runs.rs:8,24,200`, `batching.rs:7`), as no loop fires over a program not installed. (After SWK-1.)
- [ ] **LNI-1** `crates/lens/src/fs_watch/mod.rs:177` — a loop stopped inside the quiet window loses the change.
  Target: `Unfired`, made right after the first `notified()`, `fired()` after the window; correct `signal`'s doc. Test
  beside `debounce_collapses_burst_into_one_fire`, paused time, debounce 200 ms: spawn `fires(es).next()`,
  `notify_one()`, sleep 50 ms, abort and join; a new `fires(es).next()` with no pulse completes after exactly 200 ms
  (today never).

## Batch 14: Who asked, and what is left to refresh

Files: `crates/darkroom/src/core/document`, `crates/darkroom/src/core/io`, `crates/darkroom/src/core/runtime_host`, `crates/darkroom/src/core/shared_library`, `crates/darkroom/src/core/worker_outbox`, `crates/darkroom/src/gui/app`, `crates/darkroom/src/gui/command`, `crates/darkroom/src/gui/pane`, `crates/darkroom/src/gui/state`, `crates/scenarium/src/worker`.

The whole batch is one change, as the darkroom crate reads the worker's activity.

- [ ] **DST-1, USE-4 (worker)** `crates/scenarium/src/worker/activity.rs`, `crates/scenarium/src/worker/worker_task/mod.rs:324,385-399` — the activity
  hides who asked. Target: the `WorkerActivity` struct and `RunKind`, exported; `executing_activity` and
  `resting_activity` become one `activity(&self, run: Option<RunKind>)`; `execute` takes the kind. Test,
  `tests/live_progress.rs`: the first `Activity` of a batch of `RunSinks` → `Asked`; `RunNodes` → `Asked`;
  `RefreshNodes` → `Unasked`; `RunSinks` + `RefreshNodes` → `Asked`; `StartEventLoop` → `Unasked` with `event_loop`; a
  fired event → `Unasked`. (After SWK-2: same functions. With DST-1 (editor), or darkroom does not compile.)
- [ ] **VWK-1** `crates/scenarium/src/worker/worker_task/mod.rs:235,345`, `crates/scenarium/src/worker/active_event_loop/mod.rs:30,58` — a loop that arms no event turns itself off, and an edit put right does not bring it back.
  Target: a rebuild ends in `Running` whatever it armed; `ActiveEventLoop::start` takes an empty list and `failed` then
  pends for good; a rebuild over an empty program also becomes `Running` (never left `Owed`, which would spin) and
  reports the resting activity. Test: source, subscriber, loop on; install with the source disabled → activity
  `{ run: None, event_loop: true }`; install with it enabled; `tick` → subscriber count 1 (today the loop is off).
  `every_seed_is_a_silent_noop` still sees no run. (After DST-1 (worker).)
- [ ] **SWK-3** `crates/scenarium/src/worker/tests/runs.rs` — test only. `frames()`, `[update, RunNodes([absent]), StartEventLoop]`:
  reports in order `Installed`, `Activity{Asked, loop}`, `Activity{None, loop}`, `Error(Exec(NodeSeedNotFound(absent)))`;
  then with no post `Activity{Unasked, loop}` and a `Completed` whose activity is `{None, loop}`. (After DST-1 (worker).)
- [ ] **DST-2, USE-3** `crates/darkroom/src/core/runtime_host/mod.rs:242`, `crates/darkroom/src/gui/app/mod.rs:1092,1124` — an edit does
  not reach the loop without a live preview. Target: `events_asked`, `run_previews` → `refresh` as in Calls,
  `cancel_refresh` called inside it and gone from the host's API and `spend_run`; one bullet in `RunMode`'s doc. Test,
  `runtime_host/tests.rs`: `Frame Event` at 100 Hz, its FPS event (port 2) on `Print` with constant "1", no preview;
  `start_event_loop`, wait for a `Completed` that logs "1"; set the constant to "2", `refresh`; a later `Completed` logs
  "2" within `PATIENCE` (today never). `a_document_that_runs_nothing_makes_no_cache_folder` keeps `runs_asked() == 0`
  with the loop off. (After SWK-2 and LNI-1, as it makes rebuilds more frequent.)
- [ ] **DST-1, USE-4 (editor)** `crates/darkroom/src/gui/command/mod.rs:385`, `crates/darkroom/src/gui/pane/graph_ui/pane_header/mod.rs:108-128`,
  `crates/darkroom/src/gui/app/mod.rs:1309`, `crates/darkroom/src/core/runtime_host/mod.rs:233` — Run refused, or turned into a cancel. Target: `Run` available
  when `run != Some(Asked)`, `CancelRun` when `run.is_some()`; the chip is Cancel Run, lit, only for `Asked`;
  the 100 ms repaint for `run.is_some()`; `run_once` first calls `worker.cancel_refresh()`. Update the enum's other
  readers in the tests of `run_state`, `worker_bridge` and `worker_outbox`. Tests: `command/tests.rs`, `[Run, CancelRun]`
  per run: none → `[Available, Unavailable]`, `Unasked` → `[Available, Available]`, `Asked` →
  `[Unavailable, Available]`, through a `RunState::set_activity` in `run_state`'s `test_internals`; `session/tests.rs`:
  press the chip idle, set `Unasked`, release → `[AppCommand::Run(RunCommand::Once)]` (today `Cancel`);
  `runtime_host/tests.rs`: test helper `run_program` takes the `RunAsk` and `HeldRun` names its `held` id: refresh
  `held`, `wait_entered`, `run_once(&Document::default(), ..)`, never let go → a cancelled `Completed`, then `Fence(2)`
  (today the wait times out). (With DST-1 (worker).)
- [ ] **DST-3** `crates/darkroom/src/gui/state/run_state/mod.rs:331` — a failure of the replaced document's last batch stands on the new
  one. Target: the `Cleared` arm calls `status.succeeded` for `Cache` and `Run`; the outbox's order puts every report of
  the old program ahead of it. Matters more after SWK-1. Test: fold `Error(CacheFlush)`, then `Cleared` → `status.cur()` is
  `None` (today the flush line); the two swapped → the line stands.
- [ ] **SHR-1** `crates/darkroom/src/core/shared_library/scanner.rs:44,115,141`, `crates/darkroom/src/core/io/document/file_job.rs:196-211,247-290` — a panic
  on either thread wakes nobody, and the scan's cause is lost. Target: `OffFrame`; `FileJob` drops `thread`, its `Drop`
  cancels as today and then reads `wait()`, logging `Some(Ok(Exported(Err(..))))`; `poll` keeps the cancelled rule;
  `start_scan` answers `OffFrame<Landed>`. Add the module to `ModuleOrder`. Test in `off_frame.rs`: a body that panics
  "in the body": the wake arrives within 10 s (today it never does), and `poll` panics with that text; a body that
  returns 7: `poll` gives `Some(7)` once, then `wait` gives `None`.
- [ ] **SHR-2** `crates/darkroom/src/core/worker_outbox/mod.rs:44,73` — up to 288 MB is freed under the lock the frame drains through.
  Target: `post` declares `let mut released: Vec<DynamicValue> = Vec::new();` ahead of the guard, so it drops after it,
  and fills it from `published.drain()` on `Cleared` and from the `remove`s on `Evicted`; `publish` binds what `insert`
  returns in a `let` whose guard is a temporary. Test: a custom value whose `Drop` drains the outbox on a
  `common::thread` and counts when that ends within 1 s (`clippy.toml` refuses `try_lock`): a replace, an eviction and a
  clear each count, 3 in all (today 0).
- [ ] **DST-4** comments. `crates/darkroom/src/gui/command/tests.rs:100`: "…Close Tab, Run and Add Node 4, and Backspace.";
  `preview_store/tests.rs:110`: drop "and a zero edge is empty"; `run_state/mod.rs:197` and `crates/darkroom/src/core/document/mod.rs:572`:
  "textures as large as the device takes"; `run_state/mod.rs:5-8`: `Cleared` resets `compiled` and `cache_ram_bytes`,
  `activity` moves by its own reports, and the same in `replace_session`'s doc at `app/mod.rs:795`; `app/mod.rs:88`:
  drop "and the status log they report into"; `:90`: "keyed by `ProgramId`".
- [ ] **TSD-3** `crates/darkroom/src/gui/command/tests.rs`, `core/runtime_host/tests.rs` — idle: the shortcut dispatches `Run(StartEvents)`, `Available`; after
  `WorkerReport::Activity(EventLoop)`: `Run(StopEvents)`, `On`. In `runtime_host`: `StartEvents` ends in `EventLoop`, `StopEvents` in `Idle`.

## Batch 15: The engine's cache

Files: `crates/scenarium/src/exec/cache`, `crates/scenarium/src/exec/engine`, `crates/scenarium/src/exec/executor`, `crates/scenarium/src/exec/resolve`.

- [ ] **SEN-1** `crates/scenarium/src/exec/engine/mod.rs:165` — values whose key the sweep moved stay resident through the run. Target: call `self.cache.release_dead_outputs(compiled)` right after `resolve::sweep`; keep the call at :187. Doc of `release_dead_outputs` (`runtime_cache/mod.rs:779`): "on install, after each sweep and after each run". Test, `engine/tests/mid_run_release.rs`: the four-relay chain, all `CacheMode::ALWAYS`, `relay0` on a constant and recording `tracker.cur` on entry; run, change the constant, run: the second entry reads 0 (today 3), the second run's peak is 4. Second test: `old` (64 B, `Keep::Auto`) made in run 1; `src → mid` (`mid` 128 B, `Auto`) in run 2; run 3 re-keys `src` and cancels from its lambda, with a memory probe over live bytes and a headroom only `mid`'s 128 B overdraw: `old` stays resident (today dropped).
- [ ] **SCA-1** `crates/scenarium/src/exec/cache/runtime_cache/mod.rs:153` — after Save As a RAM-held value never reaches the new store. Target: `RuntimeSlot::forget_blob` sets `BlobState::Owed`; `set_disk_store` calls it instead of `reconsider_blob`, which stays for install and flush and loses "a new store" from its doc. Doc of `set_disk_store`: every blob is owed again; the attach itself writes nothing. Test, `cache_persistence`: `src` pure, counted, `Keep::Always` + disk, into a sink. Store A, run: A holds 1 entry, count 1. Attach B: B holds 0. Run: count 1, B holds 1 (today 0). `reopen()` over B, run: `cached() == ["src"]`, count 1.
- [ ] **SCA-3** `crates/scenarium/src/exec/cache/runtime_cache/mod.rs:169` — Clear cache is undone by a node of the same digest. Target: before the cone, collect the seeds' `RuntimeSlot::digests` and add every node whose slot yields one of them to the seeds. Doc: "wherever a node of the same digest holds them; a node no run of this session stamped has no digest to match". Test, `engine/tests/twins.rs`: `src → double`, `src → double_2`, `Keep::Always`, each into a sink. Run: count 1. `evict(["double"])` names `double`, `double_2` and both sinks; run: count 2. `evict(["double_2"])` names the same four; run: count 3.
- [ ] **SCA-4** `crates/scenarium/src/exec/cache/runtime_cache/mod.rs:209` — unticking "Save to disk" never frees the blob. Target: `prune_store` passes only ids whose `e_nodes[..].cache.persists_to_disk()`. `DiskStore` doc: "one blob per disk-backed node of that program at most. Cost: a node whose bit comes back after the prune recomputes." Test: `a` and `b` with disk into sinks, run: 2 entries. `a`'s bit off, `reopen()`, `prune_store()`: 1 entry (today 2), and a run serves `b` from disk. (After SCA-1, so no slot believes in a pruned blob.)
- [ ] **SEN-3** `crates/scenarium/src/exec/executor/exec_frame.rs:245` — a node about to be skipped logs "running uncached". Target: log only `if !self.has_errored_dependency(node_idx)`. Test: `an_unidentifiable_path_runs_the_node_uncached`, plus a loader that also reads a failing node: `SkippedUpstream`, no log of its own.
- [ ] **SCA-5** `crates/scenarium/src/exec/cache/digest/mod.rs:68` — delete `DigestPod` for `i128` and `f32`; `cache_modes.rs:168`: "four", twice.
- [ ] **TSD-2** `crates/scenarium/src/exec/resolve/mod.rs:63` — a twin of two outputs is untested. Test, `engine/tests/twins.rs`: `src` = 3; pure `pair`
  counts its calls and gives x·2, x·3; `pair`.0 → `sink_a`, its instance `pair_2`.1 → `sink_b`: 1 call, 6 and 9, exactly one of the two in
  `run.cached()`.
- [ ] **TSD-10** `crates/scenarium/src/exec/cache/runtime_cache/mod.rs:360` — in `twins.rs`, three pairs of equal digest: two sinks run twice, a seeded
  node runs beside its twin, and two event sources (`NodeSpec::event("tick", …)`, `run_event_sources()`) both stand in `run.armed_events`.
- [ ] **TSD-18** `crates/scenarium/src/exec/engine/tests/exec.rs:147`, `behavior.rs:55` — a node that spins until 5 ms on an `Instant`, the run timed
  as `total`: `0.005 <= elapsed_secs <= total`, the same in the status and `RunPhase::Succeeded`. Drop both `>= 0.0`.
- [ ] **TSD-16** `crates/scenarium/src/exec/cache/stamp_job/mod.rs` — files created in the order h, c, f, a, e, b, g, d and `sub/d`: the names come back
  sorted (by luck 1 in 40 320).

## Batch 16: Memory on macOS

Files: `crates/common/src/platform`.

- [ ] **RUN-1** `crates/common/src/platform/macos.rs:67` — `available` counts memory in use. Target: `Pressure`, `pressure()`, `reclaimable_pages`; the doc cites both pages and says why the level is read. No caller changes. Test: active 500, inactive 300, free 50, external 200, purgeable 10 gives 260 at `Normal`, 60 at `Warning` and `Critical` (today 850). No test that writes a buffer and watches the system's figure: other tests move it.

## Batch 17: `common::fs`

Files: `crates/common/src`, `crates/lumos/src/frame_store/decode_cache`, `crates/scenarium/src/exec/cache`.

- [ ] **CIO-3** `crates/common/src/platform/unix.rs:81` — EPERM on the folder's open fails a finished save.
  Target: `Err(error) if refuses_open(&error) => return Ok(())`. Test, a table beside `refuses_full_sync`'s: EACCES true, EPERM
  true, EIO false, ENOENT false.
- [ ] **CIO-4** `crates/common/src/fs/mod.rs:336` — the mode is set even when equal. Target: compare
  `file.metadata()?.permissions()` with the destination's and set only on a difference. Test: a durable publish
  over a 0644 file leaves 0644, over a 0600 file 0600.
- [ ] **CIO-2, VFS-1** `crates/common/src/fs/mod.rs:336` — a save drops attributes, ACL and creation time, and on Linux can widen
  the group. Target: `prepare_destination(file, destination, mode)` calls `platform::carry_metadata` for `Durable`.
  macOS: `fcopyfile(from, to, null, COPYFILE_ACL | COPYFILE_XATTR)`, then `set_times(FileTimes::new().set_created(..))`.
  Linux: `flistxattr`, then each `user.*` and `system.posix_acl_access` by `fgetxattr`/`fsetxattr`; an ACL that was
  read and not set narrows the mode by `!0o070`. Windows: `set_created`. ENOTSUP, ENOSYS, EPERM and EACCES are
  passed over, any other error is returned. Tests: `user.darkroom-test` = `red` on the destination reads `red` after a durable
  publish; on macOS and Windows `created()` is unchanged; the modification time is not the old file's; on Linux
  the ACL `user::rw-, user:1:rw-, group::r--, mask::rw-, other::r--` reads back byte for byte, skipped
  where the file system answers ENOTSUP. (CIO-4)
- [ ] **DIO-3a** `crates/common/src/fs/mod.rs:158` — sealing and renaming are one step. Target: `SealedFile`, `AtomicFile::seal`,
  `commit` over both; `commit_as` unchanged. Test: after `seal` the destination holds `old` and one temporary is there; after
  `replace` it holds `new`; a dropped `SealedFile` leaves `old` and no temporary.
- [ ] **DUP-2** `crates/lumos/src/frame_store/decode_cache/mod.rs:43`, `crates/scenarium/src/exec/cache/disk_store/mod.rs:54` — two copies of the
  24 h rule. Target: both call `fs::is_stale_temporary`; the constants go. Test, moved to `common`: `a.bin.1.0.tmp` at
  24 h + 1 s true, at 24 h − 1 s false; `notes.tmp` and `a.bin` at 48 h false.
- [ ] **CIO-5** `crates/common/src/bg_runtime.rs:1` — false doc. Target: "Dropping a runtime stops the tasks on it, so its owner
  ends them first."

## Batch 18: The document file and the recovery

Files: `crates/darkroom/src/core/io`, `crates/darkroom/src/core/open_document`, `crates/darkroom/src/core/recovery`, `crates/darkroom/src/gui/app`.

- [ ] **DIO-3b** `crates/darkroom/src/core/io/document/mod.rs:357` — the check runs before the sync. Target: the call tree above;
  `DocumentFormat::write` and `BundledFiles::write_into` take `&mut AtomicFile` (`ZipWriter<&mut AtomicFile>`). Test: the
  existing conflict tests; the order is held by DIO-3a's test. (DIO-3a)
- [ ] **DIO-6** `crates/darkroom/src/core/io/document/mod.rs:319`, `crates/darkroom/src/core/open_document/mod.rs:412` — Save rewrites a misnamed archive as text and
  drops its files. Target: `SaveTarget`; `save_to` takes `on_disk.format` where `opened == path`, else `SaveTarget::new(path)?`;
  `publish.rs:154, 176` pass `loaded.format`; `save_document_as` (`crates/darkroom/src/gui/app/mod.rs:895`) offers the open file's
  format first. Amend `DocumentFormat`'s doc and AGENTS.md, "The document file". Test: export with one bundled file,
  rename to `x.darkroom`, load, remove its resources folder, load again, save in place: the bytes start with `PK`
  and a load gives the file back; a save to `y.darkroom` starts with `(`.
- [ ] **DIO-2** `crates/darkroom/src/core/io/document/saved_paths.rs:82` — a saved relative path reads back as another. Target: `relative_to(value,
  folder, format)` returns `None` unless `PathForm::of(&joined) == Relative` and, for `ZippedRon`,
  `ResourceName::parse(&joined).is_none()`; `parse` becomes `pub(crate)`. Tests: `<dir>/resources/<64 hex>/a.fits` saved to a
  `.darkroomz` loads as itself with `refused` empty; saved to a `.darkroom` the text is `resources/<64 hex>/a.fits`; on Unix
  `<dir>/C:/x.fits` stays absolute in both. (DIO-6 for `format`)
- [ ] **DIO-4, DIO-7** `crates/darkroom/src/core/recovery/mod.rs:84, 239` — one bad file or one stuck process costs every copy. Target:
  `Recovery::open` as in Calls. A failed `read_dir` of the folder, and a claim, `metadata` or `modified` error, no longer
  returns: each adds an `UnreadCopy`, a failed listing's under the folder's path. `FileLock::lock` goes; its test callers
  (`crates/common/src/fs/file_lock.rs:78, 89`, `crates/darkroom/src/core/io/preferences/tests.rs:530`) use `try_lock(..).unwrap().unwrap()`. Tests: a folder
  named `<uuid>.lock` beside a good copy gives `left.len() == 1` and `unread.len() == 1`; with `folder.lock` held, `open` returns
  `left.len() == 0`, a copy of its own, and the good copy's file still there.
- [ ] **PNC-2** `crates/darkroom/src/gui/app/mod.rs:1233, 1371` — failures are in the log alone. Target: `tick` returns `RecoveryTick`; `StatusFamily::Recovery`.
  Lines: "unsaved work has no recovery copy in this session: {cause}" when `open` fails; "{count} recovery copies in {folder} were not
  read" for `unread`; "the recovery copy was not written: {cause}" for a failed write, cleared by the next one that
  lands. Tests: `a_session_runs_with_no_recovery_folder` also sees the first line; with the copy's path made a
  folder, a dirty document's tick and `finish_write` show the third line, and after the folder is removed and the
  interval passes it is gone. (DIO-4)
- [ ] **TSD-5** `crates/darkroom/src/core/io/export.rs:200` — inputs 7 and 8 `OpenMany`, 9 `Open`: `FsPaths([kept, dropped])` → `FsPaths([kept])`;
  `FsPaths([dropped])` → unbound; `FsPath("")` stays; the export's path list is as before.
- [ ] **TSD-11** `crates/darkroom/src/core/io/document/mod.rs:214`, `document_format.rs:136` — the size rule is written twice and untested. Target:
  `read_within`. Tests: at limit 8, 8 bytes read and 9 give `DocumentTooLarge { size: 9 }`; a `document.ron` stored by `ZipWriter::add_symlink` →
  `NonFileDocumentEntry`; a folder name that is no Unicode, where the system allows it → `NonUnicodeFolder`.

## Batch 19: [move] The job file in two

Files: `crates/darkroom/src/core/io`.

- [ ] **MOD-5** `crates/darkroom/src/core/io/document/file_job.rs` [move] — `JobProgress` to `job_progress.rs`, the file to `file_jobs.rs`.

## Batch 20: Jobs

Files: `crates/darkroom/src/gui/app`.

- [ ] **RGD-1** `crates/darkroom/src/gui/app/mod.rs:823`, `file_job.rs:134` — a second archive is refused. Target: `FileJobs::open` with `next`;
  `load_document` no longer calls `refused_by_job`; `status()` shows `Open` with count 0 while `next` is set; `cancel_job` clears an awaited open itself, and `cancel_running` drops `next` too. Amend the module doc's first bullet and AGENTS.md, "An archive unpacks off the frame". Tests:
  in `an_unpack_gives_way_…`, `OpenAt(first)` then `OpenAt(second)`, both archives, settles on `second` with `awaited` none, no dialog and
  no status; the same from a running pack; behind an export, the export's file is written and `second` opens. (MOD-5)
- [ ] **PNC-12** `crates/darkroom/src/gui/app/mod.rs:387` — a failed export after Quit is unseen. Target: `Awaited`, `App::quit` and `land_job` as in
  Calls; the word "the export is being written: the editor closes once it is"; `carry_on` sets `dont_ask_again` on `awaited`.
  `FileJob`'s drop keeps its log for an app dropped otherwise. Tests: quit during an export leaves the flag lowered,
  and raised once it settles; with the export to an absent folder it stays lowered and the error shows; an edit made
  meanwhile raises the discard prompt. (RGD-1)
- [ ] **APP-1** `crates/darkroom/src/gui/app/mod.rs:813` — replacing the document clears an export's failure. Target: `replace_session` calls `FileJobs::cancel_running`; `cancel_job` calls it too and then clears the Job family, for the command alone. Test: in `an_export_writes_its_file_and_says_what_stopped_it`, after the `absent/plain.darkroom` failure `PendingTransition::New` leaves the status line as it was; `an_unpack_gives_way_to_a_cancel_and_to_another_document` stays green, as `land_job` clears on `Cancelled`.

## Batch 21: Preferences, the library folder and dialogs

Files: `crates/darkroom/src/core`, `crates/darkroom/src/gui/app`, `crates/darkroom/src/gui/dialogs`, `crates/darkroom/src/gui/pane`.

- [ ] **DIO-1** `crates/darkroom/src/core/io/preferences/recent_documents.rs:34` — the merge ignores order. Target: `noted` is the shortest prefix of the
  session's list whose rest is, in order, a subsequence of `base`; `forgotten` is `base` without the session's; the
  result is `noted`, then `on_disk` without either, cut to `CAP`. Tests: base [a, b], session [c, a], disk [d, b, a] → [c, d, a] (was
  [c, a, d]); base [], session [a], disk [b] → [a, b]; `preferences/tests.rs:415` now expects [a, b, both].
- [ ] **PAN-5** `crates/darkroom/src/gui/pane/preferences.rs:407`, `crates/darkroom/src/core/runtime_library.rs:47` — a relative path moves with the working directory.
  Target: `committed_path` returns `path::absolute`, the text as typed where that fails; `Preferences::read` joins `document_path`,
  `library_folder` and both model paths, where relative, to the preferences file's folder; the `absolute` closure of `compose` goes.
  Tests: `a_blank_text_commits_no_path` expects `path::absolute(" a")`; a file at `<dir>/p.ron` with `library_folder` `lib` reads
  `<dir>/lib`; `runtime_library.rs:209` passes an absolute path.
- [ ] **PNC-11** `crates/darkroom/src/core/shared_library/scanner.rs:163` — a lost watch is unseen. Target: `watch_folder` returns the `Result`; the scan's
  thread pushes `ScanProblem::Unwatched` onto the library's problems; `problems_line` adds "the library folder is not watched: its files are
  read at launch alone" last. Test: `problems_line(&[Unwatched(..)])` is that text; after a file problem it follows "; ".
- [ ] **DIO-5** `crates/darkroom/src/core/shared_library/mod.rs:149` — side files are reported and listing errors dropped. Target: one loop over
  `read_dir`: a name that starts with `.` is skipped, an entry's error becomes `ScanProblem::File` with the folder's path. Test:
  `._a.darkroom` holding `x` beside a good `a.darkroom` → one file, no problems.
- [ ] **USE-6** `crates/darkroom/src/gui/pane/graph_ui/pane_header/crumbs.rs:147`, `crates/darkroom/src/gui/pane/interface_card.rs:80` — an absent definition has no word. Target:
  `Absent if side.follows` → "not found in the library"; `Absent if side.shared` → "marked shared, not in the library folder"; `follow` starts a
  new folder's library `outdated: true`. Checkbox: "Share through the library folder", tooltip "Listed once this document is saved in the library
  folder", or "No library folder is set in Preferences". Tests: each of the two words in the header; neither before the
  first scan lands; `poll` clears `outdated`.
- [ ] **APP-2** `crates/darkroom/src/gui/dialogs/mod.rs:201-258` — dialogs start nowhere and name nothing. Target: every ask takes a `DialogStart`, and
  `pick_save_path` loses its own `set_file_name`. Open: `beside` the document. Save As: `at` it, `Untitled` if new. Export: `beside` it,
  `named` by the compound with the format's extension, made portable by a `portable_name(&str) -> String` taken out of
  `ResourceName::new`. Save Image: `beside` it, its stem with `.png`. A path pick: `at` the port's constant, or that folder itself
  for `PathType::Dir`, else `beside` the document. Library folder: the one set. Test: `Dialogs` keeps the last start
  under `cfg(test)`; a compound `A/B` exported from `<dir>/s.darkroom` gives folder `<dir>` and name `A_B.darkroom`.
- [ ] **APP-3** `crates/darkroom/src/gui/app/view_capture.rs:60` — PNG encode and sync in a frame. Target: `ImageSave`, over SHR-1's `OffFrame`, landed in `sweep`, counted by `is_busy`; one that still runs when a second lands is waited for, as a dialog lies between them. Test: after settling, the file decodes to the shot's
  pixels, and a path in an absent folder shows the error.
- [ ] **TSD-1** `crates/darkroom/src/core/io/preferences/tests.rs:200, 416` — lift the 12 edits to one table, add `viewer.mag_filter = Linear` and
  `ml_models.star_removal = Some("s.onnx")`; for each of the 14: `merged(&base, &base, &edited) == edited` and
  `merged(&edited, &base, &base) == edited`; the window stays out.

## Batch 22: Single fixes of the window

Files: `crates/darkroom/src/core/status_log`, `crates/darkroom/src/gui/frame`, `crates/darkroom/src/gui/main_window`, `palantir/src/widgets/drag_value`.

- [ ] **PAN-4** `crates/darkroom/src/gui/main_window/dock_panes.rs:189,228` — a read-only compound's tab opens a rename that is dropped. Target: `read_only = document.read_only(GraphId::Compound(compound)).is_some()`; no `start_editing` where it is; `EditableLabel::stop_editing(ui, editor, EditEnd::Canceled)` where one is open; `MenuItem::new("Rename").disabled(read_only)`. Test: in `a_compounds_tab_renames_it_in_place`, side `locked` → `is_editing(rename_wid(id))` is false after a double click and after the menu item; unlocked → true.
- [ ] **VSE-3** `palantir/src/widgets/drag_value/mod.rs` — Backspace on a focused chip reaches the app's Delete. Target: the chip's input scope takes `KeyFilter::EDIT`; Backspace or Delete opens the editor with an empty draft. Test: chip focused at 7, Backspace → `is_editing`, buffer "", value 7; Escape → 7; in darkroom the selected node is still there.
- [ ] **APP-4**  `crates/darkroom/src/gui/frame/app_ctx.rs:32` → "The job that runs off the frame."; `crates/darkroom/src/core/status_log/mod.rs:34` → "A file job: a pack, an export, or an archive that unpacks."

## Batch 23: The canvas's geometry

Files: `crates/darkroom/src/core/edit`, `crates/darkroom/src/gui/frame`, `crates/darkroom/src/gui/pane`.

- [ ] **CNV-1** `crates/darkroom/src/gui/pane/graph_ui/mod.rs` `record`, `crates/darkroom/src/gui/frame/requests/mod.rs:163`, `crates/darkroom/src/core/edit/edit_facts.rs:55` — after an edit a widget
  raises, wires stay off their ports. Target: at the top of `GraphUi::record`, `if self.recorded_at.replace(cur) !=
  Some(cur) { stage.out.owe_relayout() }`; `owe_after` reads `facts.definition`; the three facts, `strands_geometry` and
  `each_shape_fact_strands_the_geometry` go, with their writers in `crates/darkroom/src/core/edit/step/` (`set_input`, `set_interface`,
  `set_node_name`, `set_compound_name`) and `InterfaceChange::moves_defaults`'s wiring reader if nothing else calls it.
  Correct the two comments at `node_ui/port_row/mod.rs:302` and by `:469` (the wires follow a frame later) and
  `touched.rs`'s "for its own graph alone" (a relayout is the window's). Test, on `SessionHarness`: a node with one wired
  optional Float input that takes a constant, its output wired; `prime(3)`; double click the input's port. After that
  frame a repaint is requested; after the next, `geometry.ports.center(output)` equals the center of
  `ui.rect(wid::port_circle(output))` in world units within 1e-3, and nothing is owed. Repeat with the edit
  `SetInput` Wire to `None` applied outside a pass. In `a_relayout_or_a_run_owed_is_spent_once` the program facts drop `definition`
  where they must owe no relayout, and one row with `definition: true` owes it.
- [ ] **CNV-3** `crates/darkroom/src/gui/pane/graph_ui/scene/canvas_geometry/mod.rs:117` — a culled node keeps the ports of its old declaration. Target:
  `Measured`, `NodeShape`, `Hash for ConstValue` and the walk under Calls. Test: a producer in view, its consumer culled
  and replaced through the commit path, input 1 by input 5; `prime(2)`: `ports.center(view, input 5)` is some, and equals
  within 1e-3 the center measured once it is scrolled in. `NodeShape`: equal for a moved node and for a wire from
  another source; different for a name, a constant 1.0 to 2.0, `0.0` to `-0.0`, Wire to nothing, one ghost port. (CNV-1)
- [ ] **CNV-5** same fn — every node is resolved each pass. Target: walk the ids, resolve as under Calls. (With CNV-3)

## Batch 24: Held gestures, ties and the breaker

Files: `crates/darkroom/src/gui/main_window`, `crates/darkroom/src/gui/pane`.

- [ ] **GES-1** `crates/darkroom/src/gui/pane/graph_ui/gesture/pan_zoom/camera_gesture/mod.rs:67` — a zoom command during a pan or zoom drag is undone. Target:
  `HeldDrag::follow` at the top of `input`; every return sets `left`. Test, on a 1200 × 800 canvas: middle press at
  (600, 400), drag to (700, 400), ask `Framing::Step(In)`, two frames with a still pointer: zoom √2, the world point at the
  center (500, 400) within 1e-3; one more px of drag adds (1, 0) to the pan. With the zoom control held and `Framing::Actual`
  asked: zoom stays 1.0.
- [ ] **GES-3, GES-4** `crates/darkroom/src/gui/pane/graph_ui/gesture/gestures.rs:147`, `crates/darkroom/src/gui/main_window/mod.rs:84` — a second button, or a second pane, acts beside a held
  gesture. Target: `PointerClaim` and `may_act`; `added` becomes `latching == Some(NewNode)`; `act_on` returns unless
  `may_act`, whatever the edge; a dropped wire still opens the palette. Test: extend
  `one_gesture_holds_the_pointer_at_a_time`: with a node held, right click the bare canvas, then another node:
  no palette, no menu, the selection as it was, `group_drag` in flight. On `two_panes()`: hold a node on the left, right-drag 40 px
  on the right: no breaker there; after both releases one undo puts the node back.
- [ ] **GES-2** `crates/darkroom/src/gui/pane/graph_ui/mod.rs:186` — a wire held on a port an edit took away panics in the second pass. Target:
  `GraphUi::settle` calls `Gestures::settle` after the rebuild; `WireUi` and `SubscriptionUi` drop a drag whose start its node
  no longer declares (`node.input`, `output`, `event`, `has_trigger`); `data_type` keeps its `expect`. Test: a `WireUi`
  holding a declared port stays in flight through `settle`; holding a port number its node does not declare, it does not. The same for an event.
- [ ] **CNV-2** `crates/darkroom/src/gui/pane/graph_ui/mod.rs:172` — Rename does nothing for a node out of view. Target: when the middle of the
  node's top edge (`node_world_rect`, else its position) is outside the pane, push `SetViewport` with the stored zoom and
  pan = pane / 2 − that point · zoom, then `start_editing` in the same call. The drain runs before the record, so the cull keeps
  the node in that frame. Test: one node, zoom 1, pan x −6000, `ask(Rename)`, one frame with intents applied: `is_editing`, the
  body's rect is some, pan = pane / 2 − (x + w/2, y). In view: the pan does not move. (GES-1)
- [ ] **VCN-2** `crates/darkroom/src/gui/pane/graph_ui/node_ui/port_row/mod.rs:299`, `:306`, and the output's pair by `:469` — a port's menu and double click act during a held gesture.
  Target: both ask `ctx.pointer() == Free`. Test: a node held, right click a port: no menu open. (GES-3)
- [ ] **GES-5** `crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs:153` — the knob jumps to the pointer. Target: `grab` =
  `knob_angle(band.axis, 0, Free) − knob_angle(press − center, 0, Free)`, where press is the pointer less the drag's travel, through
  the landed stored camera as in `GroupDrag::latch`. Test: tie at 0°, press the knob's center + (0, 10), drag (4, 0): 357.95°
  within 0.01 (today 16.39°); with Shift 0°; the two center presses keep 90°.
- [ ] **GES-6** `crates/darkroom/src/gui/pane/graph_ui/gesture/breaker_ui/mod.rs:91` — a release clears what an undo put back. Target: `Vec<WireKey>`; `release` takes the
  `GraphCtx` and cuts a key only while `wiring()` or `ghost_wiring()` holds that wire or subscription. Test: the
  scribble names a wire, its input holds `Const(5)`: no intent; the wire live, and as a ghost: one `SetInput` to `None` each.
- [ ] **GES-7** `crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/mod.rs:158`, `tie_line.rs:69` — two formulas for one center. Target: `TieLine::center`. Test: three crossings at
  x = 509.8 give exactly 509.8, in the preview and in `TieWires`.
- [ ] **GES-8** `crates/darkroom/src/gui/pane/graph_ui/gesture/tie_ui/tie_widget.rs:254` — repeats `node_grab`. Target: `group_drag::grab`. Existing tests hold it.
- [ ] **TSD-8** `crates/darkroom/src/gui/pane/graph_ui/gesture/breaker_ui/mod.rs:126`, `draw/wire/mod.rs` — on the fixture of `subscription_ui.rs:216`, a
  right drag across the event wire removes the subscription, and one undo restores it.

## Batch 25: [move] Probes and widget ids

Files: `crates/darkroom/src/gui/pane`.

- [ ] **MOD-1a** `[move]` the five files under Layout to `crates/darkroom/src/gui/pane/graph_ui/probe/`; `TieLine::preview` becomes `tie_ui`'s fn. (GES-6, GES-7)
- [ ] **MOD-1b** `[move]` `band_wid` and `zoom_control_wid` to `wid.rs`.

## Batch 26: The canvas's order

Files: `crates/common/src/internals`, `crates/darkroom/src/gui/pane`, `crates/darkroom/src/internals`.

- [ ] **VCN-3** `crates/common/src/internals/module_order.rs:48` — `within` with `::` names no folder. Target: `src.join(self.within.replace("::", "/"))`.
  Test: a fixture two folders deep, one fault found.
- [ ] **MOD-1c** `crates/darkroom/src/internals/module_order.rs` — no test holds `gui`. Target: two cases, `kept` empty in both.
  `gui`: `[dialogs, node_key, path_type, state] [format, port_ref] [theme] [frame] [graph_ctx] [command] [widgets] [pane] [main_window] [app]`.
  `gui::pane::graph_ui`: `[canvas, canvas_input, selection, wid] [canvas_bg, empty_hint, scene] [draw_ctx, unsettled_ctx] [canvas_ctx] [probe] [draw]
  [gesture] [node_ui] [pane_header]`, `outside: ["test_internals"]`. The tests are the check. (MOD-1a, MOD-1b, GES-3, VCN-3)
- [ ] **VCN-1** `crates/darkroom/src/gui/pane/image_viewer/mod.rs:501` — 100 % during a held pan loses its pan. Target: `self.pan = None` beside `self.view = Some(…)`. Test: a
  middle drag held, click the chip, two frames: the view is `zoom_about_pane_center(v, 1.0, pane)`.
- [ ] **CNV-6, DUP-8** `crates/darkroom/src/gui/pane/graph_ui/node_ui/const_editor/mod.rs:253`, `crates/darkroom/src/gui/pane/graph_ui/draw/tie/band.rs:63` — one private `Field::resting(self, ui, text)` with the middle
  ellipsis for `read_only` and `empty`; `BandAxes::preview` renamed `new`, and `of(band)` calls it.
- [ ] **GES-9** `camera_gesture/mod.rs:53` says "middle-button drag"; `anchored_menu.rs:5` names no callers; the doc at `gestures.rs:53` goes.

## Batch 27: The driver

Files: `crates/darkroom-app/src/mcp`, `crates/darkroom/src/driver`, `crates/darkroom/src/gui/app`.

- [ ] **DRV-1** `crates/darkroom/src/driver/mod.rs:155` — a session ended by a signal leaves its folder for
  good. Target: `SessionDir`, `sweep_left` and `common::fs::temp_dir_tag` as in Data structures.
  `SessionDir::create_in` is `TempDir::create_in(temp, TAG)`, then `FileLock::lock(dir.join(LOCK))`.
  `Driver.session` becomes a `SessionDir`; `session.join(x)` becomes `session.path().join(x)`. `sweep_in`
  reads `temp`, and for each entry left behind by the rule above holds the lock through
  `fs::remove_dir_all`; an entry it may not open (another user's) or cannot remove is logged at `debug` and
  passed over; a modified time in the future counts as young. `serve_headless` and `serve_window` each start
  `threads::spawn("mcp-sweep", session_dir::sweep_left)` first. Correct `TempDir::create_in`'s doc, add the
  AGENTS.md decision. Test, in `session_dir.rs`, over a `TempDir::new` parent: a live `SessionDir`, a folder
  `darkroom-driver-1-0` with `lock` and `shots/a.png`, one `darkroom-driver-1-1` with no lock, one
  `darkroom-other-1-0`, a file `darkroom-driver-1-2`. `sweep_in` at `now` = the folders' modified time + 59 s
  leaves 5 entries; at + 61 s it leaves 3: the live one, `other` and the file. Dropping the live one removes
  it. In `temp_dir.rs`: `darkroom-driver-6014-0` → `driver`, `darkroom-a-b-1-2` → `a-b`,
  `darkroom-driver-x-0` and `other-driver-1-0` → `None`.
- [ ] **DRV-4** `crates/darkroom-app/src/mcp/session_thread.rs:144`, `mcp/mod.rs:42-90`,
  `crates/darkroom/src/driver/mod.rs:167` — nothing is read until the launch settled, and a passing failure of
  that settle costs a window's session. Target: `SessionThread::start`, `ServerEnd::NotStarted` and
  `Driver::over` as in Calls; `started`, `startup` and `not_started` go; in `serve_window` the closure makes the
  session on the main thread and only the serving goes to `mcp-server`. The comments in both that say the start
  blocks go. Tests in `mcp/tests.rs`: `start` returns no `Result`; a new test whose `make` waits on a
  channel: `initialize` and `tools/list` are answered before the channel is released, and `darkroom_state`,
  asked before it, after it. `a_document_that_does_not_open_is_refused` becomes: a headless server on a missing
  document ends with `ServerEnd::NotStarted`, and a call asked meanwhile reads "the session did not start: the
  editor did not open …". The third part of `beside_a_window_the_server_outlives_the_session` uses a `make`
  that answers `Err(DriverError::WindowClosed)`.
- [ ] **DRV-3** `crates/darkroom/src/driver/error.rs:24,114`, `crates/darkroom-app/src/mcp/tool.rs:226`,
  `mcp/session_thread.rs:348`, `crates/darkroom/src/gui/app/quit_flag.rs:6` — a person's close reads as the
  agent's own quit. Target texts: `Quit` "the editor quit (File ▸ Quit, Ctrl+Q or the window's close button),
  and the session ended"; `WindowClosed` "the window is gone, and the session with it"; `act` "The editor quit
  at action {n} of {count}, and the session is closed; the actions after it did not run."; `Ended::Quit` "the
  editor quit". `QuitFlag`'s doc: raised once when the editor quits, however it was asked, the title-bar close
  included. Test: in `mcp/tests.rs`, `why` becomes "the session ended when the editor quit", and the quit's
  answer is compared whole.
- [ ] **VDR-3** `crates/darkroom/src/gui/app/mod.rs`, `crates/darkroom/src/lib.rs` (`run_driven`) — a driven window keeps no
  recovery copy, so a client that ends by signal takes the person's edits with it. Target: `LaunchInputs::recovery` becomes
  `Option<RecoveryInputs { folder: PathBuf, left: LeftCopies }>` with `enum LeftCopies { Offer, Leave }`;
  `run_driven` passes the folder with `Leave`, by which `App::new` drops what `Recovery::open` claimed, so
  the next launch finds it. Offscreen stays `None`. Test: with a crashed copy in the folder, a driven app
  shows no recover prompt, an edit writes a second copy, and an ordinary app after it is offered both.
- [ ] **DRV-5** (with VDR-1, VDR-2) `crates/darkroom/src/driver/state.rs:24,190,265,331-358,424,461,549`,
  `driver/mod.rs:281` — a report has no bound but on one graph's nodes. Target: `Listed`, `Room`, `cut` as in Data
  structures; `State::of` fills the active graph first and keeps the order of `graphs`; sorting comes
  before the cut; `ghosts` takes `listed` and keeps an entry with a listed node's name at either end, as
  `wires` does; `focus` goes through `cut(_, TEXT_CUT)`, a constant in `binding` and `ghosts` through
  `cut(format!("{value:?}"), CONST_CUT)`. The tool texts: the report lists at most {NODE_LIMIT} nodes and
  {WIRE_LIMIT} wires, the active graph's first, and each list says how many it `omitted`. Readers of the lists
  in both crates' tests take `.items`. Tests: `Listed::first` of 5 items with room 3 gives 3, `omitted` 2,
  room 0, and a second list of 2 then gives none and `omitted` 2; of 2 with room 3 gives 2, `None`, room 1.
  `cut` of 120 characters is whole, of 200 is the first 120 and `… (200 characters)`. `ghosts` with a filter
  that names neither end is empty. A document of the main graph with 60 nodes and an active compound with 60
  lists 60 of the compound's and 40 of main's, whose `omitted` is 20.
- [ ] **DRV-8** `crates/darkroom/src/driver/shot.rs:77,132`, `crates/darkroom-app/src/mcp/params.rs:233` — the
  error's `nth` is no part of a region. Target: `Region::Nth` and `RegionParam::Nth`. `resolve` hands `index`
  down: a node to `Locator::nth`; a pane to its list of groups, `LocateError::NoNth` past the end; a window or
  a world rect has one match, so an index above 0 is `NoNth` with count 1. `slug` adds `-<index>`. The tool
  text names it. Tests: two groups whose tabs have one name, split 50/50: `Pane` is `Ambiguous`, index 1 has
  the second group's pane rect, index 2 is `NoNth { count: 2 }`; `{"nth": {"of": {"pane": "main"}, "index":
  1}}` reads as the region; its slug is `pane-main-1`.
- [ ] **DUP-10** `crates/darkroom/src/driver/state.rs:461` — `graph.wiring().binding(input).map(…)` in place of
  the search. Held by the state tests.
- [ ] **DRV-9** `crates/darkroom/src/driver/tests.rs:301,1055` — no world place at another zoom. After the scroll, a
  pinch of 1.5 at `World(placed)`; the zoom reads 1.5; `World(placed)` is the node's `screen` corner, and
  `World(placed + (100, 0))` lies 150 px to its right, each within 0.01 px, as the canvas and the locator round
  the product on their own. In the shot test, a world rect of 100 × 50 at zoom 1.5 whose corner has even
  coordinates, so its edges land on whole pixels, gives a picture of 150 × 75.
- [ ] **DOX-6** `crates/darkroom-app/src/mcp/tool.rs:94`, `mcp/params.rs:37` — "in the session's own temporary
  directory" in place of "in RAM".

## Batch 28: Scripts and the workspace's own files

Files: `.cargo`.

- [ ] **DRV-2** `linux/flatpak.sh:52,79,98-104` — it removes `build` and `sdk` in the folder a person names.
  Target: `WORK="$TARGET_DIR/bundle/linux"` always, and `OUT="${BUNDLE_DIR:-$WORK}"` with `BUNDLE="$OUT/…"` and
  `DEBUG="$OUT/…"`, `mkdir -p "$OUT"` before `objcopy`. The guard goes. The header: `BUNDLE_DIR` is where
  darkroom.flatpak and darkroom.debug are written. By hand: `x/build/keep` and `x/sdk/keep` are there after a run
  with `BUNDLE_DIR=$PWD/x`.
- [ ] **DRV-6** `macos/install.sh:13-17,52-57` — it can replace the program with a link to itself. Target: inside
  `if [ -e "$APP" ]`, before the `rm`, exit 1 with "error: $BIN is this bundle's own program; name another
  with DARKROOM_BIN" when either `readlink -f "$BIN"` or the physical folder of `$BIN` (`cd -P … && pwd -P`)
  lies under `$(readlink -f "$APP")/`: the first catches a link from PATH into the bundle, the second the
  bundle's own link. The bundle still links to the unresolved `$BIN`, which outlives an upgrade. The remark
  that `readlink -f` is GNU goes. By hand: both cases exit 1 with the bundle in place.
- [ ] **DRV-7** `macos/bundle.sh:21`, `macos/install.sh:27`, `linux/flatpak.sh:29`, `linux/install.sh:19` — a
  relative folder is read against the script's. Target: before the `cd`, for `BUNDLE_DIR`, `APP_DIR` and `PREFIX`
  where each is used: `case "${BUNDLE_DIR:-/}" in /*) ;; *) BUNDLE_DIR=$PWD/$BUNDLE_DIR ;; esac`. By hand:
  `BUNDLE_DIR=dist …/bundle.sh` from the root writes `./dist/Darkroom.app`. (After DRV-2.)
- [ ] **DOX-1** `rust-toolchain.toml:7` — `targets = ["aarch64-unknown-linux-gnu",
  "x86_64-unknown-linux-gnu"]`, so an arm64 host has the target `cargo lint-x86` asks for. Cost: each host
  fetches one std more.
- [ ] **MOD-8** `.cargo/config.toml:32` — `libraw` in place of `libraw-sys`.

## Batch 29: [move] imaginarium's errors

Files: `crates/imaginarium/src/error`.

- [ ] **MOD-4** `[move]` `crates/imaginarium/src/error/mod.rs:76,119,148` — `CodecError`, `TiffSampleType` to
  `codec/error.rs`, `GpuError` to `gpu/error.rs`, the codec test of `crates/imaginarium/src/error/tests.rs` with them; `lib.rs` exports keep
  their names. First, as the next items add cases.

## Batch 30: Raster decoders

Files: `crates/imaginarium`, `crates/lumos/src/io`.

The PNC-1 items amend `crates/lumos/AGENTS.md`, Memory, "No decode or stage is refused for its size": a decode's allocation that the system refuses
fails the load with an error that names the file; any other still stops the process.

- [ ] **PNC-1 (raster), VIM-1** `crates/imaginarium/src/codec/mod.rs:194`, `crates/lumos/src/io/raster.rs:34` — tags are read without limits, and an allocation the system refuses aborts the editor. Target: `TiffHeader::read` under the default limits. It takes the stated bytes and one stored tile row (`TileWidth · SamplesPerPixel · bits/8`) through `check_stated`, which holds them to `max_bytes` → `Oversized` and then asks the allocator for them with `Vec::try_reserve_exact`, giving the memory straight back → `Unallocatable`. PNG and JPEG pass through the same `check_stated`. Then
  `limits` starts from `Limits::default()` (the struct is non-exhaustive) with `decoding_buffer_size` the larger of the
  default and the stated bytes, `intermediate_buffer_size = file_len`. `raster::read` goes on passing `u64::MAX`, as lumos refuses no size. Test: `LoadCtx::default().preview` of a TIFF stating
  2³⁰ × 2³⁰ u8 mono → `Unallocatable { stated: 1 << 60 }`; a 1×1 BigTIFF whose Orientation states 2⁴⁰ values → `Tiff(LimitsExceeded)`;
  a 1×1 RGBA u8 file with TileWidth 2³⁰ under a cap of 2³⁰ → `Oversized { stated: 1 << 32, .. }`. (MOD-4)
- [ ] **IMC-2** `crates/imaginarium/src/codec/mod.rs:229` — a JPEG strip past the end of the file decodes to gray. Target:
  `TiffHeader::read` holds each `offset + byte count` of StripOffsets or TileOffsets (checked add) to `file_len`, whatever
  the compression → `TiffChunkRange`. Corruption inside a whole file stays the decoder's matter. Test: a JPEG-compressed
  TIFF with its strip last, cut by 1 byte → `TiffChunkRange { chunk: 0, end: n, file_len: n − 1 }`; whole, it loads.
  Raise the revisions of Load Image (1 → 2) and Load Astro Image by one, as wrong pixels may be cached. (PNC-1)
- [ ] **IMC-1** `crates/imaginarium/src/codec/mod.rs:229` — extra samples are dropped before the predictor is undone, and a
  right-edge tile's padding spills into the next row. Target: when SamplesPerPixel exceeds `channel_count`, refuse a file
  with a Predictor other than none, or tiled with a width that is no multiple of TileWidth → `TiffExtraSamples`. Test:
  RGB plus one unspecified sample: 3×1 u8 with predictor 2 → `{ stored: 4, read: 3 }`; 17×2 in 16×16 tiles → the same; 32×2
  tiled without predictor loads its RGB exactly; the plain-strip test stays. (PNC-1)
- [ ] **IMC-3** `crates/imaginarium/src/codec/mod.rs:136` — a small PNG can inflate a profile without bound. Target:
  `image_lib::Limits::default()`; the comment says what it bounds (chunks, the profile, one line) and that `check_stated` bounds
  the pixels. Test: none, as it would inflate half a GiB; the PNG tests stay.
- [ ] **IMC-7, IMC-8** `crates/imaginarium/src/codec/mod.rs:165,177`, `crates/imaginarium/Cargo.toml:33,39` — drop the two `32F` arms;
  `image` features `["jpeg", "png"]`, `tiff` features `["deflate", "jpeg", "lzw"]`. The lockfile loses `fax`.
- [ ] **DOX-11** `crates/imaginarium/Cargo.toml:42` — `wgpu = { workspace = true, optional = true, features = ["metal", "std", "vulkan", "wgsl"] }`
  between `tiff` and `zune-jpeg`; the table goes.
- [ ] **PNC-1 (FITS)** `crates/lumos/src/io/fits/decode/pixels/mod.rs:267, 546` — a tile-compressed image that states
  2^62 bytes in one table row aborts the editor, as `zeroed_plane` allocates infallibly. Target:
  `zeroed_plane(len) -> Result<Vec<f32>, FitsLoadError>` over `Vec::try_reserve_exact`, refusing with
  `FitsLoadError::Unallocatable { stated: u64 }`, lifted as its siblings are; the flag plane beside it takes the same
  route. Test: ZNAXIS1 = ZNAXIS2 = ZTILE1 = ZTILE2 = 2^30, f32, one row → `Unallocatable { stated: 1 << 62 }`;
  today it aborts.

## Batch 31: Alpha in the ops

Files: `crates/imaginarium/src/gpu`, `crates/imaginarium/src/ops/affine_warp`, `crates/imaginarium/src/ops/blend`, `crates/imaginarium/src/test_internals`.

- [ ] **IMO-3** `crates/imaginarium/src/test_internals/image_diff.rs:35` — a NaN difference vanishes. Target: equal samples or two NaNs
  are 0, a NaN difference is `f64::INFINITY`. Test on 1×1 MONO_F32: `[NaN]`/`[0.5]` → ∞, `[NaN]`/`[NaN]` → 0, `[0.75]`/`[0.5]` → 0.25.
- [ ] **IMO-5** `crates/imaginarium/src/ops/affine_warp/gpu/tests.rs:56` — make the output
  `GpuImage::from_image(create_test_image(format, out, 100))`, so an uncleared one fails the u8 and u16 formats.
- [ ] **IMO-1** `crates/imaginarium/src/ops/affine_warp/cpu/packed_source.rs:76`, `cpu/gather_bilinear.rs` (`Taps`, the three `mixed`),
  `shader.wgsl` (`sample_bilinear`) — color is mixed without its alpha. Target, for four channels, bilinear, alike in all three:
  `share(a, b, t, m) = b·t/m` when `a ≠ b`, `a ≥ 0`, `b ≥ 0` and `m > 0`, else `t`.
  `at = mix(a00, a10, fx)`, `ab = mix(a01, a11, fx)`, `a = mix(at, ab, fy)`;
  color `= mix(mix(c00, c10, share(a00, a10, fx, at)), mix(c01, c11, share(a01, a11, fx, ab)), share(at, ab, fy, a))`; alpha `= a`.
  In the kernel, `Taps::over_alpha(self, alpha: [F32; 4]) -> AlphaTaps { fx_top, fx_bottom, fy, .. }`, and the color channels call
  `AlphaTaps::mix`; the shader does it when `channel_count == 4`. Tests: RGBA_U8 2×1 `[255,0,0,255, 0,0,0,0]` moved by (0.5, 0) →
  `[255,0,0,128]` twice (today `[128,0,0,128]`); `test_rgba_alpha_is_interpolated` expects `[0,0,0,0, 1,1,1,0.5]`; an opaque RGBA image's
  interior equals the RGB one bit for bit; every tier equals the scalar reference with alphas 0, −1, NaN and ∞ among the taps.
  Transform revision 1 → 2, `func_outputs.ron` redone; the rustdoc of `apply_cpu` and `crates/imaginarium/AGENTS.md` state the rule.
  *Replayed*: 200,000 random footprints lie within 4e-5 of 255 of the exact premultiplied mix. (IMO-3, IMO-5)
- [ ] **IMO-2** `crates/imaginarium/src/ops/blend/cpu/blend_row.rs:173`, `crates/imaginarium/src/ops/blend/cpu/mod.rs` (`blend_pixel`), `blend.wgsl` — a clear Source pixel replaces the
  destination. Target, for RGBA: `αs = src.a·alpha`, `αo = αs + αb(1−αs)`, `k = αs/αo` (0 unless `αo > 0`), `B' = (1−αb)·cs + αb·B(cs, cb)`,
  color `hold(B'·k + cb·(1−k))`, alpha `αo` unheld; where `αb == 1`, `B' = B`, `k = αs`, `αo = 1`, so opaque pairs keep their bits. The
  shader dispatches one invocation a pixel for RGBA: a u16 or f32 pixel spans words, and its alpha word must not be
  overwritten by a neighbor first; other formats keep the word path. Tests: `[0,0,0,0]` over `[255;4]`, Normal, 1 → `[255;4]`; f32
  Multiply of `[1,1,1,0.5]` over `[0,0,0,0.5]` → alpha 0.75, color ⅓ (*replayed*); an opaque sweep equals today's output. Blend gets
  `.revision(1)`. The Source text says that its clear parts leave the Destination.
- [ ] **IMO-6** `crates/imaginarium/src/ops/affine_warp/cpu/tests.rs:212`, `ops/preview/cpu/tests.rs:187` — bilinear `[0,100]` scaled by 2 into
  4×1 is `[0,19,56,56]`. Delete `test_all_formats_to_rgba8`; add 2×1 → 1×1 rows: RGB_U8 `[10,20,30,30,40,50]` → `[20,30,40,255]`,
  RGB_U16 `[0,257,514,514,771,1028]` → `[1,2,3,255]`.
- [ ] **IMO-7** `crates/imaginarium/src/gpu/mod.rs:20-46,80` — `Kernels` fields `pub(crate)`; `GpuOp`, `slot`, `Gpu::kernel` and the three
  `pipeline.rs` go; each op's `gpu/mod.rs` calls `gpu.kernels.<op>.get_or_init(|| ComputeKernel::new(…))`.
- [ ] **IMO-8** `crates/imaginarium/src/ops/blend/mod.rs:68,74`, `ops/contrast_brightness/mod.rs:44,50` — delete the four setters; `examples/pipeline.rs`
  uses `new`. The `Copy` ops (`Blend`, `ContrastBrightness`, `Preview`) take `self` in every method.
- [ ] **IMO-4** `crates/imaginarium/src/gpu/gpu_image.rs:24`, `crates/imaginarium/src/gpu/mod.rs:88` — a `# Panics` line on `Gpu` and `GpuImage`: a lost device or
  exhausted GPU memory panics inside wgpu. No code.

## Batch 32: [move] The blocking runner

Files: `crates/lens/src/astro/nodes`.

- [ ] **DUP-4** `[move]` `crates/lens/src/astro/nodes/runtime.rs:31,60` — `run_blocking_op`, `run_cancellable` to `crates/lens/src/blocking.rs`; Load and
  Save Image call it.

## Batch 33: What a node refuses

Files: `crates/lens/src`, `crates/scenarium/src/decl/func`, `crates/scenarium/src/exec/executor`.

- [ ] **LNI-3** `crates/scenarium/src/decl/func/error.rs:58`, `crates/lens/src/config_node.rs:101`, `image/nodes/processing.rs:155`, `astro/nodes/runtime.rs:27`,
  `astro/nodes/stacking.rs:86,93`, `fs_watch/mod.rs:38,44` — messages show Rust forms. Target: `RefusedValue`; float callers pass the f64
  they read. Blend passes both sizes: "an image with the source's size and format", got `3x2 RGB u8, not 2x2 RGB u8`.
  `take_planes(idx, value)` serves both astro sites and gives the image's `desc()`. `FieldInputs::build` finds the `IntrospectError`'s field
  among its ports and returns `InvalidInput` at `first_idx + position`, `expected` by target kind ("a whole number of at least 0" for
  `usize`, "a finite number a 32-bit float holds" for `f32`). Watch errors print `'{}'` of `path.display()`. Tests: −1 wired into Tile
  Size → `input 0 must be a whole number of at least 0, got -1` through `FuncInvoker` (replaces `astro/nodes/tests.rs:448`), and
  `"Tile Size" must be …` in a run; 1e300 still reads `1e300`.
- [ ] **LNI-2, VIM-2, LNI-7** `crates/lens/src/image/nodes/processing.rs:39`, `random/mod.rs:9` — non-finite scalars pass, and Random reaches Max.
  Target: `finite_f32` and `finite_f64`, also for Transform's five scalars. Random: equal bounds return the bound; else
  `min·(1−u) + max·u`, held to `[min, max.next_down()]`, or `[max.next_up(), min]` when min > max. Brightness / Contrast gets
  `.revision(1)`, as NaN images may be cached. Tests: contrast NaN, ∞, 1e39 → `InvalidInput { idx: 2 }`, brightness → `idx: 1`; Min = ∞ →
  `idx: 0`; `scale_random(1−2⁻⁵³, 1, 2) == 2f64.next_down()`; `scale_random(0.5, −1e308, 1e308) == 0`; 3, 7 and 5 stay (*replayed*). (LNI-3)
- [ ] **LNI-6** `crates/lens/src/image/nodes/processing.rs:229` — after the finite check the fault is the scale with the larger
  `|s|.max(1/|s|)`, the first on a tie; replaces the `== 0.0` step and `unwrap_or(1)`. Test: `([1.0, 1e-39, 0,0,0], 2)` in the table. (LNI-2)
- [ ] **LNI-5** `crates/scenarium/src/exec/executor/exec_frame.rs:462` — an empty path blames an extension. Target: a `required` input of
  `DataType::File` holding a single path of `PathForm::Unset` is `RunError::UnsetPath`; `Dir` and lists stay out. Test: a fresh Load
  Image fails with `"Path" names no file yet`; Watch Directory still receives `""`.
- [ ] **LNI-8** `crates/lens/src/image/nodes/io.rs:108` — read the format first; check Quality for JPEG alone, as `InvalidInput { idx: 3 }`, "a JPEG
  quality from 1 to 100". Test: quality 0 saves a PNG and is refused for a `.jpg`. (LNI-3)
- [ ] **LNI-4** `crates/lens/src/func_outputs.rs:95` — one case a func. Target: `Fixture::inputs` returns `Vec<Vec<DynamicValue>>`, all folded
  into the func's digest: for in-memory image funcs the base case, one per variant of each enum input, and an RGBA base with
  mixed alphas; for Load Image a file per `RasterFormat::ALL`. Stacking funcs keep one. Redo `func_outputs.ron` once, after IMO-1, IMO-2.

## Batch 34: Rows, not images

Files: `crates/darkroom/src/gui/pane`, `crates/darkroom/src/gui/state`, `crates/imaginarium/src/color`, `crates/imaginarium/src/interleaved`, `crates/imaginarium/src/planar/planar_image`, `crates/lens/src/image`.

- [ ] **RUN-6** `crates/lens/src/image/mod.rs:148` — an Auto preview clones every plane. Target: `fit_channels` and
  `mapped_planes_to_rgba8` as under *Calls*. Each output row maps its source rows into the worker's scratch and adds them in today's
  order, so the bytes do not move. `apply_per_channel_image` fits through the same `fit_channels`. Test:
  `an_auto_preview_is_lumos_stretch_of_the_image` stays, with an RGB case and one with `NO_DATA` flags.
- [ ] **RUN-9** `crates/lens/src/image/nodes/processing.rs:99`, `io.rs:114` — `PlanarImage::convert_to` and `Image::converted`. Test: for each
  `ColorFormat`, `planes.convert_to(f)` equals `InterleavedImage::from(&planes).convert_to(f)` byte for byte.
- [ ] **IMC-4, PAN-3** `crates/imaginarium/src/color/pixel_sample.rs:45,49`, `crates/darkroom/src/gui/pane/image_viewer/mod.rs:590` — `Probe` writes
  integers as they are and floats at `float_decimals`; `Display for PixelSample` and `F32_PLACES` go. Test: f32 mono 4e-6 at (2, 3) →
  `x 2 y 3 · 0.000004`; 0.5 → `0.500`; NaN → `NaN`; the u8 case stays.
- [ ] **IMC-5** `crates/imaginarium/src/planar/planar_image/mod.rs:167,192` — hand out `PlaneMut`; `attach_rows`
  (`crates/lumos/src/combine/measured_set/output_planes.rs:140`) takes it for its f32 planes. No test: the type refuses the call.
- [ ] **IMC-6** `crates/imaginarium/src/interleaved/image_pixels.rs:119-146` — one builder over `Vec<T: Pod>`: the length asserted, then
  `try_cast_vec` with `pod_collect_to_vec` as the fallback, and docs that say so. Test: `[1,2,3]` with capacity 4 as 1×1 RGB_U8 → bytes `[1,2,3]`.
- [ ] **FRM-3** `crates/darkroom/src/gui/state/preview_store/mod.rs:576`, `job_queue.rs:60`, `core/worker_outbox/mod.rs:75` — the frame frees the images previews replace. Target: `Queue::retired`, `Jobs::retire`, `StoredContent::into_source`, `Work::into_source`. `land_card` retires the source it replaces and that of a card it refuses; `remove`, `clear` and `reconcile` retire what they take out (`HashMap::extract_if`); `Jobs::send` and `retain` move the source of a dropped job to `retired`. `Inbox::next` as under Calls. `WorkerOutbox` is SHR-2's. Test: a value whose `Drop` records `thread::current().name()`: land a second card over it, settle: `preview`; the same through `remove` and through a replaced waiting job. Its run: dropping a touched 288 MB buffer takes 13 to 18 ms on a Windows desktop, 7 to 14 ms on a Linux laptop, and nothing measurable on macOS, so it lands whole.
- [ ] **RUN-5** `crates/lens/src/image/mod.rs:61, :104` — each op of a chain copies its input on one thread. Target: `par::copy_from_slice` in 256 KiB pieces, `InterleavedImage::par_clone`, `PlanarImage::par_clone`; `take_interleaved` and `to_planar` match the `Cow`: borrowed → `par_clone`, owned → as is. The comment at `crates/lens/src/image/nodes/processing.rs:299` becomes "copied first when its node keeps it, as the default mode does". Test: `par_clone` equals `clone` byte for byte in all nine formats, mono and RGB planes, NaN bits kept, 1 × 1 and one piece + 1 byte included; `adjust_image_runs_in_place_only_for_unique_cpu_inputs` stays. Its run: a serial copy of 288 MB takes about 82 ms on a Windows desktop and 70 to 130 ms on a Linux laptop, a parallel one 28 and 33 ms; on macOS both take 9 to 18 ms. Under half on two systems and no loss on the third, so it lands. Keep the bench cases `integration/copy/cpu/{clone,par_clone}/<format>` in `crates/imaginarium/src/bench/`.
- [ ] **RUN-8** `crates/lens/src/image/codec/mod.rs:25` — a planar image crosses to disk in 16 KiB calls. Target: `PLANE_CHUNK` 256 KiB, its doc cites coreutils. Test: a counting `Write` under the encode of a 1024 × 1024 mono plane (4 MiB) sees 16 plane writes (today 256).

## Batch 35: [move] The scale rule's home

Files: `crates/lumos/src/io/fits`.

- [ ] **J-1** `[move]` `crates/lumos/src/io/fits/decode/plan.rs:22-30, 352-420`, `fits_load_config.rs:45-62` — `SampleScale`, `MaximumRule`, `declared_full_scale`, both constants and `FitsFloatScale` go to `io/sample_scale.rs`, the enum as `FloatScale`; the field moves to `DecodeConfig`; the scale cases of `FitsRefusal` become `ScaleRefusal`, lifted to `LoadError::Scale`. Behavior unchanged. Callers: `crates/lumos/src/lib.rs`, `image_ops/stretch/mod.rs`, `pipeline/tests/mod.rs:842`, `io/tests/synthetic.rs`, `fits/cfa/tests.rs:687`, `fits/decode/tests.rs`, `crates/lumos/tests/public_api.rs:39`, `crates/lumos/tests/memory_budget/session.rs:108`, `crates/lens/src/func_outputs.rs:207`, `full_scale.rs`, `sensor.rs`, `crates/lens/src/astro/nodes/io.rs`. Test: `each_field_moves_the_digest` gains `float_scale`.

## Batch 36: One scale rule

Files: `crates/lens/src/astro/config`, `crates/lumos/src/internals/characterization`, `crates/lumos/src/io`.

- [ ] **FIT-1, SCI-1, VFI-3** `plan.rs:256-259, 383-401` — a `DATAMAX` above 10 divides normalized samples unchecked, and the check leaves out the pedestal. Target: that arm takes `MaximumRule::DataMax`; `check_maximum` compares `maximum × divisor + pedestal`; the message names `DATAMAX` and says to set Full Scale to 1. Test: f32 [0.25, 0.75] with `DATAMAX` 65535 → `DataMax { data_max: 65535 }`; [500, 65535] loads; `FullScale(65535)` with `PEDESTAL` 100 over [101, 105] loads as 1/65535 and 5/65535. `loader/tests.rs:510` builds `other_span` from 0..1 beside `DATAMAX` 65535: give it samples 0..65535. (J-1)
- [ ] **FIT-4, SCI-2** `plan.rs:404-406` — `SATURATE` in ADU beside normalized samples flags nothing. Target: `decoded` divides a level above 10 by `level_unit` before it takes the pedestal off. Test: f32 [0.5, 0.99], `SATURATE` 60000, unit 65535 → level 0.91554, flags [false, true]; [0.25, 1.0], `SATURATE` 65535, `Auto` → [false, true]; `a_stated_pedestal_is_taken_off` (0.02, `PEDESTAL` 100, `SATURATE` 1100): flagged with no unit (1000/65535 = 0.01526 against 0.01847), not with 16383 (0.06104 against 0.01390). (J-1)
- [ ] **VFI-1, LNA-6** `crates/lens/src/astro/config/full_scale.rs:15-43` — Full Scale 1 makes a master subtract nothing, and the help hides that it beats `DATAMAX`. Target: `From` maps 1 to `Normalized { unit: None }`; `of` refuses a value above 1 and up to 10; `FloatScale::FullScale` refuses ≤ 10. Help: "What the samples of floating-point files reach: 65535 for 16-bit data, 1 for samples of 0 to 1. It is taken over the file's own DATAMAX. Unset takes them as normalized unless DATAMAX says otherwise, and refuses those that are not." Test: 1 → `Normalized { unit: None }`, 65535 → `FullScale(65535)`, 0.5, 4 and 10 refused. (J-1)
- [ ] **LIO-1** `crates/lumos/src/io/raster.rs:65-107, 126-151` — a float TIFF in ADU loads as normalized and Full Scale does nothing. Target: both call `FloatScale::resolve(FloatHeader::default())` and `check_maximum`, divide where the divisor is not 1 and state the domain; `preview` refuses such a file too, as it goes through the same two calls. Test: mono f32 TIFF [500, 65535]: `Auto` → `Undeclared { maximum: 65535 }`; `FullScale(65535)` → [500/65535, 1.0], domain `{65535, Declared}`; [0.25, 1.0] loads as today. (J-1, VFI-1)
- [ ] **VFI-2** `decode/pixels/mod.rs:105-111` — a normalized master beside integer lights is refused under Full Scale. Target: where `FullScale(s)` meets samples within 10, the planes are read again under `Normalized { unit: Some(s) }`, so either reading rounds once; `raster` does the same from its decoded samples; `DividedTwice` goes, and the `DataMax` message then says to set Full Scale (65535 for 16-bit data). Test: in `a_normalized_master_relates_to_a_light_by_its_stated_unit`, `FullScale(65535)` over 2048/65535 gives [100, 1000, 10000, 0] in place of the refusal. (FIT-1, LIO-1)
- [ ] **VFI-4** `crates/lumos/src/internals/characterization/mod.rs:106-155` — a changed scale rule leaves kept caches valid. Target: `decode_snapshot` gains a float FITS with `PEDESTAL` 100 and `SATURATE` 60000 over normalized samples, its planes and flags in `fits_linear.ron`, so `DECODE_VERSION` moves. Lands with FIT-4 and LIO-1.
- [ ] **TSL-16** `crates/lumos/src/io/fits/decode/plan.rs:469`, `crates/lumos/src/io/fits/error.rs:101, 340` — `SampleCountOverflow` cannot occur. Delete it; build the desc directly.
- [ ] **TSL-6** `crates/lumos/src/io/fits/decode/tests.rs:128` and its selection tests — on three HDUs: `Idx(3)` → `HduOutOfRange { idx: 3, hdus: 3 }`; `Idx(0)`, empty →
  `NotAnImage { hdu: 0 }`; `Name { SCI, Some(3) }` → `NoMatchingHdu`; an empty primary alone → `NoImageHdu`; `BSCALE` 0 → `UnusableBscale`; 1e305 on
  I16 → `BscaleOverflow` (1e305·65535 > 1.8e308); shapes `[4]` → `AxisCount { 1 }`, `[2, 2, 1, 1]` → `{ 4 }`; a cube of 3 through `load_cfa` →
  `CfaPlanes { 3 }`. In `crates/lumos/src/io/fits/cfa/tests.rs:319`: without `LUMFOR` → `ClaimsNoImage { hdu: 1 }`; a `BINTABLE` of one `3B` column →
  `ExtensionNotImage`; the extension twice → `DuplicateClaim { image: "PRIMARY" }`. (After J-1.)

## Batch 37: Row order, planes and Load Astro Image

Files: `crates/lens/src/astro/nodes`, `crates/lumos/src/calibration`, `crates/lumos/src/frame`, `crates/lumos/src/io`, `crates/lumos/src/stack_product`.

- [ ] **SCI-4** `crates/lumos/src/calibration/sensor.rs:20-105`, `io/fits/metadata/mod.rs:365-441` — a master stored upside down against the light is subtracted with no word. Target: `row_order` as in Data structures, where a file with no card states no order and is compared with nothing; a frame of no source order is written with no card. `stated_cfa.rs` goes on reading the pattern of a file with no card as `TOP-DOWN`: a phase needs an order, and there it is the file's own pattern that is placed. Test: mono light `TOP-DOWN`, dark `BOTTOM-UP`, equal size → `RowOrderMismatch { component: Dark, .. }` from `calibrate` and from `assemble`; a dark that states none is admitted, and its written file holds no `ROWORDER`. Update `crates/lumos/AGENTS.md`, "`ROWORDER` states the rows as stored".
- [ ] **FIT-3** `decode/selected_fits.rs:143-147` — a lumos frame that fpack compressed keeps its record, or is refused for its extensions. Target: read the record only where `image.tiles().is_none()`; the flags and the gain go with it, and `own` refuses such a file as `Rewritten`. Test: a lumos RGGB frame with flags, rewritten as a tile-compressed HDU with `CHECKSUM` and `DATASUM`: loads with no flags and no quantization σ of the record.
- [ ] **FIT-2** `decode/plan.rs:104-123, 332-347`, `decode/pixels/mod.rs:273-315`, `decode/extension_chunks.rs`, `decode/selected_fits.rs:350-377` — a checksummed RGB cube has two thirds of its bytes read twice. Target: `chunk_regions` takes the tile depth (1 for a plain image, `tiles[2]` for a compressed one) and yields plane ranges in order, rows within each; `rows_per_chunk` counts the planes of one region; readers take the plane from `ranges[2]`. Test: a counting `Read + Seek` over a checksummed 3-plane f32 cube of several chunks reads each data byte once. In the plan test (`tests.rs:190-222`) three regions of one plane, words 80 000: peak 211 700; beside 81 700, 91 700, 481 700, 481 700, with the stubbed 1 700. The one-tile cube keeps 184 + 180.
- [ ] **SCI-5** `io/fits/metadata/mod.rs:413-417` — an RGB image loses its white balance through its own file. Target: the four `LUMWB*` sets move to `write_image`. Test: RGB with [2.0, 1.0, 1.5, 1.0] reads back equal.
- [ ] **LNA-1** `crates/lens/src/astro/nodes/io.rs:51-77`, `fits_file.rs:93-98`, `crates/lumos/src/io/fits/error.rs:539-543` — a color frame of no `BAYERPAT` opens as gray, and `BAYERPAT = 'TRUE'` is refused with advice the node cannot take. Target: input 3 Sensor; the node calls `SensorChoice::decode`; `preview` runs `refuse_mosaic` where the origin is `Inferred`; `selected_fits.rs:165` passes `UndeclaredCfa::Mono` for a lumos linear image, which keeps it out of the check; "(FitsLoadConfig::undeclared_cfa)" goes. Test: `'TRUE'` with Sensor GRBG → 3 channels; a clear RGGB pattern with no `BAYERPAT` is refused by all three nodes, and opens with Sensor Mono as 1 channel. (VFI-1)
- [ ] **J-2** `crates/lens/src/astro/nodes/io.rs:71`, `crates/lens/src/astro/nodes/calibration/mod.rs:157`, `stacking.rs:398` — results change: raise the revisions of Load Astro Image, Build Masters and Stack Lights; write `crates/lens/snapshots/func_outputs.ron` anew. The batch before raises them for its own part.
- [ ] **LIO-3** `crates/lumos/src/io/error.rs:62-82` — a missing FITS or TIFF is reported as one that does not decode. Target: lift `FitsLoadError::Io`, `FitsLoadError::Fits(FitsError::Io)` and `RasterLoadError::Io` to `LoadError::Io`. Test: absent `.fits`, `.tiff` and `.dng` are each `LoadError::Io` of `NotFound`.
- [ ] **LIO-4, LIO-6** `crates/lumos/src/stack_product/mod.rs:171-245` — a filled pixel keeps the `SATURATED` of the value it replaced, and a `Coverage::Full` branch has no caller. Target: the fill becomes a private fn of `drizzle/gated_product.rs` without that branch; `RESAMPLE_CARRIED` flags go, untallied, where every channel is filled. Test: 3 channels, both pixels `SATURATED`, pixel 0 filled in one channel, pixel 1 in all → bytes [3, 1], saturated count 1.
- [ ] **LIO-5** `crates/lumos/src/frame/capture_condition.rs:98-141` — equal exposures share a value none states. Target: `check_agreement` returns the range; `shared` is `low + Σ(value − low) / count`. Test: 0.1 s × 3 → 0.1; −9.9 °C × 10 → −9.9; 300, 301, 302.5 → 301.1666666666667.
- [ ] **LIO-2** `crates/lumos/src/frame/frame_stats/mod.rs:119-122, 178-200` — only if the run confirms it. Target: a planar channel counts in row bands on `par`, one 65 536-bin histogram a band, summed before the rank; a mosaic's colors stay as they are, since they already run in a parallel loop and loops do not nest; `heap_bytes` counts the band histograms. Test: the band median equals `median_mut` bit for bit.

## Batch 38: Gains and admission

Files: `crates/imaginarium/src/gpu`, `crates/lumos/src/combine/normalization`, `crates/lumos/src/combine/stored_set`, `crates/lumos/src/frame_store`, `crates/lumos/src/ingest`, `crates/lumos/src/pipeline`.

- [ ] **CMB-3** `crates/lumos/src/ingest/set_facts.rs:19-120` — admission passes a set whose reference another frame does not convert to, and the combine panics. Target: the four witnesses above; `domain_maps` keeps its `expect`, now true by construction. Test: 1.0 declared, 1.0 assumed, 65535 declared, all pedestals `Unknown`: `SampleDomainMismatch` in each of the six orders; without the assumed frame, admitted.
- [ ] **CMB-1 + CMB-2** `crates/lumos/src/combine/normalization/pair_fit.rs:89-115, 180-186, 247-279`, `star_gain.rs` — a slot without a gain takes 1 beside measured ones, and that 1 ignores the scales. Target: `PairFit::gains` as above, run before the slot loop for `Fitted::Global`; `estimate` takes the gain it is given. `lever_gain` returns `relative_error = MEDIAN_ERROR · σ(ratios) / (√n · median)`. Fallback `frame.admitted.facts.domain.conversion_to(reference…).gain`, 1 where either states none, source still `Assumed`. Update the docs of `GainSource::Assumed` and `CombineReport::assumed_gain_frames`, and AGENTS.md ("the gain their domains state, 1 where one states none, where fewer than sixteen are"). Raise Stack Lights' revision (`crates/lens/src/astro/nodes/stacking.rs:398`) and regenerate `crates/lens/snapshots/func_outputs.ron`. Test, in `normalization/tests.rs` beside `frames_related_exactly_normalize_exactly`: RGB 100 × 1, 16 bright pixels in red, 15 in green and blue, the second frame half the signal over a sky 3 higher → gains (2, 2, 2), offsets −2·3 = −6, `Pixels` (today (2, 1, 1), (−6, −2.75, −2.75), `Assumed`). Two flat 16 × 1 mono frames, 0.5 declared at 65535 and 2.0 at 16383.75 → (1, 0) and (0.25, 0.5 − 0.25·2 = 0) (today (1, −1.5)). (After CMB-3, which makes the conversion always exist.)
- [ ] **VCO-1** `crates/lumos/src/pipeline/align_stack_run.rs` (end of `detect`), `crates/lumos/src/pipeline/frame_registrar.rs:160` — a mismatched set is refused after the whole warp. Target: `SetFacts::check_set` over the detected lights before `detect` returns; `SetFacts::check_pair` with the reference first thing in `park`, which covers the one-pass route. The check in `StoredSet` stays, as other entries reach it. Test: three registrable lights, no unit, `Jy/beam`, `count/s`: the error names frames 2 and 1 and no `Registering` progress was reported. (With CMB-3.)
- [ ] **TSL-10** three refusals. `crates/lumos/src/frame_store/disk_root.rs:31`: `on_disk(path, Some("tmpfs"))` → `MemoryBackedDir`, `None` → `Ok`.
  `crates/lumos/src/combine/stored_set/tests.rs:74`: a mono frame of 8 px against RGB 4×2 → `StoredFrameChannels { idx: 0, expected: 3, actual: 1 }`.
  `crates/imaginarium/src/gpu/gpu_image.rs:49`: RGBA_F32 16385×16384 is 4 295 229 440 B, past any `max_buffer_byte_len` (≤ 4 294 967 295) →
  `BufferTooLarge`, nothing allocated.

## Batch 39: Calibration

Files: `crates/lens/src/astro/nodes/calibration`, `crates/lumos/src/calibration`, `crates/lumos/src/internals/characterization`.

- [ ] **CAL-1** `crates/lumos/src/calibration/master_build/mod.rs:67-83`, `crates/lumos/src/calibration/calibration_masters/mod.rs:263-300`, `crates/lumos/src/calibration/subtraction/mod.rs:155-181` — a flat-dark of another setting than the bias is refused. Target: `without_own_bias` and `flat_subtractors` in both places; a flat-dark still holding its bias then meets `DarkMatch`, which refuses another exposure. Test, through `build` and `from_images`: 2 × 1 mono, bias 1/32 at ISO 800, flat-dark 3/64 at ISO 100 and 1 s, flat `0.5·v + 3/64` at ISO 100 and 1 s with `v = [0.75, 1]` → divisor [6/7, 8/7] (replayed); at one ISO for all, the same divisor.
- [ ] **CAL-1 (dark)** `crates/lumos/src/calibration/calibration_masters/mod.rs:304-325`, `crates/lens/src/astro/nodes/calibration/mod.rs:146-153` — a dark of another setting than the bias is refused. Target: the dark goes through `without_own_bias` too; where it still holds its bias, the bias leaves the set before `Additive::of`, which then gives `DarkWithBias`. `UnseparatedDark` stays, for a bundle file that holds both. `CalibrationMasters::dark_holds_bias` is public; Build Masters warns where it was given bias frames and dark frames and that is true: "The darks were taken at another gain, ISO, offset or binning than the bias, so they keep their bias: they match lights of their own exposure alone, and hot pixels are found with the bias pattern in." The docs of `from_images` ("the dark and the flat-dark lose their bias") and of `Additive` say so. Test: 2 × 1 mono, bias 1/32 at ISO 100, dark 3/64 at ISO 800 and 1 s: `bias()` is `None` and `dark_holds_bias()` true; a light of 0.5 + 3/64 at ISO 800 and 1 s calibrates to 0.5 with `DarkOutcome::AsIs`; one of 2 s is refused for its exposure; with the dark at ISO 100 the bias stays and the dark is 1/64. The node warns once for the first set and never with no bias frames. (After CAL-1.)
- [ ] **CAL-4** `crates/lumos/src/calibration/error.rs:64, 99`, `crates/lumos/src/calibration/subtraction/mod.rs:78, 95`, `crates/lumos/src/calibration/subtractor.rs:41`, `crates/lumos/src/calibration/master_subtraction/mod.rs` — name the target with `SubtractionTarget`. Test: a bias whose sample domain does not convert to the flat-dark's reads "… the flat-dark master"; the existing matches gain the field. (With CAL-1.)
- [ ] **CAL-3** `crates/lumos/src/internals/characterization/mod.rs:226-294` — `master_snapshot` adds three flat-darks at 1 s, states 2 s on the flats, and stacks a second flat through the bias and the bias-less flat-dark. Regenerate `crates/lumos/snapshots/master.ron`: every kept master is stacked again once. (After CAL-1.)
- [ ] **CAL-2** `crates/lumos/src/calibration/bundle/mod.rs:367-382` — keep a size only where `frame_desc::checked(size, ChannelLayout::Mono)` passes, else the extent error `None` already leads to. Test: `LUMWID = 2^62`, `LUMHEI = 1` gives that error, no panic.
- [ ] **DOX-4** `crates/lumos/src/calibration/dark_scale.rs:18-21` — say what 20 does: it keeps the σ of the 3σ clip, read from the MAD, within about a quarter (1.17/√20 = 0.26); the precision the gate reads is the sandwich error.
- [ ] **TSL-7** `crates/lumos/src/calibration/bundle/tests.rs` — rows for the refusals no test provokes: HDU 4 named `MASTER_FLAT_DARK` → `FlatDark`; HDU 0 without the
  version → `MissingVersion`; HDU 4 without `EXTNAME` → `MissingExtname { hdu: 4 }`, with `BITPIX` 32 → `MasterEncoding { Bias }`; HDU 5 of another
  version → `DefectTable(Format)`, without `LUMWID` → `(Extent)`, `TTYPE1` renamed → `(Col { "KIND" })`, `TFORM3` "2E" or `TFORM4` "0E" → `(ColLen)`.
- [ ] **TSL-14c** `crates/lumos/src/calibration/calibration_masters/tests/synthetic.rs:117` — the noise is √(mean(s)/50 000 + (3/50 000)²) of the `signal`, about 0.00147,
  within 4 % (5 sampling errors of 0.78 % over 9 216 px), for 0.0012..0.005.

## Batch 40: What the astro nodes say

Files: `crates/lens/src/astro/nodes`, `crates/lumos/src/combine/stack_config`, `crates/lumos/src/pipeline`.

- [ ] **PNC-13, LNA-2** `crates/lens/src/astro/nodes/stacking.rs:363`, `crates/lens/src/astro/nodes/calibration/mod.rs`,
  `crates/lumos/src/combine/stack_config/small_n.rs:36` — a stack too short for its rejection, gains that were
  assumed, and input the drizzle left out reach the log or nothing. Target: `SmallN::falls_back` public; in lens
  `fn fallback_warning(what: &str, combine: &Combine, count: usize) -> Option<String>`, used by Stack Lights with
  `result.stacked_count()` and by Build Masters for each role with `role.stack_config().combine` and its file count;
  `combine_notes(&CombineReport, light_count) -> Vec<Note>` and `drizzle_warning(&DrizzleReport) -> Option<String>`,
  each destructuring its report in full, so a new field has to be judged. Lines: warn "Too few {what} to reject
  outliers: the stack is their median, or their mean where two or fewer reached."; warn "{n} of {count} lights taken
  at the gain their files state, 1 where they state none, as neither stars nor bright pixels measured theirs."; warn
  "{n} of {count} lights scaled by their bright pixels, which the seeing moves, as too few stars matched."; warn "{n}
  pixels of the lights left out of the drizzled image, as their distortion could not be inverted.". Only the whole
  stack warns, not a mosaic's thin edges. The help of `CombineKnobs::method` (`config/stacking.rs:257`) adds "Below 5
  lights Sigma Clipped takes the median, below 4 Winsorized does.". Test: 3 lights under Sigma Clipped give one
  fallback warning, 5 none; 3 darks warn under "darks" whether stacked or taken from the cache; `assumed_gain_frames:
  2` of 10 gives exactly one line, with "2 of 10 lights"; a zero report none; the exact log of
  `a_run_calibrates_with_the_masters_wired_to_it` gains the fallback line. (After CMB-1, which changes the assumed
  gain.)
- [ ] **LNA-5a** `crates/lens/src/astro/nodes/stacking.rs:146,164,257` — lights of two nights share a name. Target:
  `LightNames`, read by `summary` and `dropped_warning`; delete `file_name`. Test: `a/IMG_1.fits`, `b/IMG_1.fits`,
  `b/IMG_2.fits` read `a/IMG_1.fits`, `b/IMG_1.fits`, `IMG_2.fits`; `a/lights/IMG_1.fits` and `b/lights/IMG_1.fits` read in
  full; one path twice reads `IMG_1.fits` twice.
- [ ] **LNA-5b** `crates/lumos/src/pipeline/error.rs` — a failure names a light by a 0-based idx. Target:
  `AlignStackError::Light`, `with_paths` and `light_idxs` as in Data structures, for `Reference`, `Admission` and
  `Stack`; called in `align_stack_paths` and `calibrate_align_stack_paths` (`pipeline/align_stack_config.rs`). Test:
  the path run of `pipeline/tests/mod.rs:698` expects `Light { path: paths[2], against: None, .. }` over the mismatch
  it now matches; `with_paths` on a `RowOrderMismatch` of idx 1 and reference 0 gives both paths; `Cancelled` and
  `ReferenceOutOfRange` come back as they are.
- [ ] **VOP-2** `crates/lens/src/astro/nodes/stacking.rs` — nothing shows whether Sigma is too strict. Target: one info line of `rejected_low` and
  `rejected_high` over the samples combined, lights stacked × pixels × channels, to two decimals and `<0.01 %` for
  one above 0 that prints as 0.00; none when both are 0. Test: 31 and 52 of 10 000 give "0.31 %" and "0.52 %".
  (After PNC-13, LNA-2.)
- [ ] **TSD-6** `crates/lens/src/astro/nodes/stacking.rs:312` — most inputs reach the run unread by any test. Target: `StackRequest::of`. Test: the defaults
  give the default request; then each input alone at another value changes its field and nothing else.

## Batch 41: The chunk reader, the stores and the trim

Files: `crates/lumos/src/combine`, `crates/lumos/src/frame_store`, `crates/lumos/src/ingest`, `crates/lumos/src/math/statistics`.

- [ ] **RUN-2** `crates/lumos/src/combine/frame_read/frame_chunk.rs:128-190`, `crates/lumos/src/combine/stored_set/mod.rs:348-370` — `fill` takes `&CancelToken` and returns `Result<(), Cancelled>`; `fill_frames` copies in runs of `CancelToken::POLL_CHUNK` and polls before each. `process_chunks` returns on it, for the first fill too; `Combiner::reduce`'s check discards the output as today. Test: two frames of six pixels, a token already set → `Err(Cancelled)` and every sample still 0.0; an unset one → the samples exactly.
- [ ] **CMB-4** `crates/lumos/src/combine/sample_lanes.rs:26-27` — doc: "unspecified where a frame gives the pixel no sample, to be read under the mask of `values`".
- [ ] **STO-2** `crates/lumos/src/combine/stored_set/loader/mod.rs:71-77`, `crates/lumos/src/ingest/file_set.rs:140-146` — both call `StoredLayout::unwarped_write_bytes`: `decoded_byte_len(desc)` plus 4 B for each of `StratifiedSamples::new(size, mosaic, slot).len()`; `kept_write_bytes` still adds `gain_bytes`. Test at `file_set.rs:611-614`: one 4 × 2 RGB frame charges 104 + 96 = 200 B, not 104; the files it leaves, less its commit, sum to 192 B.
- [ ] **STO-3** `crates/lumos/src/frame_store/decode_cache/frame_spill/mod.rs:59-76` — the stem hashes the path, `key.decoder` and `key.options`; the commit keeps the whole key, which `committed` compares already, and a replacement is published over the old files. Docs of `cached`, `CacheKey` and `DecodeCache`. Test: keep a mono frame, change its source's content, keep it again → one `_c0.bin` in `decode-cache`, not two, and the second frame is what a third run reuses. `spill_names_are_stable_per_source_and_key_and_share_one_stem` changes with it.
- [ ] **STO-4** `crates/lumos/src/combine/stored_set/loader/mod.rs:229` message "a stepped run stores its frames itself, not as the cache keeps them"; `crates/lumos/src/frame_store/run_storage.rs:39-40` name `kept_bytes` and `spilled_bytes`; `crates/lumos/src/frame_store/run_scratch.rs:47-75` use `FrameStoreError::Scratch`. Test: none for the first two; a scratch over a removed directory gives `Scratch { dir, .. }`.
- [ ] **REJ-1** `crates/lumos/src/combine/rejection/trim_config.rs:73-92`, `crates/lumos/src/combine/rejection/mod.rs:39-43, 86-101` — `counts(n, min_survivors)` from `Pass::min_survivors`; `Trim` gets `MIN_FRAMES_FOR_TRIM = 5`, Winsorized keeps 4. Docs: `small_n`, `MIN_FRAMES_FOR_ONE_CLIP`, `Combine::trim`, `TrimConfig`, `StackConfig::min_survivors`, AGENTS.md "Three samples take their median". Test: `Combine::trim(10.0)` on [0, 1, 2, 10] → 1.5 (today 1.0); counts at 49 % and a minimum of 3: 5 → (1, 1), 7 → (2, 2), 8 → (2, 2); 42 % and 10 % of 150 stay (63, 15). `a_trimmed_stacks_planes_state_its_realized_variance` (`rejection/tests.rs:866`) also runs 5 samples at 40 %, within 3 %, as the formulas themselves are 1.2 % off there. Tests that change: `:720` (`(49.0, 3, 1)` becomes 0), `:765` (the trim of 4 becomes the fallback, (0, 0)), `:1101` (its doc).
- [ ] **REJ-2** `crates/lumos/src/math/statistics/median_variance.rs:66-90` — also sweep the even counts 4 to 32 by the joint density `n!/((k−1)!)² Φ(x)^(k−1) (1−Φ(y))^(k−1) φ(x) φ(y)`, `x < y`, `k = n/2`, of `((x+y)/2)²`, the inner integral as running sums, 8000 steps over ±8σ, divided by the same quadrature of 1, within 1e-5 (replayed: 1.192799, 1.446004 and 1.504792 at 4, 16 and 32).
- [ ] **REJ-3** `crates/lumos/src/combine/rejection/tests.rs:1165` — ``[`RejectedMean::reducer`]``.
- [ ] **TSL-2** `crates/lumos/src/ingest/file_set.rs:409`, `crates/lumos/src/frame_store/decode_cache/cached_source.rs:44` — a file edited in a run is untested. Test in
  `file_set.rs` (`tiff`, `ingest(dir, true)`, `IngestRun::planned(1 << 30, …)`): 3×2 at 0.25, `peek`, rewritten 4×2 at 0.5, `decode(0)` →
  `Store(SourceChanged { path })`; a new set: `uncached() == 1` and 0.5. Second: absent when the set is built, created before `peek` → the same from
  `resolve`.

## Batch 42: The pipeline's fixes and tests

Files: `crates/lumos/src/pipeline`, `crates/lumos/src/registration/resample`.

The entry in `docs/ISSUES.md` about the wider test goes with PIP-4.

- [ ] **PIP-1** `crates/lumos/src/pipeline/alignment.rs:79`, `align_stack_run.rs:102` — a lone light with few stars fails. Target: `found` returns `Self { reference: 0, others: Vec::new(), on_anchor: None }` for `[_]` before its loop; `stack` takes the one-pass route only `if own_frame && files.len() > 1`, and its doc says so. Test: one 64 × 64 light of noise and no star under `StackConfig::plain(..)`: `stacked_count() == 1`, `reference() == 0`, the image's bits are the input's; the same from one file with `Reference::Idx(0)`.
- [ ] **PIP-2** `crates/lumos/src/pipeline/group_masters/mod.rs:59` — one flat counted once a group. Target: sum over the groups whose masters no earlier group holds, by `std::ptr::eq`; the doc says "of each flat". Test: with PIP-3.
- [ ] **PIP-3** `crates/lumos/src/pipeline/tests/wider.rs`, `each_night_is_calibrated_by_its_own_masters` — the count is held to itself. Target: three photosites of 0.01 in the second flat (0.013 of its mean, under the floor of 0.1); assert 3, and 3 again with that bundle in both groups.
- [ ] **PIP-6** `crates/lumos/src/pipeline/registered_set.rs:87` — the filter is blamed for lights that did not register. Target: `first` is the first `DropReason::Unregistered`, else the first reason; the field's doc states it. Test: six lights of six fields, a filter, light 0 out of focus → `Unregistered(_)`.
- [ ] **PIP-7** — `align_stack_run.rs:446`: use `plan.width(LightShape::PASS)` without `.min(count)`. `internals/synthetic/bgs.rs:97`: rename `softness` to `falloff`, "the nebula is `e^-falloff` of its peak at `radius`", with its three users. `tests/wider.rs:41`: "with its coverage and weight". `crates/lumos/src/pipeline/tests/mod.rs:606`: name only the non-finite sample.
- [ ] **DRZ-5** `crates/lumos/src/registration/resample/warp_config.rs:45` — drop "and flags `NO_DATA`": coverage and confidence 0 are the mark.
- [ ] **PIP-4 / TSL-1** `crates/lumos/src/pipeline/tests/wider.rs:160` — seen to fail with `RAYON_NUM_THREADS=32` on a 10-core machine: at 32 workers detection (8 749 360 B) costs more than the larger drizzle (8 721 220 B), so the larger master needs no more. Target: `const WORKERS: usize = 4`, and one helper that calls `config.begin(paths.len(), &ingest, progress)`, sets `run.ingest.budget = Budget::of_memory(memory, WORKERS)`, then makes `LightFiles::linear(&light_paths, &run.ingest)`. `between_tiers` plans from it, and the three runs call `run.stack(LightSource::Files(Box::new(files)))` in place of `align_stack_paths`. At 4 the larger drizzle needs 269 204 B more, whatever the machine. Delete the entry in `docs/ISSUES.md`.
- [ ] **PIP-5 / TSL-3** `crates/lumos/src/pipeline/tests/mod.rs` — nothing cancels a registered run. Target: one table over three lights from files on `Tier::Spill` with a drizzle; the progress callback sets the run's `CancelToken` at the first report of the row's stage. Rows: `Reference::Auto` × Preparing, Registering, Combining, Drizzling; `Reference::Idx(0)` × Preparing. Each gives `Err(AlignStackError::Cancelled)`, no report of a later stage, and an empty or absent cache folder.
- [ ] **TSL-11** `crates/lumos/src/pipeline/tests/mod.rs:1467` — rows for `StackError::FrameStore(FrameStoreError::CreateDir { .. })` → `AlignStackError::FrameStore`, `::Admission(AdmissionError::StoredFrameChannels { idx: 1, expected: 3, actual: 1 })` → `::Admission`, `::Config(InvalidConfigField { .. })` → `::Config(AlignStackConfigError::Stack(_))`.
- [ ] **TSL-12** `crates/lumos/src/pipeline/tests/mod.rs:162,205` — delete "the reports arrive in any order; sort before comparing"; `nearest < 0.05`, the bound the same test holds each warp to.

## Batch 43: Residency

Files: `crates/lumos/src/combine/frame_read`, `crates/lumos/src/combine/stored_set`, `crates/lumos/src/frame_store`, `crates/lumos/src/memory`, `crates/lumos/src/pipeline`.

- [ ] **RUN-3** `crates/lumos/src/memory/run_plan.rs:15-89`, `crates/lumos/src/memory/stage.rs`, `crates/lumos/src/frame_store/storage_tier.rs`, `crates/lumos/src/combine/stored_set/mod.rs:228-400`, `crates/lumos/src/combine/frame_read/frame_chunk.rs`, `crates/lumos/src/pipeline/align_stack_run.rs:139-192, 251-262, 405-418`, `crates/lumos/src/pipeline/light_shape.rs`, `crates/lumos/src/combine/stored_set/loader/mod.rs`, `crates/lumos/src/pipeline/held_reference/mod.rs:46` — one flag for every stage and frame. Target, for a stage with `before` bytes waiting in memory:
  - whole: `resident_frames = n` where the narrowest step fits beside `n·kept`, as today;
  - else `width = (usable − held − before) / unit` within its bounds, then `resident_frames = min(n, (usable − held − width·unit) / kept)`, a unit holding its own result; a `Rows` stage at its floor;
  - a stage that stores a set keeps the least that it and the stages that read that set allow, and no more than leaves the next stage's narrowest step room beside it;
  - `peak = max(before, resident_frames·kept) + held + width·unit`.
  `retiered` becomes `RunPlan::of(n, r·prepared, &stages[WARP..], budget)` and its special case goes. Lights are warped in index order, so those in memory leave first. `ChunkCopy::new` and the row price of `chunk_rows` count mapped frames; a wholly resident set is read in one chunk, as today. `spill_bytes`, `parked_lights` and `spilled_frames` count the frames past the residents. AGENTS.md: the "Memory" entry on residency.
  Test, `crates/lumos/src/memory/tests.rs`: 10 frames, prepared 3 B, warped 5 B, nothing else held, one worker, budget 40 → prepare 10 (30 + 5 for the warp's step ≤ 40), warp (40 − 5)/5 = 7, peak 40; budget 55 → 10 and 10; budget 0 → 0 and 0 at width 1. `crates/lumos/src/pipeline/tests/wider.rs`: the three budgets give bit-equal stacks, and one between them reports 0 parked and some but not all frames spilled. `between_tiers` then searches the warped set alone; PIP-4's worker count stays. (After RUN-2 and STO-2.)
- [ ] **STO-1** `crates/lumos/src/memory/tests.rs:482-544` — with `floor` = `MIN_CHUNK_ROWS.min(rows)` for `Rows`, else 1: above the floor `projected ≤ usable`; at it the reported overcommit equals `projected.saturating_sub(usable)`; under the stage's most, one unit more passes `usable`, unless frames were kept in its place. Give the sweep a combine of 4000 rows. It must fail when `Stage::width` returns its most. (Write it with RUN-3, or before it on today's flag.)
- [ ] **RUN-4** `crates/lumos/src/pipeline/mosaic_preparation.rs:71-83`, `crates/lumos/src/pipeline/detected_light.rs`, `crates/lumos/src/pipeline/frame_registrar.rs:160-195` — for Bayer lights, and only if its run says so. X-Trans is settled: a 24 MP frame takes 209 ms at one pass and 572 ms at three, more than the 130 ms its bytes cost, so those lights keep parking demosaiced. Target: a Bayer light that is not among the residents parks as `ParkedImage<MosaicPlane>` with its `MosaicNoise` and is demosaiced again in `park`; a drizzle shares that one mosaic; WARP's in-flight bytes gain the demosaic. Test: a spilled two-pass stack of three small Bayer frames equals the resident one bit for bit, and the parked set's planned bytes fall from 13 to 5 a pixel. (After RUN-3.)

## Batch 44: The drizzle's mask and grid

Files: `crates/lumos/src/combine`, `crates/lumos/src/drizzle`, `crates/lumos/src/registration/resample`.

- [ ] **DRZ-1** `crates/lumos/src/drizzle/outlier_mask.rs:180` — hits beside a saturated star stay, and clipped long exposures outweigh short ones. Target: the rule under Data structures. Reword the `OutlierMask::of` doc and the AGENTS.md bullet "A pixel at its bound leaves where the stack holds a measurement": the measurement is the stack pixel under it, and a bound above the stack beside a flagged pixel stays. Raise Stack Lights' revision (`crates/lens/src/astro/nodes/stacking.rs:398`), and refresh `func_outputs.ron`. Test, in `outlier_mask.rs`: a stack of 10 with `SATURATED` at (40, 5), warp `translation((0.5, 0))`, `FrameTerms::alike(1)`, frame 10 but for (43, 5): `SATURATED` at 1.0 → `[(43, 5)]`; unflagged 100.0 → `[(43, 5)]`; `SATURATED` at 100.0 → `[]`. The first two give `[]` today. The existing identity and trail tests (48 pixels) stay as they are.
- [ ] **DRZ-4** `crates/lumos/src/combine/measured_set/mod.rs:294` — grown trails are not left out of the drizzle. Target: hand `TrailMasks` on as above; `PixelTest::row` answers `LeftOut` where `on_trail(idx, on_stack)`, after the excluded check and before the bounds; `idx` is `DrizzleStage::frame_count` before its increment; `PlannedDrizzle::stage` adds `marks_bytes(registered, trail_frames)` to `held_bytes`. Test: stack and two frames of 10, identity, marks of frame 1 at (20..60, 12): frame 0's mask is empty, frame 1's holds those 40 pixels. A plan with 3 trail frames of 160 × 140 holds 3 words · 8 B · 140 rows · 3 = 10 080 B more. (After DRZ-1.)
- [ ] **DRZ-2, SCI-3** `crates/lumos/src/drizzle/drizzle_stage.rs:130`, `crates/lumos/src/registration/resample/mod.rs:265` — the pixel size stays the light's. Target: `ImageMetadata::on_grid` in both; the warp calls it for `Nearest` too. The `ObservationHeader` doc and the doc of `WarpConfig::warp` ("metadata of `image`") name the pixel size as what a new grid restates. Test: in `a_drizzled_pixel_holds_its_share_of_the_electrons`, sizes (3.76, 3.76) → 3.76 at scale 1 and 1.88 at scale 2. For `on_grid`: identity keeps (3.76, 3.76); a quarter turn takes (2, 4) to (4, 2); `diagonal(0.5)` with y unstated takes x 3.76 to 1.88 and leaves y `None`.
- [ ] **VDZ-1** `crates/lumos/src/combine/effective_gain.rs:44` — a stack on an anchor of another scale states the electrons of the lights' pixels. Target: `pixel_area` as above, `electrons · pixel_area` in `add`. AGENTS.md's `EGAIN` bullet says it of every grid. Test: in `the_effective_gain_grows_with_the_frames`, four frames of 2 electrons and area 0.25 → 2.0, where area 1 gives 8.0; a warp by `scale 0.5` has `pixel_area` 0.25.

## Batch 45: Registration

Files: `crates/lumos/src/registration`.

- [ ] **REG-1** `crates/lumos/src/registration/final_fit/fit_catalogs.rs:287` and `crates/lumos/src/registration/model_search.rs:144` — the excess variance ignores
  the parameters fitted, and the GRIC takes it from the most flexible model. Target:
  `excess_variance(candidates, fitted, scratch)` as in Data structures; `fit` passes 0 on its first pass (residuals about the
  seed) and `model.parameter_count()` after, so weights, next gate and `FinalFit::excess_variance` follow. In `select_by_gric`,
  search `fitted` from the back for `3 * model.parameter_count() <= 2 * fit.result.matches().len()`, else take the first
  entry; an empty `fitted` still returns `EveryModelFailed`. Update both docs, and in `crates/lumos/AGENTS.md` the bullets
  "A position σ the catalogs miss" and "The GRIC caps a pair" with the two decisions above, cost and sources included.
  Raise Stack Lights' revision (`crates/lens/src/astro/nodes/stacking.rs:398`) and refresh
  `crates/lens/snapshots/func_outputs.ron` and the lumos snapshots if they move.
  Tests: (a) `final_fit/tests.rs`: 12 pairs, stated σ 1e-3 px, drawn Gaussian 0.1 px an axis, 1000 seeds: mean excess of the
  homography fit over that of the Euclidean fit in (0.85, 1.05) (replay 0.95 ± 0.02; today 0.70 ± 0.02).
  (b) homography on exactly 4 pairs: excess == 0.0. (c) `crates/lumos/src/registration/tests/sip_distortion.rs`: give `LensPair` a stated σ apart
  from the drawn one; 12 stars, no lens, stated 0.01, drawn 0.1, `Auto`, 40 fixed seeds: at least 30 choose Euclidean without
  SIP (replay 88 %; today 47 %).
- [ ] **REG-2** `crates/lumos/src/registration/ransac/sampling/mod.rs:163` — wⁿ for a sampler of distinct pairs. Target: the signatures in Data
  structures. `p = Π_{i<sample_size} (inliers − i)/(pairs − i)`; `inliers < sample_size` returns `max_iterations` before any
  logarithm; `p >= 1` returns 1; else `⌈ln(1 − confidence)/ln_1p(−p)⌉` through `Libm`, clamped to `[1, max_iterations]`.
  `ransac/mod.rs:264` `iteration_bound` passes its two counts and keeps its `min_inlier_ratio` test; `guided_phase_iterations`
  passes `pool.div_ceil(2)` inliers of `pool`, called for each phase in `Sampler::new` (line 60 today computes one length for
  all). Rewrite the doc formula. Tests: `ransac/tests/math.rs:77` with (inliers, pairs, sample, confidence) → count, cap 1000:
  (10,10,2,.99) → 1; (9,10,2,.99) → 3 (2.861); (3,10,2,.99) → 67 (66.75); (5,10,2,.999) → 28 (27.49); (10,100,2,.999) → 757
  (756.4); (5,10,3,.999) → 80 (79.39); (5,10,4,.995) → 220 (219.87); (1,10,2,.99) → 1000; (10,100,2,.999) at cap 40 → 40.
  `ransac/sampling/tests.rs:99`: phases of 10 (all of C(5,2)) and 22 (p = 10/45, 21.08), so `guided_iterations() == 32` and the
  match arms are `1..=10`, `11..=32`. `ransac/tests/estimator.rs:240` stays 10; fix its comment's call.
- [ ] **REG-3** `crates/lumos/src/registration/tests/auto_model.rs:144` — `AccuracyTooLow` untested through `register`. Test: in the same fixture a fixed
  Euclidean model at `max_rms_error_px: 0.15` → `Err(AccuracyTooLow { rms_error, max_allowed })` with `rms_error == euclidean_rms`
  and `max_allowed == 0.15`.
- [ ] **REG-4** `crates/lumos/src/registration/distortion/sip/sip_order.rs:3`, `crates/lumos/src/registration/distortion/sip/mod.rs:22` — wrong orders. Target: "Between two
  dithered exposures through one lens a barrel or pincushion field leaves order 2, a mustache order 4; a field one frame alone
  has takes one more, 3 and 5." The table keeps its term counts and drops the Description column's lens names.
- [ ] **VDT-1** `crates/lumos/src/registration/final_fit/tests.rs:115` — the doc's gate. Target: "`√χ²₀.₉₉₉(2)·σ` ≈ 0.053 px for exact pairs of σ 0.01".
- [ ] **VTS-1** `crates/lumos/src/registration/triangle/tests/matching.rs:31-175, 285` — each corner of a square draws 9 votes for each corner, so
  `resolve`'s index order picks the pairs. Target: one table on `IRREGULAR` with the target reversed, exact pairs, 6 votes each and confidence 1:
  as it is, moved by (100, 50), scaled by 2, turned by 90°, and `(100 − 2y, 50 + 2x)` → (0,4) (1,3) (2,2) (3,1) (4,0). Target `I[1..]` in order →
  (1,0) (2,1) (3,2) (4,3), 3 votes each. Reference `I[..4]` against the five reversed → (0,4) (1,3) (2,2) (3,1). Reversed with (300,300), (450,150),
  (225,375), (600,600) added → the five and no outlier. It replaces the seven, `match_permuted_idxs` among them (≥ 4 → 5).
  `match_with_subpixel_noise`: ≥ 20 → 25, all on their own index; its comment and `voting.rs:142, 157` say 0.01 where the tolerance is
  0.005. 
- [ ] **VTS-3** `crates/lumos/src/registration/triangle/tests/formation.rs:121` — 8 triangles (10 less 2 collinear), each of ratios (1/√2, 1/√2) = 0.70710678
  within 4 ulps.
- [ ] **TSL-14** `crates/lumos/src/registration/distortion/tps/tests.rs` — with q₁ = (1,1,1,1,−4), q₂ = (1,−1,−1,1,0) an axis's α = q₁·v/(48 ln 2 + 20λ),
  β = q₂·v/(16 ln 2 + 4λ), and the energy is Σ 48 ln 2·α² + 16 ln 2·β². To 1e-9 relative: `tps_large_deformation` 0.192359338785;
  `tps_regularization_energy_vs_residuals` 0.00317392908996 at λ = 0, 1.86200382e-6 at 100, residuals there
  (1.6518951512, 2.2095775845, 2.2095775845, 1.6518951512, 1.7705460244); `tps_regularization_monotonic_energy` at 0, 1, 10, 100, 1000:
  0.01048358396379, 0.00539904520825, 0.000446992451642, 6.822513107e-6, 7.156757994e-8; the non-affine energy 1.28/(48 ln 2) = 0.038471867757;
  `tps_extra_control_point_…`: (50, 50) → (65, 63), (45, 55) → (59.682278787085, 67.682278787085) against (50, 58) with four points.
  Delete `tps_kernel_sign`, the last assert of `tps_different_translations_…`, the unused `idx` of `tps_many_points`,
  `distortion_map/tests.rs:108`; fold `tps_compute_residuals_exact` into `tps_exact_interpolation`.

## Batch 46: Detection and the centroid

Files: `crates/lumos`.

- [ ] **DET-1** `crates/lumos/src/star_detection/star_detector/stages/prepared_frame/mod.rs:352` — σ 0 takes the whole weight. Target:
  `(least < most).then(|| NoisePlane { samples, excluded }.sigma()).filter(|&sigma| sigma > 0.0)`; doc: `None` also where no noise
  measures. `inverse_variance_weights` gains `debug_assert!(sigma > 0.0)` a channel and loses its σ = 0 doc sentence.
  Tests in `prepared_frame/tests.rs`: 256×256 RGB, red and green 0.1 plus Gaussian noise 0.01 of one seed, blue 0 with one
  pixel at 1.0: `channel_noise` has `None` for blue and the weights are [0.5, 0.5, 0] (today [0, 0, 1]). In
  `detection_weights_are_inverse_variances` delete the rows `all([0.0, 0.25, 0.0])`, `all([0.0; 3])` and `[Some(0.0); 3]`.
- [ ] **DET-3** `crates/lumos/src/star_detection/deblend/multi_threshold/mod.rs:101`, `crates/lumos/src/star_detection/deblend/local_maxima/mod.rs:101`,
  `crates/lumos/src/star_detection/star_detector/stages/detect/mod.rs:111` — overflow. Target: both deblenders call `deblend::too_near`; the margin test is
  `config.edge_margin >= size.width.min(size.height).div_ceil(2)`. Test: `two_separated_stars_deblend`'s pair at
  `min_separation: usize::MAX` → 1 region (a debug build panics today).
- [ ] **DET-2** `crates/lumos/src/star_detection/star_detector/detection_result.rs:42` — `median_snr` has no reader. Target: delete the field, its write at
  `star_detector/mod.rs:120-122` and the `if !stars.is_empty()` around it, as `median_shape` answers `None` for no stars.
- [ ] **DET-5, VDT-2** `crates/lumos/src/star_detection/deblend/multi_threshold/tests.rs:253,748`, `multi_threshold/mod.rs:56` — `hierarchical_deblend` asserts 3 regions,
  sorted peak x [30, 100, 115]; delete `single_threshold_level`; the assert becomes `threshold_count >= 2`.
- [ ] **DET-4** docs. `crates/lumos/src/star_detection/labeling/mod.rs:4`: a plain union-find per strip, stitched in order, not atomic.
  `crates/lumos/src/star_detection/star_detection_config/extraction_config.rs:27`: the branch's flux above its own level, against `min_contrast` of the
  component's whole residual flux. `star_detector/stages/filter/tests.rs:95`: `median + deviation · sigma_of_mad(max(mad, 0.1·median))`.
  `crates/lumos/src/star_detection/tests/stage_effects/detection_tests.rs:82`: identical in peak position and area; drop the box and the peak value.
- [ ] **DET-6, VDT-3** `crates/lumos/src/star_detection/median_filter/tests.rs` — delete all but `small_image_2x2`, `small_image_1x1`, `median_networks_sort_every_order`,
  `median_at_edge_truth_table`, `matches_a_sorted_reference_everywhere` and its helper. `wrong_pixel_count`
  goes too: the panic is `Buffer2::new`'s, `common`'s to test.
- [ ] **CEN-2** `crates/lumos/src/star_detection/centroid/tests/robustness.rs:147` — the shape is measured about the seed. Target:
  `measured.compute(centre, radius)`; pins 1.6953 for σ 0.7 and 18.8386 for σ 8 (replayed at a stamp radius of 5 and 35; true 1.648 and
  18.839), 1e-3 relative as now; rewrite the doc's last sentence.
- [ ] **CEN-1** `crates/lumos/src/star_detection/star.rs:20`, `crates/lumos/src/math/fwhm/mod.rs:25`, `crates/lumos/src/star_detection/centroid/tests/profile_metrics.rs:16` — the moment width is
  documented as a half maximum. Target: `Star::fwhm` is the fitted profile's FWHM, or that of the Gaussian of the star's windowed second
  moments, which for a Moffat reads wider than its half maximum, 17 % at β 2.5 and 11 % at 3.5; `equal_area` is exact for a Gaussian; the
  test's bias comes from the Moffat's wings, not the stamp's cut. Test: a Moffat of β 2.5 and FWHM 4 at stamp radius 7:
  `WeightedMoments` 4.678 ± 0.01, `MoffatFit` 4.000 within its `EXACT_FIT`.
- [ ] **CEN-4** `crates/lumos/src/star_detection/centroid/covariance.rs:34,55` — the eigenvalues twice. Target: `Cov2::principal`, read by both. No new test.
- [ ] **CEN-3** `crates/lumos/src/star_detection/star.rs:14` — wrong number. Target: "for a clipped core, whose centre is its plateau's, a fixed σ", with a link to
  `ClippedCentre::SIGMA` and no value.
- [ ] **CEN-5** test comments, each corrected or deleted: `centroid/tests/basic.rs:16` (flux in a circle, samples are pixel means),
  `centroid/tests/measurement.rs:124` (σ at one pixel), `centroid/tests/convergence.rs:79` ("Review table 11.1"),
  `roundness/tests.rs:76` (Q₂ and Q₄), `centroid/gaussian_fit/tests.rs:229,254,349,377,415` (delete the five). `profile_metrics.rs:109`
  asserts the derived 3.2e-6.
- [ ] **VTS-5** `crates/lumos/src/star_detection/deblend/multi_threshold/tests.rs:23, 45, 222, 327, 407, 432`, `deblend/tests.rs:37` — one table of exact peaks: (50,50); (30,50),
  (70,50); x 30, 75, 120; y 30, 70; (30,30), (70,70), unchecked today; the equal pair has equal areas; both deblenders give one peak.
  `local_maxima/tests.rs:621`: areas 34, 28, 38 of the 100 for (10,10), (4,11), (18,11), for `>= 4`.
- [ ] **DOX-5** `crates/lumos/AGENTS.md:255` — "its median and MAD each to about 4 % at one σ".

## Batch 47: The color filter array

Files: `crates/lumos/src/image/cfa`, `crates/lumos/src/image/metadata`.

- [ ] **IMG-1** `crates/lumos/src/image/cfa/star_balance.rs:104` — clipped, unflagged photosites count as light. Target: `StarBalance::measure` reads
  `mosaic.metadata.derived.unflagged_saturation()` once and passes it to `TileCells::measure`, which leaves out a cell with a photosite at
  or above it, beside the flag test; update that doc. Raise Load Astro Image's revision (`crates/lens/src/astro/nodes/io.rs:71`, once with IMG-3) and Stack Lights' with REG-1. Test: a `Field` with peaks up to 4 clipped by `min(1.0)`, response
  [0.5, 1, 0.5], GRBG: `measure` of the unflagged mosaic equals, bit for bit, `measure` of the same mosaic with every sample ≥ 0.95
  flagged `SATURATED`.
- [ ] **IMG-3** `crates/lumos/src/image/cfa/star_balance.rs:147` — no balance under a sky quieter than a step. Target: per color
  `sigma_of_mad(mad, count).max(step / √photosites)`, `step` from `quantization_sigma()` as stored, `photosites` that color's count in one
  cell (Bayer 1, 2, 1; X-Trans 8, 20, 8). The `<= 0.0` drop stays for a frame that states no step. Test: `Field` in ADU, stars of
  peaks ≥ 200 steps, integer sky, noise 0.6 step, rounded, step stated → gains within 5 % of the response's inverse (today `None`);
  the same sky without stars → `None`.
- [ ] **IMG-2** `crates/lumos/src/image/cfa/xtrans_pattern.rs:80` — a layout Markesteijn cannot read passes. Target: `XTransPatternError::ColorSwap`; as `checked`'s
  last test, each non-green (r, c) needs the other of red and blue at (r, (c+3) % 6) and ((r+3) % 6, c); the type's doc names it. Test in
  `demosaic/xtrans/tests.rs:42`: rows [1,0,1,1,0,1], [2,1,2,2,1,2], [1,0,1,1,0,1], repeated → `ColorSwap { row: 0, col: 1 }`.
- [ ] **IMG-4** `crates/lumos/src/image/cfa/demosaic/bayer/tests.rs:80,96`, `crates/lumos/src/image/cfa/demosaic/xtrans/tests.rs:232,262` — frames without the tiles they test. Target:
  the parallel test at 240×236 (three tiles each way; miri keeps 20×20); both X-Trans tests at 96×96, the pedestal one at both pass
  counts; a cancel test through `MosaicView::demosaic` with a `TileKernel` whose `run` counts its calls and trips the token on the first,
  240×236 on a one-thread `WorkerPool` → `Err(Cancelled)` after exactly 1 call.
- [ ] **IMG-6** `crates/lumos/src/image/cfa/demosaic/mosaic_view.rs:177` — `border_pixel` has no exact test. Test, RGGB: 2×2 [0.1, 0.2; 0.4, 0.8] at (0,0) →
  [0.1, 0.3, 0.8]; 3×1 [0.2, 0.6, 0.4] at (1,0) → [0.3, 0.6, 0.6] and at (0,0) → [0.2, 0.6, 0.2].
- [ ] **IMG-5** comments. `crates/lumos/src/image/metadata/observation_header.rs:37`: the demosaic balances by the stars' gains, and by these where the
  stars give none. `crates/lumos/src/image/cfa/cfa_image.rs:104`: drop the resampler sentence. `crates/lumos/src/image/cfa/demosaic/bench.rs:2`: "balanced as production balances
  it".

## Batch 48: Fills

Files: `crates/lumos`.

- [ ] **OPS-3a** `crates/lumos/src/image_ops/denoise/mod.rs:122` — the starlet smooths fills into data. Target:
  `DataSmoother`, and `Smooths::data`, built when `image.fills()` is some; `denoise_channel` calls `zero_fills` on
  `fine` after the copy and takes every smoothing through `starlet_step`. The statistics go on leaving out each
  flagged pixel. Denoise's revision 1 → 2 and its `func_outputs.ron` entry. Test: 160 × 96, columns 0 to 63
  `NO_DATA`, the rest 0.1 with σ 0.001. Under each rule the rms about 0.1 of columns 64 to 67 is under 0.2σ (replayed
  0.062, 0.053, 0.149; today 0.95, 2.72, 0.75), each fill keeps its bits, and fills of 0 and of 0.9 give the same
  data bits. `DataSmoother` alone: a plane of 0.25 beside fills stays 0.25 within 8ε at steps 1, 2 and 4.
- [ ] **OPS-3b** `crates/lumos/src/image_ops/hdr/mod.rs` `smooth_data` — a second normalized smoothing. Target: loop
  `DataSmoother::smooth` over the scales, then `data_mean` and the mean written to the fills as now; delete the
  weight plane and `each_with_weight`. HDR Compression's revision 2 → 3 and its entry. Test:
  `a_flat_sky_beside_fills_stays_flat` holds; its doc's rounding count adds one division a scale. (After OPS-3a.)
- [ ] **OPS-2a** `[move]` `crates/lumos/src/bg_mesh/mod.rs:148-232` — `distances_to_measured` and the ring walk to
  `bg_mesh/nearest_ring.rs` as `NearestRing`; `fill_bad_tiles` takes its medians over `tiles(idx)`. No result moves.
- [ ] **OPS-2b** `crates/lumos/src/image_ops/local_contrast/mod.rs` `TileGrid::luts` — an empty tile's identity is
  blended into the data. Target: a tile under `min(4·BIN_COUNT, pixels.div_ceil(2))` data pixels is unmeasured and
  takes the mean, node by node, of the mappings of `NearestRing::tiles`; none measured is `OpError::NoData`.
  `LinearImage::remap_intensity` (`image/linear_image.rs:238`) becomes `set_intensity(&mut self, mapped:
  &Buffer2<f32>)`; Local Contrast and HDR compute the plane first. Local Contrast's revision 1 → 2 and its entry.
  Test: 2 × 1 tiles of 64 × 64, a ramp of `(x/63)²` on the left, the right flagged: each left pixel equals, bit for
  bit, what a grid of the left tile alone gives. The same with 20 data pixels in the right tile. In
  `clahe_tiles_map_their_data_alone` the all-fills half expects `NoData`. (After OPS-2a.)
- [ ] **OPS-3c** `crates/lumos/src/image_ops/ml/backend/mod.rs:266` — the model's output replaces fills. Target:
  `run_tiles` takes `input().fills()` once and `write_rows` leaves those pixels; `RemoveStars::split` starts `starless`
  as `image.clone()`, in place of zero planes and its copies of flags, metadata and gain. Raise both ML funcs'
  revisions 1 → 2 by hand. Test: on 512 × 512 with one flagged pixel of 0.3 and an `infer` that writes 0.7, that pixel
  stays 0.3 and the rest read 0.7 within 8ε, in place and apart.
- [ ] **OPS-3d** `crates/lumos/AGENTS.md` — add the decision "A fill takes no part in a statistic or a filter and keeps
  its value; a map of each sample by itself treats it as any", with its reason.

## Batch 49: Kept masters and small ones of the astro nodes

Files: `crates/lens/src/astro/nodes`, `crates/lumos/src`.

- [ ] **LNA-3** `crates/lens/src/astro/nodes/calibration/mod.rs:159-164, 183-185` — the masters of two selections in one folder replace each other, and nothing says so. Target: the node's description ends "A folder keeps one master of each kind, so give each filter's flats a folder of their own."; the help of Cache becomes "Keep each master in a `masters` folder beside its frames and reuse it next run. Another selection from that folder replaces it." No name or key changes. Test: none, a text.
- [ ] **LNA-8** `crates/lumos/src/config_field.rs:91` — delete the `debug_assert!`; the value is for the message and
  rounds past 2^53. Say so there and at `InvalidConfigField::value` (`error.rs:21`). Test: a count of 2^53 + 1 refused
  by `must_be` returns the error.
- [ ] **LNA-7** `crates/lumos/src/combine/stack_config/weighting.rs:9` — derive `IntrospectEnum` with
  `#[config(type_id = "a1f9be81-a6f8-44a6-b9c4-7a558e98d1df")]`, order Noise, PointSource, Equal; delete
  `WeightingChoice` and its `From` (`crates/lens/src/astro/config/stacking.rs:235-253`). Ids and saved words stay.
- [ ] **DOX-3** `crates/lumos/src/image/linear_image.rs:277,289` — delete both `From` impls; add `pub(crate) fn
  to_interleaved_samples(&self) -> InterleavedImage`; callers `io/raster.rs:165`, `internals/visual/mod.rs:163`,
  `io/tests/mod.rs:94`, `io/tests/real_data.rs:27`.
- [ ] **TSL-10b** `crates/lumos/src/image_ops/ml/backend/tests.rs` — `run_tiles` on 511 × 512 and 512 × 511 gives
  `TooSmall(size)` with `infer` never called; 512 × 512 calls it once.
- [ ] **TSL-13** `crates/lumos/src/image_ops/hdr/tests.rs:46,74,91` — delete the three;
  `hdr_matches_explicit_pyramid_reference` runs amounts 0.3, 0.5, 0.6, 0.8 on the dome and 0.6 on the dome under a
  ±0.03 checkerboard. The least sample is then 0.07, so the log reaches 2.66 and the bound is (10·2·2.66 + 2)ε, 56ε.
- [ ] **TSL-14b** `crates/lumos/src/image_ops/denoise/tests/mod.rs:127` — bound `out_std <= 0.1 * in_std`, with its reason:
  the coarse residual of four scales alone holds 0.030 of white noise, and eight replayed seeds leave 0.053 to 0.073,
  mean 0.064, so 0.1 is five of their deviations above.

## Batch 50: simd's memory safety and contracts

Files: `crates/simd/src`.

SMD-1a is a `[move]` and a commit of its own. Afterwards run `cargo lint-x86` or `cargo lint-aarch64`, whichever is not the host.

- [ ] **SMD-2** `crates/simd/src/tests.rs:367` — no test fails if a gather reads past its table. Target: `Battery` rows with every lane valid in both masks, over windows
  of longer arrays, so an over-read is a wrong value inside the allocation. Test, literals on `Portable`, each tier compared to it:
  `gather_pair_f32::<4>(&TABLE[..12], [0, 1, 2, 3, 4, 0, 1, 5])`: lane 4 is 14 to 21, lane 7 is 15 to 21 then 0 (over-read 22);
  `gather_pair_u16::<4>(&WORDS[0][..12], same)`: lane 7 sample 7 is 0 (over-read 12345); `gather_u32_le(&GATHER_BYTES[..12], [0, 1, 2, 3, 4, 5, 8, 9])`: lane 6 is
  0x0C0B_0A09, lane 7 0x000C_0B0A (over-read 0x0D0C_0B0A); `gather_pair_f32::<4>(&TABLE[..7], [0; 8])`: sample 7 is 0 (over-read 17). (Before SMD-1.)
- [ ] **SMD-1a** `crates/simd/src/backend/{avx2_fma,neon}/mod.rs` — `[move]` `Reads`, `in_range`, the pair loads, their transposes, the bodies of the three gathers and AVX2's
  `lookup_f32` into `gather.rs`, `#[inline(always)]` kept. A transpose a store also uses stays in `mod.rs`.
- [ ] **SMD-1b** the same files — the file-wide exception's reason is false for these reads. Target: `gather.rs` holds no exception and each block its SAFETY:
  `!reads.partial` gives `len >= width`, and `Reads::starts` a start whose `width` elements fit; for `lookup_f32`, `lookup_last`'s release assert and
  the clamp. `widened_at` and `f32_octet_at` take slices and assert as NEON's twins do. `store_interleaved_f32` (both backends) takes its
  sub-arrays from `as_chunks_mut`, as the u8 stores do. The exception stays on `mod.rs`, true there. No test beyond SMD-2; the lint is the check. (After SMD-1a.)
- [ ] **SMD-3** `crates/simd/src/isa.rs:96-143` — four rounds take a bound per lane that every caller sets to 255 or 65535. Target: the three signatures above; the f64
  quad round stays a private helper of each backend. Callers: `elements.rs:165, 178` drop the argument; `gather_bilinear.rs:91, 210` and
  `blend_row.rs:140` pass `FullScale::U8` or `U16` (`blend_rounded` and `blend_octets` take it); `affine_row.rs:139` takes it as an argument and `Lanes::max` goes. Gone: `is_bound`, two
  debug asserts. Test: `rounded_per_lane` and `rounded_at_max` go; the other rows keep their inputs under `U8` and `U16`; on `Portable`, f32 `[0.5, 1.5, -0.5, NaN,
  254.5, 255.4, 1e30, 65534.5]` gives `[0, 2, 0, 0, 254, 255, 255, 255]` at `U8` and `[0, 2, 0, 0, 254, 255, 65535, 65534]` at `U16`. Bench under [Runs that go with an item](#runs-that-go-with-an-item).
- [ ] **SMD-4** `crates/simd/src/tests.rs:228` — ties of the weighted sum run on no vector tier. Test: weights `[13933, 46871, 4732]`, RGB and RGBA rows holding (0, 252, 73) → 186,
  (1, 253, 74) → 186, (255, 255, 255) → 255.
- [ ] **SMD-5** — four texts: `frexp.rs:3` "a lane's two parts, the exponent as a float of the lane's type"; `f32x8.rs:93` "the sign and exponent bits less 126";
  `in_range` (both backends) "every index below `i32::MAX`"; `isa.rs:103, 168` "which the default asserts in a debug build".
- [ ] **SMD-6** `crates/simd/src/backend/portable/mod.rs:161` — closures in `f32x8.rs` as in `f64x4.rs`, the two fns deleted, `zip` and `compare` private.

## Batch 51: The lint file, second routes, manifests and the public surface

Files: `crates/common`, `crates/darkroom`, `crates/imaginarium/src/planar/planar_image`, `crates/lens`, `crates/lumos`, `crates/scenarium/src/decl`, `crates/scenarium/src/exec/compile`, `crates/scenarium/src/graph`.

- [ ] **CDT-1** `crates/common/clippy.toml` — the copy lacks the bans. Target: delete it. Add `#![expect(<lints>, reason = "the one route to ..")]` to: `fs/mod.rs`, `thread.rs`, `par/mod.rs`, `crates/common/src/platform/mod.rs`, `crates/common/src/internals/mod.rs` (`disallowed_methods`, `disallowed_types`); `env.rs`, `task.rs`, `bg_runtime.rs` (`disallowed_methods`); `process.rs` (`disallowed_types`). `libm_ext.rs:286` `2.0_f64.powi(29)` → `libm_powi(29)`; `rng.rs:206,226` `(x - mean).powi(2)` → `libm_powi(2)`. Correct the root `clippy.toml` comments at lines 35, 148 and 246, which name common's own file. Test: the run of CDT-1 under [Runs that go with an item](#runs-that-go-with-an-item).
- [ ] **CDT-4** Delete, with their tests:
  - `crates/common/src/buffer2.rs:44,49` `get`, `get_mut`: tests at :344, :348, :389 use `buf[(x, y)]`
  - `buffer2.rs:325` `From<Buffer2<T>> for Vec<T>`: `crates/imaginarium/src/planar/planar_image/mod.rs:247` takes `plane.into_vec()`
  - `usize2/mod.rs:78` `From<USize2> for (usize, usize)`
  - `id.rs:56` `Id::hex`
  - `serde/serde_format.rs:30` `serialize_into`: `serialize` holds the body, its RON arm `ron::ser::to_string_pretty(value, config)?.into_bytes()`, so `Utf8Writer` goes; `crates/lumos/src/frame_store/decode_cache/frame_spill/tests.rs:276` takes `bytes.extend(SerdeFormat::Bitcode.serialize(&commit).unwrap())`
  - `float_ext/mod.rs:46` the `f64` impl and the macro

  A bare `.into()` to the two removed `From` impls would show as a compile error.
- [ ] **DUP-6** `crates/common/src/rng.rs:63-70` — `unit_f32` ships for tests alone. Target: into `rng::internals`. Test: none; `gate-ship` shows a wrong gate.
- [ ] **MOD-2** `crates/darkroom/Cargo.toml:29` — delete the `tokio` line; line 40 becomes `tokio = { workspace = true, features = ["macros", "rt", "sync", "time"] }`.
- [ ] **MOD-3** Exact lines:
  - `crates/lumos/Cargo.toml:34` `thiserror = { workspace = true, features = ["std"] }` (`{path}` of a `PathBuf` needs it: thiserror 2.0.24 `src/display.rs:35`)
  - `crates/darkroom/Cargo.toml:19` `glam = { workspace = true, features = ["i32", "serde", "std", "u32", "usize"] }`
  - `crates/lens/Cargo.toml:10` `glam = { workspace = true, features = ["std", "usize"] }`
- [ ] **VCT-1** `crates/lens/Cargo.toml:16` → `tokio = { workspace = true, features = ["sync", "time"] }` (tests get `rt` from `test-util`); `crates/common/Cargo.toml:11` → `glam = { workspace = true, features = ["std", "usize"] }`.
- [ ] **GAT-13** `crates/scenarium/src/graph/wiring.rs:101-111` (SGR-2, DUP-5): delete `unbind`; `bind` and `subscribe` return nothing. Delete `Manifest::{len, is_empty}` (`manifest.rs:50,54`) and `TypeNames::{len, is_empty}` (`type_names.rs:38,42`).
- [ ] **GAT-14** MOD-7, DUP-7: `pub(crate)` on `Graph::{admit_ghost_subscription, produces_cycle, boundary_nodes}`, `Interface::{inputs_node_events, boundary_ports}`, `GhostWiring::touching`, `Wiring::touching`, `Scope::owner`, `Library::{redirect, type_default}`, `FileMode::holds_many`, `Func::default_cache_mode`. The doc links in `graph/error.rs:76` and `data/data_type/mod.rs:73` become code spans.
- [ ] **GAT-15** `crates/scenarium/src/decl/value_domain/float_span.rs:111`, `runtime/any_state.rs:14` (SDL-4): delete `fraction` and `is_some` with their assertions; `any_state` tests use `get::<T>().is_some()`.
- [ ] **GAT-16** `crates/scenarium/src/decl/cache_mode.rs:74` (SDL-5): delete `CacheMode::persists_to_disk`; callers read `disk`. `CompiledGraph::persists_to_disk` stays.
- [ ] **GAT-17** `crates/scenarium/src/graph/binding.rs`, `subscription.rs` (SGR-4): `touches` takes `impl Fn(NodeId) -> bool`; delete `binding_touches` and `subscription_touches` in `wiring.rs`; callers in `detached.rs:46,52`, `load.rs:439`, `wiring.rs`, `ghost_wiring.rs`.
- [ ] **GAT-18** `[move]` `crates/scenarium/src/graph/tests.rs:50` (SGR-5): `cache_mode_keeps_ram_and_disk_as_its_fields_say` to a `tests` module in `decl/cache_mode.rs`. (With GAT-16.)
- [ ] **GAT-19** Docs (SGR-3, SDL-6): `graph/node/mod.rs:31,43` "one of the boundary nodes" and "which kind of boundary node"; `validate_with` (`graph/mod.rs`) and `reconcile` (`graph_set/mod.rs`) "one `Outputs` node and at least one `Inputs` node"; `loading_rejects_a_corrupt_graph` says that a load repairs through `GraphSet::reconcile` and `validate` is what a compile asserts; `Compound` says that `plan_interface` and `write_interface` take out the bindings; `type_ref.rs:15` "in any mode".
- [ ] **GAT-20** `crates/scenarium/src/exec/compile/tests/mod.rs:307` (SCS-3): fold its lookup into `dense_order_is_id_order` (`node(id)` is index `id - 1` for ids 1..=8), delete it, and give `place_nodes` (`exec/compile/mod.rs`) the reason "sorted, as the walk leaves a graph before it enters its instances".
- [ ] **GAT-21** `crates/lumos` (MOD-6): delete `RegistrationConfig::precise_wide_field` with its two doc lines in `registration/mod.rs:45,53`, its test and the bench building that config themselves; `Transform::rotation_around` under `internals`, as a bench calls it; `PixelFlags::at_pos` and `CalibrationState::THERMAL` under `test_internals`, as only the crate's tests do.

## Batch 52: The tests that are left

Files: `crates/common/src/fs`, `crates/darkroom-app/src/mcp`, `crates/darkroom/src/core/edit`, `crates/darkroom/src/core/io`, `crates/darkroom/src/core/runtime_host`, `crates/darkroom/src/gui/frame`, `crates/imaginarium/src/interleaved/conversion`, `crates/lumos/src/bit_buffer2/dilation`, `crates/lumos/src/calibration/cosmic_ray`, `crates/lumos/src/combine/normalization`, `crates/lumos/src/internals/synthetic`, `crates/lumos/src/io/tests`, `crates/lumos/src/registration/transform`, `crates/lumos/src/star_detection/centroid`, `crates/lumos/src/star_detection/convolution`, `crates/lumos/src/star_detection/tests`.

- [ ] **TSD-4** `crates/darkroom/src/core/edit/collapse/tests.rs:427` — a third row: a live subscription from outside to `e` gives
  `SubscriptionCrosses` naming "plain"; it is checked before the ghosts.
- [ ] **TSD-14, VTS-11** `crates/darkroom/src/core/io/document/resources/mod.rs:240`, `resources/tests.rs:136` — drop `|| entry.is_symlink()`; a row: a link
  named by the digest of its target → `NotAFile`.
- [ ] **TSD-12** `crates/darkroom/src/gui/frame/app_command.rs:128`, `gui/app/mod.rs:1012` — for each `MlModelKind`: a queued `DialogAnswer::Path`, then
  `PickMlModel(kind)`: that field alone is set.
- [ ] **TSD-19** `crates/darkroom-app/src/mcp/params.rs:450` — rows for the sides "event" and "trigger".
- [ ] **TSL-9** `crates/lumos/src/star_detection/tests/subpixel_accuracy.rs:74` — bound 0.01 px. σ_psf 1.70, flux ≥ 4e5 e, sky 5 000 e/px: a star's σ is
  (1.70/√4e5)·√1.91 = 0.0037 px, a pair's 0.0053, the median of 24 pairs 1.253·0.0053/√24 = 0.00136 px an axis; 0.01 is 5σ of the length. State that
  in the doc. 
- [ ] **TSL-8** `crates/lumos/src/calibration/cosmic_ray/tests/mod.rs:153` — the spike's S is 2A/2N = 0.045/0.003 = 15: at 3σ the flag at (40, 40) holds
  `COSMIC_RAY`; at 60σ not one pixel is flagged.
- [ ] **VTS-8** `crates/lumos/src/calibration/cosmic_ray/tests/mod.rs:183` — `assert_only_grown(&img, &[cr], 1, count)` for both gains, for `count >= 1` and `< 0.2`.
- [ ] **VTS-4** `crates/lumos/src/star_detection/convolution/tests/mod.rs` — delete `gaussian_kernel_1d_peak_at_center`, `elliptical_kernel_elongation`,
  the direction asserts of `elliptical_convolve_rotation_invariance` and `…various_axis_ratios`: `an_axis_aligned_ellipse_filters_separably_…` (:547)
  and the known values hold them. `…small_sigma`: the centre is 0.68268988 at σ 0.5. `…negative_residuals`: every pixel is −0.2/Σk² = −0.6360745
  (σ 2/2.3548, radius 3) within 1e-6. `…non_square_image`: the peak equals `center * center` bit for bit.
- [ ] **VTS-7** `crates/lumos/src/star_detection/centroid/tests/robustness.rs:310` — 1e-6 px, the bound of `every_method_on_a_sub_pixel_grid`, for 0.1.
- [ ] **VTS-6** `crates/lumos/src/combine/normalization/common_domain.rs:234` — `packed == pixels / 8` for the range and the ratio.
- [ ] **VTS-9** `crates/lumos/src/internals/synthetic/observe/tests.rs:110, 138, 282` — centre 0.3, corner 0.15; std √(0.2/50 000 + 0.05/50 000² + (3/50 000)²) = 0.0020009
  within 2.8 %, mean within 7.8e-5 (5 sampling errors over 16 384 px); dark means 0.01 within 1.8e-5 and 1e-4 within 1.8e-6.
  `crates/lumos/src/internals/synthetic/camera/tests.rs:36, 54, 123, 156, 172` keep what the camera adds, its mapping to a profile; `star_profiles/tests.rs` holds the shapes.
- [ ] **VTS-10** delete: `crates/lumos/src/registration/transform/tests.rs:166-173`, one of two equal asserts; `crates/lumos/src/bit_buffer2/dilation/tests.rs:35, 43, 110`, in the brute-force
  sweep; `crates/lumos/src/io/tests/mod.rs:308`, accessors alone. `:29` compares the samples with `load_full_example_fits`'s image, not the shape alone.
- [ ] **TSD-15** `crates/common/src/fs/file_lock.rs:80` — a thread holds the lock, sleeps 20 ms (4 polls) and drops it: `lock_within(&path, 10 s)` is `Some` and
  took ≥ 20 ms and < 10 s; the clock starts before the lock moves to the thread.
- [ ] **TSL-15** `crates/imaginarium/src/interleaved/conversion/tests.rs:86, 154` — move −1, −0, 1.5, 255, ∞, −∞ to the table: F32 → U8 0, 0, 255, 255, 255, 0; → U16 0, 0,
  65535, 65535, 65535, 0; F32 → F32 a copy. Then delete the test and its snapshot.
- [ ] **RUN-7** `crates/darkroom/src/core/runtime_host/mod.rs:25` — a frame op takes no cancel, and nothing says so.
  Settled by its run: Denoise, the slowest op over a frame, takes 172 ms on 24 MP RGB, the next 42 ms, so none
  passes 1 s at 60 MP. Target: the doc of `QUIT_PATIENCE` says that a frame op runs to its end, about half a second
  at 60 MP on a fast laptop.

## Batch 53: [move] Type names

Files: `crates/common/src`, `crates/darkroom-app/src`, `crates/darkroom/src/core/io`, `crates/darkroom/src/core/open_document`, `crates/darkroom/src/driver`, `crates/darkroom/src/gui/command`, `crates/darkroom/src/gui/frame`, `crates/darkroom/src/gui/pane`, `crates/imaginarium/src/bench`, `crates/imaginarium/src/interleaved`, `crates/lens/src`, `crates/lumos/src/ingest`, `crates/lumos/src/io`, `crates/lumos/src/memory`, `crates/scenarium/src`.

Whole words, crate by crate. A variant such as `ServerEnd::Session` is not the type.

- [ ] **DOX-2a** Public on both sides:
  - `CodecError` → `ValueCodecError`: `crates/scenarium/src/data/codec/error.rs:8`, re-export `crates/scenarium/src/lib.rs:20`, users in scenarium and `crates/lens/src/image/codec/mod.rs`; imaginarium's stays, which `crates/lens/src/image/nodes/error.rs` and `crates/lumos/src/io/error.rs` use
  - `Scope` → `ThreadScope`: `crates/common/src/thread.rs:40`; → `CommandScope`: `crates/darkroom/src/gui/command/mod.rs:108`; scenarium's stays
- [ ] **DOX-2b** Declared past their module in two crates:
  - `FullScale` → `FitsFullScale`: `crates/lens/src/astro/config/full_scale.rs:9`
  - `Framing` → `ViewFraming`: `crates/darkroom/src/gui/frame/framing.rs:7`
  - `Capture` → `ShotCapture`, `Region` → `ShotRegion`: `crates/darkroom/src/driver/shot.rs:176,32` (`Region` also in darkroom-app `mcp/{tool,params}.rs`)
  - `Command` → `CliCommand`: `crates/darkroom-app/src/cli.rs:49`
  - `Session` → `McpSession`: `crates/darkroom-app/src/mcp/session_thread.rs:63`
  - `Decoded` → `DecodedFile`: `crates/darkroom/src/core/io/document/mod.rs:168`
  - `Loaded` → `LoadedFile`: `crates/darkroom/src/core/io/document/mod.rs:43`; → `LoadedDocument`: `crates/darkroom/src/core/open_document/mod.rs:501`; lumos's stays
  - `Span` → `WireSpan`: `crates/darkroom/src/gui/pane/graph_ui/scene/tie_layout/mod.rs:138`
  - `Field` → `ConstField`: `crates/darkroom/src/gui/pane/graph_ui/node_ui/const_editor/mod.rs:57`; lumos's bench `Field` stays
  - `Stage` → `MemoryStage`: `crates/lumos/src/memory/stage.rs:12`
  - `Stored` → `StoredSample`: `crates/imaginarium/src/interleaved/image_pixels.rs:29`
  - `Taken` → `TakenFrame`: `crates/lumos/src/ingest/file_set.rs:168`
  - `NodeSpec` → `NodeListing`: `crates/lens/src/node_spec.rs:8`
  - `RunOutcome` → `RunRecord`: `crates/scenarium/src/internals/engine.rs:317`
  - `Backend` → `BenchBackend`: `crates/imaginarium/src/bench/fixture.rs:66`
- [ ] **DOX-2c** Twice crate-wide inside lumos:
  - `MedianRows` → `BandMedians`, with its `MedianRow` → `BandMedianRow`: `combine/measured_set/median_rows.rs:12,25`
  - `Footprint` → `WarpFootprint`: `registration/warp_transform/footprint.rs:18`; → `MemoryFootprint`: `memory/footprint/mod.rs:7`
  - `RowScratch` → `SplineRowScratch`: `bg_mesh/mesh_surface/mod.rs:42`
  - `SkyNoise` → `SyntheticSkyNoise`: `internals/synthetic/sky_field/mod.rs:26`
  - `Placement` → `StarPlacement`: `internals/synthetic/scene.rs:83`

## Batch 54: [move] Short forms

Files: `crates/common/src`, `crates/libraw/src`, `crates/lumos/src/bench`.

Fields, functions, constants and locals. Test names, prose and the names of foreign APIs keep whole words.

- [ ] **DOX-7** `crates/libraw/src/capture.rs:11` — `[move]` rename `focal_len` to `focal_length_mm`, with `libraw.rs:168` and `unpacked_raw.rs:125`.
- [ ] **DOX-9a** `common`, `imaginarium`
  - `Rng::index` → `Rng::idx`: `crates/common/src/rng.rs:83`; callers `rng.rs:182,186,237`, imaginarium `bench/scene.rs:36`, lumos `crates/lumos/src/bench/fixture.rs:17`, `registration/ransac/sampling/mod.rs:138`
  - `positions` → `poss`: `crates/common/src/buffer2.rs:386-389`
  - `index` → `idx`: imaginarium `codec/raster_format.rs:91-95`, `ops/contrast_brightness/cpu/tests.rs:209-210`
  - `column(s)` → `col(s)`: imaginarium `codec/orient.rs:76-77`, `ops/affine_warp/cpu/gather_bilinear.rs:317-319`
- [ ] **DOX-9b** `darkroom`, `darkroom-app`
  - `declaration` → `decl`: `gui/graph_ctx/node_ctx.rs:41` and its uses to :599; closures and locals already named `decl` stand at :183, :213, :262, :405, :590
  - `current` → `cur`: `gui/pane/graph_ui/node_ui/const_editor/mod.rs:67,92,101,192,201,220-229,291-293`
  - `previous` → `prev`: darkroom-app `mcp/session_thread.rs:300-307`
  - `index` → `idx`: `core/io/document/resources/bundle.rs:50,177-178,229-230`
  - `position` → `pos`: method at `gui/pane/graph_ui/gesture/new_node_ui/palette_rows/mod.rs:221`, caller `node_palette.rs:281`
  - `value_column` → `value_col`: `gui/pane/graph_ui/node_ui/port_row/mod.rs:390,403,412`; `LARGE_COLUMNS` → `LARGE_COLS`: `gui/app/session/bench.rs:99` ff.
  - a `WidgetId` → `wid`: `Field.id` at `const_editor/mod.rs:60` (uses :144, :171, :223, :254-258, :275-278, :292-294, :314, :333, and its tests); `menu_id` → `menu_wid` at `port_row/mod.rs:217,298-332,468-487,758-762`; `id` at `tie_ui/tie_widget.rs:213`, `pane_header/mod.rs:48`, `graph_ui/test_internals.rs:246`; `dont_ask_id` → `dont_ask_wid` at `gui/app/discard_dialog.rs:38`; `search_id` → `search_wid` at `node_palette.rs:244`
- [ ] **DOX-9c** `lumos`
  - `previous` → `prev`: `math/students_t/mod.rs:48-64`
  - `position(s)` → `pos`, `poss`: `calibration/dark_scale.rs:177,178,194`, `io/fits/decode/phase_levels.rs:39,42,46`, `calibration/defect_map/mod.rs:247-257`
  - `context` → `ctx`: `combine/measured_set/tests.rs:697`, `image/cfa/tests.rs:459`, `image_ops/stretch/tests/mod.rs:198`
  - `directions` → `dirs`, `DIRECTION_STEPS` → `DIR_STEPS`: `image/cfa/demosaic/xtrans/markesteijn/{tile.rs:27,60-81,536-721,821-828, mod.rs:69,103,116,138, tests.rs:199,212}`
  - `directions` → `dirs`, `diagonal_directions` → `diagonal_dirs`, `direction_ratio` → `dir_ratio`: `image/cfa/demosaic/bayer/rcd/tile.rs:240,304,437,503,691,693,833`
  - `column(s)` → `col(s)`, `or_columns` → `or_cols`:
    - `registration/`: `resample/warp_extent.rs:24,33,57`, `resample/row_poss/mod.rs:32,44,46,102-104`, `resample/warp_kernel/mod.rs:343,354`, `distortion/sip/tests/fitting.rs:213-223`, `warp_transform/footprint.rs:160-165`
    - `combine/`: `rejection/scratch_buffers.rs:121,151-152,178,183`, `rejection/pass.rs:168`, `rejection/winsorized_clip_config.rs:63`, `rejection/batch/{mod.rs:270, simd.rs:17-24,58,67, tests.rs:14,34-47,54,83, sort_network.rs:148-214}`, `normalization/star_gain.rs:82-86`, `normalization/tests.rs:1222-1223`
    - `image/`: `flags/pixel_flags.rs:267,269,279,294,301-302,354-355`, `cfa/star_balance.rs:60,64`
    - `star_detection/`: `centroid/star_photometry.rs:155-159`, `median_filter/mod.rs:54,59`
    - others: `image_ops/denoise/simd/{mod.rs:89-90, tests.rs:26}`, `internals/visual/drawing.rs:85,89,133,140`, `internals/characterization/mod.rs:329-346`, `bg_mesh/mesh_surface/tests.rs:69-70`, `bg_mesh/tile_stats/tests.rs:108-114`, `calibration/defect_map/tests.rs:1023-1026`

## Batch 55: Words

Files: `crates/common/src`, `crates/imaginarium/src/codec`, `docs`.

- [ ] **DOX-10** "dimensions" of an image or a grid → "size":
  - messages: lumos `io/raw/error.rs:70`, `bit_buffer2/mod.rs:53` (and `tests.rs:119,123`), `star_detection/deblend/component.rs:31`, `pipeline/align_stack_run.rs:226`, `calibration/calibration_masters/tests/real_data.rs:80,87,92`, `pipeline/tests/mod.rs:319,705`, `combine/stored_set/tests.rs:638`; `crates/common/src/buffer2.rs:143` (and `:453`); imaginarium `interleaved/conversion/mod.rs:27`
  - docs in lumos: `drizzle/drizzle_config.rs:78`, `drizzle/drizzle_frame.rs:17`, `star_detection/threshold_mask/threshold_params.rs:29`, `star_detection/resources.rs:25,173,196`, `image_ops/ml/backend/mod.rs:93`, `image_ops/denoise/mod.rs:74`, `pipeline/align_stack_run.rs:207`, `pipeline/light_shape.rs:25`, `pipeline/align_stack_config.rs:74`, `pipeline/tests/mod.rs:661`, `io/fits/decode/fits_file.rs:56`, `io/fits/decode/selected_fits.rs:248`, `io/tests/mod.rs:73`, `frame_store/stored_layout.rs:65`, `combine/stack_config/mod.rs:128,185`, `combine/stored_set/loader/mod.rs:63`, `registration/resample/warp_config.rs:60`
  - docs elsewhere: imaginarium `interleaved/conversion/mod.rs:20`, `interleaved/interleaved_image/mod.rs:117`, `ops/affine_warp/mod.rs:121`; darkroom `gui/state/preview_store/tests.rs:55`, `gui/pane/image_viewer/mod.rs:568`
  - test names in lumos, `dimension(s)` → `size(s)`: `star_detection/resources.rs:176,199`, `drizzle/tests/accumulation.rs:352`, `pipeline/tests/mod.rs:291`, `star_detection/bg/tests/mod.rs:329`, `calibration/defect_map/tests.rs:769`, `combine/stored_set/tests.rs:586`, `combine/stored_set/loader/tests.rs:419`; and `crates/common/src/buffer2.rs:361`

  "gray", "grey" of an RGB value → "neutral": lumos `image_ops/color_calibration/{neutralize_bg.rs:1,19, mod.rs:7}`, `image_ops/stretch/tests/mod.rs:704,788`, `bench/scene/mod.rs:33`, `image/cfa/demosaic/bayer/tests.rs:134`, `image/cfa/demosaic/xtrans/markesteijn/tests.rs:104`; lens `astro/nodes/processing.rs:125` (shown text: "Shifts each channel so the background reads neutral."); darkroom `core/io/preferences/mod.rs:73`, `gui/theme/tests.rs:625`, `AGENTS.md:221`; imaginarium `crates/imaginarium/src/codec/mod.rs:82,111`, `AGENTS.md:45`.

  Of one channel → "mono": lumos `AGENTS.md:125`; local `grey` at `crates/common/src/buffer2.rs:445-447`; imaginarium `crates/imaginarium/src/codec/tests.rs:115,133-140,269,318,339-345`, its locals `gray32` → `mono32`, `gray` → `mono`.

  Kept: one axis ("the smallest dimension", kd-tree splits), "two-dimensional", FITS's axis count, layout dimensions of the theme, `max_*_dimension` of wgpu and palantir, `decoder.dimensions()`, `Gray8` and `GrayImage` of foreign crates, the ayu ramp's `gray_N`, greyed rows, the gray of a graph search.
- [ ] **DOX-8** Comments that name what does not exist:
  - darkroom `gui/pane/graph_ui/gesture/wire_ui/tests.rs:51-54` → "The gesture has to let go: `GraphCtx::data_type` panics for a port the graph does not hold, and the preview asks it of the start every frame." Drop the "untyped … compatible with anything" reasoning.
  - same file :170 `Document::graph_for` → `Graph::admit_bind`
  - `gui/pane/graph_ui/node_ui/port_row/mod.rs:43` → `grid_hug_grid_collapses_empty_fill_tracks`
  - scenarium `exec/engine/tests/disabled_nodes.rs:30-31` → "as an unbound optional input does in `a_missing_required_input_blocks_its_node_and_every_consumer`"
  - lumos `combine/stored_set/tests.rs:437-438` → drop "Both present as `FitsNormalized`, and", so the next sentence opens "`Normalization::Global` would absorb …"; `combine/frame_read/frame_chunk.rs:59-60` → "Measured on a cold spilled mean of 40 frames, on an NVMe disk …"; `internals/synthetic/bgs.rs:204` → `center`
- [ ] **DOX-12** `docs/research/2026-12-22-lumos-review.md:47` "163 GB written, 259 GB read, 96 GB" → "152 GiB written, 241 GiB read, 89 GiB"; `:92` "3.55 GB" → "3.31 GiB". All are 1000-based: a 24 MP `f32` plane is 96 × 10⁶ bytes, 37 of them are 3.55 × 10⁹, and 96 × 10⁹ over 200 lights is 5 planes each. `:154` "8.9 GB" and `docs/PERF.md:204` "397 MB" keep their figure and gain "(base not recorded)", as neither text holds a byte count to convert.

## Batch 56: Measured first

Files: `crates/darkroom/src/core/edit`, `crates/darkroom/src/gui/app`, `crates/lumos/src/drizzle/accumulator`, `crates/scenarium/src/graph`.

Each needs a bench case that does not exist yet. Write the case, then land the change only where its item's figure is met.

- [ ] **FRM-2 (bench)** `crates/darkroom/src/gui/app/session/bench.rs`; no case times an edit of many nodes. Target: `integration/edit/cpu/{delete_all, duplicate_all, undo_delete_all}` on `large_graph` (1,000 nodes), each draining one request on a fresh `OpenDocument` built outside the timed part. Then the run below.
- [ ] **FRM-2** `crates/darkroom/src/core/edit/graph_intent/mod.rs` (`AddNode`, `RemoveNode`), `crates/darkroom/src/core/edit/step/set_node.rs`, `crates/scenarium/src/graph/mod.rs` `detach_node`; only if the run says so. Target: `GraphIntent::{AddNodes, RemoveNodes}`, one `SetNode` step that holds the entries and one `Wiring` and `GhostWiring` for all, over `Graph::{snapshot_nodes, detach_nodes, attach_nodes}`, each one pass of the wiring; one node is the batch of one, so the single forms go. It overturns the doc's "Refused: a batch detach", which stands on one record per node; rewrite it there. Test: remove, undo and redo of 3 nodes wired to each other and to a fourth equal the whole document, as `round_trip.rs` does. (After FRM-1 and the bench.)
- [ ] **DRZ-3** `crates/lumos/src/drizzle/accumulator/input_map.rs:108` — a turned SIP frame is inverted once a band. Target: the band's rectangle taken to the reference, widened by `reach_over` of itself (`Σ|c|·|u|^p·|v|^q` at its farthest corner), then through the linear part's four corners, as a closed-form map's. It bounds rows and columns, and folds do not matter: each `r` the inverse returns satisfies `input = L(r + δ(r))` with `|δ| ≤ reach`. A pixel no band scans is inverted once, by the band that owns its input row, so the unconverged count stays the same whatever the bands. Reword the two docs that call over-scanning nearly free. Test: a 90° SIP case in `band_count_does_not_change_the_result`; a 90° SIP band of 10 rows on a 200 × 100 frame scans fewer than 200 columns a row.

## Looked at and refused

| ID | What | Why it stays |
|---|---|---|
| USE-2, PAN-2 | a status message that hides the job and the run line, or pushes the readout out | the bar is to be redesigned: `docs/TODO.md` |
| PNC-8 | a compound under the nil id | `deserialize_compounds` refuses it already, and a test holds that |
| SHR-3 | the outbox's cycle at exit | it lives until the process ends, and a drain in the drop would hide the worker's last words, which a test reads |
| IMO-4 | recovery from a lost GPU device | no shipped code opens a `Gpu`; the item left corrects its doc alone |
| OPS-3, in part | `NeutralizeBg` over fills | a shift maps each sample by itself and spreads nothing |
| CEN-1, in part | converting the moment width to a half maximum | the moments give the width of the second moments, 1.11 to 1.17 times the other on Moffat stars; the doc says so instead |
| CEN-6 | a cheaper `sufficient_order` | two calls are 4.8 % of a fit |
| RUN-4, X-Trans | parking mosaics instead of demosaiced frames | a second demosaic takes 209 to 572 ms, the bytes it saves about 130 ms |
| RUN-7, in part | a cancel for every image op | the slowest takes about half a second at 60 MP |
| TSL-14, in part | tighter bounds in `sip_distortion.rs` | each bound separates the wrong fits its doc names |
