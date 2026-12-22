# Review: the lumos crate

Scope: `lumos/src`, for ownership, structure, files and folders. The test lane ran once: 1519 unit
tests in 1.63 s and 7 integration tests, all green, so no test finding on speed. The import graph
was built from every `crate::` path of the shipped code, gated tails left out.

Read in full: `pipeline`, `ingest`, `frame_store`, the combine's frame cache, loader and settings,
the calibration masters and their stack, `io`'s decoders and `LoadCtx`, `image`'s frame, flags and
CFA types, `registration`'s entry, and the star detector's stages. Read by graph and signature
alone: the FITS, RAW and raster codecs, `image_ops`, `noise`, `bg_mesh`, the drizzle accumulator,
the rejection methods and most of `normalization`. No finding is claimed there, and none is ruled
out. No bug was found.

# Proposal

The layers are right: beside the `image` ↔ `io` cycle `AGENTS.md` keeps, one top-level edge points
the wrong way, and every shared value but two has a reason that holds. What can be simpler is the
number of types one frame and one run pass through.

## Root causes

1. **One stored frame has four shapes.** `StoredImage`, `WrittenFrame`, `KeptFrame` and
   `StoredFrame` hold the same planes, less or more the admission and the quality. Each step
   converts one to the next, and `LoadedFrame` and `Loaded::measured` carry what a conversion
   dropped.
2. **`ingest` and `frame_store` form a cycle.** `FileSet` takes a run's files in, which is
   ingest's work, but sits in the store, so the store reads `IngestRun` and `IngestConfig`.
3. **The three runs have three shapes.** A registered stack validates in `begin` and hands on a
   checked run. A drizzle's `begin` does not validate and its run does so later. A plain stack has
   no run: `StackConfig`, a settings type, holds the gate, a deferred `build` closure and the
   110 lines that choose the reducer. The stack settings of a registered stack and of a drizzle are
   validated twice.
4. **The combine's input has two names and three types**, none of which says what it is:
   `FrameCache` caches nothing, `LoadedCache` is it before its norms, and `CacheCore` is the part
   both share. `CacheCore` also states the frames' shape and the reference's metadata a second
   time, beside the frames that hold them.
5. **The pipeline wraps a light at each step.** `DetectedLight` holds a `DetectedFrame`, three
   methods rebuild the frame to replace one field, `LightIntake` holds an intake and its count, and
   `FrameParking` and `StagePlan` wrap the tier. Two counters are atomics shared by the workers,
   though each light already carries its own results back.
6. **A master build is spread over the masters type.** `CalibrationMasters` stacks files, assembles
   masters, calibrates lights and reads bundles in one file. The build threads a master, its role
   and its key as tuples it takes apart and pairs again.
7. **Files that do not match their contents**, listed under batch 6.

## Data structures

A type not listed keeps its shape. *Moved* means its path alone changes. Bounds, derives and doc
comments are as today unless shown.

```rust
// src/frame_store/stored_frame.rs
/// One frame in its tier: the only stored form, whoever wrote it.
pub(crate) struct StoredFrame {
    pub(crate) image: StoredImage,                    // metadata, desc, channels, flags, flat gain
    pub(crate) samples: Option<ArrayVec<StoredPlane, 3>>,
    pub(crate) quality: FrameQuality<StoredPlane>,
    pub(crate) admitted: Admitted,
}
impl StoredFrame {
    pub(crate) fn from_memory(image: Frame<impl Samples>, quality: FrameQuality<Buffer2<f32>>,
                              admitted: Admitted) -> Self;
    pub(crate) fn flags(&self) -> Option<&StoredPlane<u8>>;
}
pub(crate) struct FrameWrite<'a, I> {
    pub(crate) image: &'a I,
    pub(crate) quality: FrameQuality<&'a Buffer2<f32>>,
    pub(crate) set: SetKind,
    pub(crate) admitted: Admitted,
}
impl<S: Samples> FrameWrite<'_, Frame<S>> {
    pub(crate) fn write(self, sink: impl PlaneSink) -> Result<StoredFrame, FrameStoreError>;
}
// removed: WrittenFrame, KeptFrame, LoadedFrame
```

Invariant: `image.flags` holds flags only when `quality` keeps them. The three places that pair an
image with a quality enforce it: `from_memory`, `FrameWrite::write` and
`StoredImage::into_reference_frame`. A kept frame needs no filter, as `for_unwarped` keeps every
flag plane that has a flag set. The cost is one `ImageMetadata` a frame, no pixels.

```rust
// src/frame_store/decode_cache/mod.rs
impl DecodeCache {
    pub(crate) fn committed(&self, source: &CachedSource) -> Option<Committed>;
    pub(crate) fn keep(&self, source: &CachedSource, image: &Frame<impl Samples>,
                       admitted: Admitted) -> Result<StoredFrame, FrameStoreError>;
    /// The kept frame, its planes mapped.
    pub(crate) fn reuse(&self, source: &CachedSource, committed: Committed,
                        gains: &SharedGains) -> Option<StoredFrame>;
    /// The kept frame read back into RAM, beside its mapped planes; its samples are not mapped.
    pub(crate) fn restore<S: Samples>(&self, source: &CachedSource, committed: Committed,
                                      gains: &SharedGains) -> Option<KeptImage<Frame<S>>>;
}
// src/frame_store/decode_cache/kept_image.rs
pub(crate) struct KeptImage<I> { pub(crate) image: I, pub(crate) stored: StoredFrame }
// src/frame_store/decode_cache/kept_sink.rs: KeptSink, moved from kept_frame.rs
```

`FrameSpill` stays the names and files of one kept frame. Only the cache opens it in shipped code;
it keeps `pub(crate)` for the loader's tests, which damage its files.

```rust
// src/frame_store/run_storage.rs
impl<'a> RunStorage<'a> {
    pub(crate) const fn new(cache_dir: &'a Path, kept: Option<&'a DecodeCache>) -> Self;
}   // removed: holding(&IngestConfig); its two callers pass `(&config.cache_dir, None)`

// src/ingest/file_set.rs (moved from frame_store, with its private types and FilesPeek)
pub(crate) struct Loaded<I> { pub(crate) image: I, pub(crate) kept: Option<Box<StoredFrame>> }
impl<I> Loaded<I> { pub(crate) fn measured(&self) -> Option<&Admitted>; }
pub(crate) enum Taken<I> { Kept(Box<StoredFrame>), Decoded { image: I, source: CachedSource } }
// src/ingest/error.rs: FrameLoadError, moved
```

`Loaded::kept` and its measurement were two options that were always both present or both absent.
One option makes the other state impossible.

```rust
// src/ingest/frame_intake.rs
/// How a run takes its frames in: checks and measures each one, a bounded number at a time.
pub(crate) struct FrameIntake<'a> {
    desc: PlanarDesc,
    facts: Box<[OnceLock<FrameFacts>]>,               // one writer each; frame 0's are the set's
    spreads: Spreads,
    ctx: LoadCtx,                                     // holds the cancel token
    done: StageCounter<'a>,
}
pub(crate) struct IntakePlan {
    pub(crate) desc: PlanarDesc,
    pub(crate) frame_count: usize,
    pub(crate) decode_slots: usize,
    pub(crate) stage: StackingStage,
    pub(crate) spreads: Spreads,                      // replaces the measuring_spread builder step
}
impl FrameIntake<'_> {
    pub(crate) const fn frame_count(&self) -> usize;  // facts.len()
    pub(crate) fn admit(&self, idx: usize, image: &Frame<impl Samples>) -> Result<Admitted, AdmissionError>;
    pub(crate) fn admit_measured(&self, idx: usize, image: &Frame<impl Samples>,
                                 measured: Option<&Admitted>) -> Result<Admitted, AdmissionError>;
}   // its loops and check_facts keep their signatures; first_mismatch becomes private
// removed: FrameAdmission, whose bodies become FrameIntake's own
```

```rust
// src/combine/combiner.rs
/// A stack configuration its validation accepted, as Registrar is for a registration.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Combiner { config: StackConfig }
impl Combiner {
    pub(crate) fn checked(config: StackConfig) -> Result<Self, InvalidConfigField>;
    pub(crate) const fn planned(&self) -> PlannedCombine;
    /// Logs the run, measures the set's norms, and reduces it.
    pub(crate) fn combine(&self, set: StoredSet) -> Result<StackProduct, StackError>;
    /// The reducer the configuration asks for, over a measured set: StackConfig::combine today.
    pub(super) fn reduce(&self, set: &MeasuredSet) -> Result<StackProduct, StackError>;
}
// src/combine/stack_config/mod.rs
impl StackConfig {
    /// The gate of the plain stacks: a frame at least, then a valid configuration.
    pub(crate) fn begin(self, frame_count: usize) -> Result<Combiner, StackError>;
}   // removed: planned, combine_cached, combine, stack_stored_frames; validate is Combiner::checked's

// src/combine/stored_set/mod.rs
/// The frames of one combine, checked to agree, and the tier they live in.
pub(crate) struct StoredSet {
    origin: FrameOrigin,                              // moved here from ingest; each constructor's own
    frames: Vec<StoredFrame>,
    reference: usize,                                 // the frame whose metadata the product takes
    tier: StorageTier,
    monitor: ProgressMonitor,
}
impl StoredSet {
    /// Frames an earlier stage stored: facts checked always, planes in debug builds.
    pub(crate) fn of_stage(frames: Vec<StoredFrame>, reference: usize, tier: StorageTier,
                           monitor: ProgressMonitor) -> Result<Self, StackError>;
    /// Frames the caller holds, the first the reference: geometry, facts, then planes.
    pub(crate) fn of_images(frames: Vec<StackFrame>, monitor: ProgressMonitor) -> Result<Self, StackError>;
    /// Frames of files, the first the reference, each through `step` when the run has one.
    pub(crate) fn load<D, S, E>(paths: &[&Path], step: Option<&S>, combine: PlannedCombine,
                                run: IngestRun<'_>) -> Result<Self, E>;   // bounds as LoadedCache::load
    pub(crate) fn frames(&self) -> &[StoredFrame];
    pub(crate) fn desc(&self) -> PlanarDesc;          // the first frame's, which all share
    pub(crate) fn metadata(&self) -> &ImageMetadata;  // the reference's
    // CacheCore's, with their bodies; ChunkCtx moves with them
    pub(super) fn chunk_rows(&self, stage: Stage) -> Width;
    pub(super) fn process_chunks<F>(&self, chunk_rows: usize, process: F) -> PlanarImage
        where F: FnMut(&mut [f32], ChunkCtx<'_>);
}
// src/combine/stored_set/loader/mod.rs
/// StoredSet::load's body: the loader's own FrameStore, renamed, with `step: Option<&'a S>`.
struct FrameLoader<'a, D: Decoder, S> { /* files, kept, step, tier, intake, as today */ }

// src/combine/measured_set/mod.rs
/// A stored set with the norms its combine applies.
pub(super) struct MeasuredSet {
    pub(super) set: StoredSet,
    pub(super) slots: Slots,
    pub(super) norms: Option<Vec<FrameNorm>>,         // None when every frame combines as it stands
}
impl MeasuredSet {
    pub(super) fn new(set: StoredSet, normalization: Normalization) -> Result<Self, StackError>;
    pub(super) fn process_chunked<C>(&self, request: CombineRequest<'_>, combine: C) -> CombineOutput;
    pub(super) fn finish_product(&self, combined: CombineOutput, quantization_sigma: Option<f32>) -> StackProduct;
}   // coverage_layout, flag_plane and combine_stage move with it, private

// src/combine/measured_set/output_planes.rs
/// The planes beside the combined pixels, each present when the combine writes it.
pub(super) struct OutputPlanes {
    pub(super) coverage: Option<PlanarImage>, pub(super) weight: Option<PlanarImage>,
    pub(super) inverse_variance: Option<PlanarImage>, pub(super) dispersion: Option<PlanarImage>,
    pub(super) flags: Option<Buffer2<u8>>,
}
impl OutputPlanes {
    pub(super) fn new(planes: QualityPlanes, coverage: Option<ChannelLayout>, flags: bool, desc: PlanarDesc) -> Self;
    /// Gives each of `rows` its row of `channel`'s planes, from the pixel `offset` on.
    pub(super) fn attach<'a>(&'a mut self, rows: &mut [QualityRows<'a>], channel: usize, offset: usize);
}   // QualityRows and attach_rows move here
// src/combine/measured_set/row_gather.rs
/// One chunk of one channel as its row tasks read it.
pub(super) struct RowGather<'a> {
    pub(super) chunk: ChunkCtx<'a>,
    pub(super) request: CombineRequest<'a>,
    pub(super) gates: &'a [FrameGate<'a>],
    pub(super) flags: &'a [Option<&'a [u8]>],
    pub(super) gains: &'a [Option<GainRows<'a>>],
    pub(super) gain_grid: GainGrid,
    pub(super) norms: Option<&'a [FrameNorm]>,
    pub(super) slots: Slots,
}
impl RowGather<'_> {
    /// Gathers and reduces row `row_idx` of the chunk into `row`.
    pub(super) fn reduce_row<C>(&self, row_idx: usize, row: QualityRows<'_>, scratch: &mut CombineScratch,
                                combine: &C) -> RowTallies
        where C: Fn(PixelSamples<'_>, &mut ScratchBuffers) -> CombinedSample;
}
// removed: FrameCache, LoadedCache, CacheCore, SteppedPaths
```

Every `StoredSet` constructor asserts at least one frame and a `reference` among them, and its fields
are private, so no other code builds one. The set's shape and metadata are read off its frames, which
now hold both. A `Combiner` proves its settings valid, so nothing past `begin` validates again and the
deferred closure goes: the load runs after `begin` because it needs what `begin` returns. The set
drops at the end of `combine`, as the cache does today, so its spilled planes free their disk space on
every path. `FrameStep` keeps
its one method and loses `changes_frames` and its impl for `Option`: `step.is_none()` says it.

```rust
// src/drizzle/drizzle_run.rs
pub(super) struct DrizzleRun<'a> {
    pub(super) config: &'a DrizzleConfig, pub(super) combiner: Combiner, pub(super) ingest: IngestRun<'a>,
}   // removed: validate. DrizzleConfig::begin(count, ingest, monitor) -> Result<DrizzleRun, DrizzleError>
// DrizzleConfig::begin checks in today's order: frame count, its own fields, the stack's
// src/pipeline/align_stack_run.rs, begun in today's order: count, detection, stack, reference, registration
pub(super) struct AlignStackRun<'a> {
    pub(super) config: &'a AlignStackConfig, pub(super) registrar: Registrar,
    pub(super) combiner: Combiner, pub(super) ingest: IngestRun<'a>,
}

// src/pipeline/detected_light.rs
/// One light and all that was learned of it, moving through the run together: `I` is its
/// `Loaded<LinearImage>` as it is detected, then a `PipelineFrame`.
pub(super) struct DetectedLight<I = PipelineFrame> {
    pub(super) image: I,
    pub(super) stars: Vec<Star>,
    pub(super) admitted: Admitted,
    pub(super) detection: DetectionDiagnostics,
    pub(super) calibration: Option<CalibrationOutcome>,
}
impl<I> DetectedLight<I> {
    pub(super) fn try_map<J, E>(self, place: impl FnOnce(I) -> Result<J, E>) -> Result<DetectedLight<J>, E>;
}
// src/pipeline/light_files.rs
pub(super) struct PreparedLight {
    pub(super) loaded: Loaded<LinearImage>,
    pub(super) calibration: Option<CalibrationOutcome>,
}
impl<'a> LightFiles<'a> {
    pub(super) fn calibrated(paths: &'a [&'a Path], mosaic: MosaicPreparation<'a>, run: &IngestRun<'_>)
        -> Result<Self, AlignStackError>;
    pub(super) fn linear(paths: &'a [&'a Path], run: &IngestRun<'_>) -> Result<Self, AlignStackError>;
    pub(super) const fn masters(&self) -> Option<&'a CalibrationMasters>;
    /// Whether the decode cache keeps the lights' planes, so parking one writes nothing.
    pub(super) fn keeps_planes(&self) -> bool;
}
// src/pipeline/pipeline_frame/mod.rs
impl PipelineFrame {
    /// Where the light lies: the planes the cache keeps on the spilled tier, else RAM.
    pub(super) fn in_place(tier: &StorageTier, light: Loaded<LinearImage>) -> Self;
    /// As `in_place`, but written to the scratch when the tier spills and the cache keeps none.
    pub(super) fn parked(tier: &StorageTier, light: Loaded<LinearImage>) -> Result<Self, FrameStoreError>;
    pub(super) fn store_reference(self, tier: &StorageTier, admitted: Admitted)
        -> Result<StoredFrame, FrameStoreError>;
}
// src/pipeline/frame_registrar.rs
pub(super) struct ParkedLight {
    pub(super) parked: Parked,
    pub(super) detection: DetectionDiagnostics,
    pub(super) calibration: Option<CalibrationOutcome>,
}   // FrameRegistrar::park takes a DetectedLight and returns this
// src/pipeline/registered_set.rs
pub(super) struct RegisteredSet<'a> {
    pub(super) lights: Vec<ParkedLight>,              // `Parked::Reference` marks the set's reference
    pub(super) tier: StorageTier,
    pub(super) parked_count: u64,
    pub(super) masters: Option<&'a CalibrationMasters>,
}
// removed: DetectedFrame, LightIntake, StagePlan, FrameParking, Preparation, CalibrationNotes
```

`parked_count` is derived, not counted: every light when the reference is found among files, the
tier spills and `keeps_planes()` is false; else none. All lights of a run share those facts. A held
light and a one-pass light that is not the reference become `PipelineFrame::Resident`, whatever the
tier. `RegisteredSet::combine` maps an error of `StoredSet::of_stage` and of `Combiner::combine`
alike through `renumbered`, as both number the survivors by position.

```rust
// src/calibration/master_build.rs
pub struct MastersConfig<'a> { /* moved, unchanged */ }
/// One build of a session's masters.
pub(super) struct MasterBuild<'a> {
    pub(super) frames: CalibrationSet<Vec<&'a Path>>, pub(super) config: &'a MastersConfig<'a>,
    pub(super) ingest: &'a IngestConfig, pub(super) monitor: ProgressMonitor,
}
impl MasterBuild<'_> { pub(super) fn run(self) -> Result<CalibrationMasters, MasterBuildError>; }
/// A role's master and the key it was stacked under, `None` when a frame's identity did not read.
struct KeyedMaster { role: MasterRole, image: CfaImage, key: Option<MasterKey> }
impl KeyedMaster { fn subtractor(&self) -> Subtractor<'_>; }

// src/calibration/calibration_masters/mod.rs
impl CalibrationMasters {
    /// What calibrating lights to `outcomes` could not check, counted.
    pub(crate) fn report(&self, outcomes: impl IntoIterator<Item = CalibrationOutcome>) -> CalibrationReport;
}
// src/calibration/master_cache.rs
impl MasterKey {
    pub(crate) fn of(role: MasterRole, frames: &[&Path], ingest: &IngestConfig, subtracted: &[Self]) -> Option<Self>;
}   // removed: MasterRecipe. blake3 takes DECODE_VERSION, the master snapshot, the decode options'
    // digest and the role's name, length first, then the frames and the subtracted keys, as today
// src/calibration/master_stack.rs
impl<P: AsRef<Path>> MasterStack<'_, P> {
    pub(crate) fn run(self, monitor: ProgressMonitor) -> Result<CfaImage, MasterStackError>;
}
```

`CalibrationMasters::build` stays the public entry and calls `MasterBuild::run`.
`MasterStack::config` stays: tests and the snapshot stack under other settings than the role's.

```rust
// common/src/internals/module_order.rs
/// The order a crate's top-level modules keep, held against the shipped code's `crate::` paths.
#[derive(Debug, Clone, Copy)]
pub struct ModuleOrder {
    /// Each tier imports only the tiers before it, and no other module of its own.
    pub tiers: &'static [&'static [&'static str]],
    /// Modules that do not ship and may import any other.
    pub outside: &'static [&'static str],
    /// The edges kept against the order: importer, imported.
    pub kept: &'static [(&'static str, &'static str)],
}
impl ModuleOrder {
    /// # Panics
    /// Naming every fault at once: a file and the import it holds against the order, a grouped
    /// `crate::{…}` path, a module with no place, a listed module with no file, a kept edge no file holds.
    pub fn assert_held(&self, src: &Path);
}
// lumos/src/internals/module_order.rs, scenarium/src/internals/module_order.rs: `#[cfg(test)]`
#[test] fn no_module_imports_against_the_order();     // ModuleOrder { … }.assert_held(<manifest>/src)
```

The scan is palantir's: files by `common::fs::read_dir`, the gated tails, tests and benches left out,
by lines so CRLF reads the same. A scan that reads nothing fails, as each listed module needs a file.

## Ownership graph

```
AlignStackRun (one call)
├─ borrows AlignStackConfig ← caller, for the run
├─ owns Registrar, Combiner
├─ owns IngestRun
│  ├─ borrows IngestConfig ← caller
│  └─ owns LoadCtx, Budget, ProgressCallback (shared Arc<dyn Fn>, kept)
├─ owns LightSource
│  ├─ owns Vec<LinearImage>                                    held lights
│  └─ owns Box<LightFiles> → owns FileSet
│     ├─ owns DecodeCache, probes (Vec<Mutex<Probed>>), first (Mutex)
│     └─ owns SharedGains → shared Arc<FlatGain>               kept
├─ owns Vec<LightWorker>                                       one &mut per worker thread
├─ FrameRegistrar → borrows StorageTier, AlignStackRun; owns ReferenceCatalog
└─ owns RegisteredSet → moves into StoredSet
   └─ StoredSet → moves into MeasuredSet, which adds its norms
      ├─ owns Vec<StoredFrame> → owns StoredImage, quality planes, Admitted
      └─ owns StorageTier → owns RunScratch
         ═ worker threads: a DetectedLight in, a ParkedLight out, both by value

MasterBuild (one call)
├─ owns KeyedMaster × 4 → each owns CfaImage
└─ borrows MasterCache (&dyn) ← caller
```

Every shared-ownership case of the shipped code:

| Case | Verdict |
|---|---|
| `CalibrationNotes`, eight `AtomicU64` | Replaced: each light returns its `CalibrationOutcome` |
| `FrameParking::parked`, `AtomicU64` | Replaced: derived from the tier and the source |
| `ProgressCallback`, `Arc<dyn Fn>` | Kept: the caller's closure is held by every stage of a run and by its clones |
| `Arc<FlatGain>` in `PreparedFlat`, `FrameGain`, `StoredGain`, `SharedGains` | Kept: immutable, too costly to copy, and a public frame outlives the masters that divided it |
| `SharedGains::held`, `DecodeCache::gains`, both `Mutex<Vec<_>>` | Kept: workers find or add a gain by key while they decode |
| `FileSet::first`, `KeptSet::probes`, both `Mutex` | Kept: a value taken once by whichever worker reaches the frame |
| `FrameIntake::facts`, `OnceLock` a frame | Kept: one writer each, read by later frames in flight |
| `StageCounter`, three atomics | Kept: progress is reported while the workers run |
| `RunScratch::next`, `AtomicU64` | Kept: a unique file number across workers |
| `ScratchPool::shelf`, `Arc<Mutex<_>>` | Kept, by the decision in `AGENTS.md` |
| `UnionFind`, `AtomicU32` a label | Kept: a concurrent union-find is the algorithm |
| `extract_candidates`, local `AtomicUsize` | Kept: one diagnostic count, local to a fn |
| `DeblendBuffers` behind `PerWorker` | Kept: one buffer a worker, never contended |
| `FlatGain::key`, `OnceLock` | Kept: a digest computed on first use |
| Lanczos and quadrature tables, static `OnceLock` | Kept: constant tables too large to compute at compile time |

## Call graph

```
StackConfig::stack_paths(&self, paths, ingest, monitor)                         combine
├─ StackConfig::begin(self, count) -> Result<Combiner, StackError>
├─ StoredSet::load::<LinearDecoder, Infallible, StackError>(paths, None, planned, run)   [I/O]
└─ Combiner::combine(&self, StoredSet) -> Result<StackProduct, StackError>
   ├─ MeasuredSet::new(StoredSet, Normalization) -> Result<_, StackError>
   └─ Combiner::reduce(&self, &MeasuredSet) -> Result<StackProduct, StackError>
      ├─ MeasuredSet::process_chunked(CombineRequest, reducer) -> CombineOutput
      │  └─ StoredSet::process_chunks(rows, |slice, ChunkCtx|)                  [I/O: maps]
      │     └─ OutputPlanes::attach, then RowGather::reduce_row on each row
      └─ MeasuredSet::finish_product(CombineOutput, quantization σ) -> StackProduct

StackConfig::stack_images(&self, frames, monitor)
└─ begin → StoredSet::of_images → Combiner::combine

MasterStack::run(self, monitor) -> Result<CfaImage, MasterStackError>           calibration
├─ StackConfig::begin
├─ StoredSet::load::<CfaDecoder, MasterSubtraction, MasterStackError>(…)        [I/O]
├─ CaptureConditions::check_settings / check_exposures over StoredSet::frames
└─ Combiner::combine

DrizzleConfig::drizzle_*(…)                                                     drizzle
├─ DrizzleConfig::begin(&self, count, ingest, monitor) -> Result<DrizzleRun, DrizzleError>
└─ DrizzleRun::accumulate → StoredSet::of_stage → Combiner::combine

AlignStackConfig::*_paths / align_stack_images                                  pipeline
├─ AlignStackConfig::begin(&self, count, ingest, monitor) -> Result<AlignStackRun, AlignStackError>
└─ AlignStackRun::stack(LightSource)
   ├─ LightFiles::prepare(idx, ctx, &mut CosmicRayDetector) -> Result<PreparedLight, _>   [I/O]
   ├─ LightWorker::detect(&mut self, &FrameIntake, idx, PreparedLight)
   │     -> Result<DetectedLight<Loaded<LinearImage>>, _>
   ├─ DetectedLight::try_map(PipelineFrame::parked | in_place)                  [I/O: spill]
   ├─ FrameRegistrar::park(&self, &mut Option<WarpResult>, idx, DetectedLight) -> Result<ParkedLight, _>
   └─ RegisteredSet::combine(self, &AlignStackRun)
      ├─ StoredSet::of_stage → Combiner::combine
      └─ CalibrationMasters::report(outcomes)

CalibrationMasters::build → MasterBuild::run                                    calibration
├─ MasterKey::of → MasterCache::load, or MasterStack::run then MasterCache::store
└─ CalibrationMasters::from_images
```

## Module layout

```
src/
├─ fnv1a.rs                       moved from io/decoder: four users, two of them outside io
├─ image/quality_map.rs           moved from image/flags: it holds no flag
├─ image/cfa/mosaic_pattern.rs    MosaicPattern, moved from demosaic/mosaic_view.rs
├─ frame_store/                   file_set.rs and decode_cache/kept_frame.rs leave
│  └─ decode_cache/{mod, cache_key, cached_source, frame_spill/, kept_image, kept_sink}.rs
├─ ingest/                        + file_set.rs; frame_admission.rs and frame_origin.rs leave
├─ combine/
│  ├─ combiner.rs
│  ├─ planned_combine.rs          with CombineCost, its one price
│  ├─ stored_set/{mod, loader, frame_step}.rs
│  ├─ measured_set/{mod, output_planes, row_gather, frame_weights, normalized_stats,
│  │                quantization, sample, sample_noise}
│  └─ reducer/rejected_mean.rs    the folder combine/stack goes
├─ calibration/                   + master_build.rs; master_recipe.rs leaves
├─ registration/{reference_catalog, prepared_pair, registrar}.rs     register.rs leaves
└─ pipeline/{detected_light, reference, calibrated_lights}.rs
                                  detected_frame, frame_parking, calibration_notes leave
```

Top-level tiers, each importing only the ones before it:

```
error, math, scratch_pool, recycled, unsafe_send_ptr, fnv1a, memory, progress
→ config_field, bit_buffer2
→ image → noise → frame → io        `image` → `io` alone returns, the kept codec cycle
→ frame_store, stack_product, bg_mesh
→ ingest, star_detection, image_ops
→ registration
→ combine
→ calibration, drizzle
→ pipeline
```

Cycles left inside a module, each one concept in two files: a config and its run (`StackConfig` and
`Combiner`, `DrizzleConfig` and `DrizzleRun`, `AlignStackConfig` and `AlignStackRun`),
`CalibrationMasters` with its bundle and its build, `Registrar` with `ReferenceCatalog` and
`PreparedPair`, `CfaType` with `ColorRaster`, `TriangleConfig` with `ReferenceTriangles`, the
normalization fit with its estimates, and the FITS codec.

## Decisions

- **A checked configuration is a type.** `Combiner::checked` stands beside `Registrar::checked`, so
  a run cannot start on settings nobody validated and none are validated twice. The Rust API
  Guidelines prefer static enforcement to a check at each use
  ([C-VALIDATE](https://rust-lang.github.io/api-guidelines/dependability.html)), as rustup's
  standards ask to parse, not validate
  ([coding standards](https://rust-lang.github.io/rustup/dev-guide/coding-standards.html)).
  Refused: a `StackRun` that borrows the config and counts frames, as the pipeline and the drizzle
  need the checked settings before they know how many frames survive; the closure, which keeps the
  order by convention.
- **The stack's entries stay methods of their config**, by the I/O and API decisions in
  `AGENTS.md`; only the body behind them moves.
- **One stored frame, one struct, with its metadata.** Refused: dropping the metadata to save a
  small header a frame, which is what forced a second type and an option beside it.
- **A set reads its shape and metadata off its frames.** Once a stored frame holds its image's
  descriptor and metadata, a context beside the frames that states both again can disagree with them.
  Refused: such a context struct; the metadata cloned from the reference before it parks.
- **A master key has one hash.** The recipe is an FNV-1a digest fed into a blake3 one; blake3 takes
  its parts directly. Every kept master is stacked once more after the change, as after any change
  that moves `DECODE_VERSION`, and the project keeps no old formats. Refused: keeping the bytes,
  which keeps the second hash for one restack. FNV-1a stays where a `const` needs a digest, as
  `DECODE_VERSION` does.
- **`FileSet` is ingest's.** The store then knows planes, tiers and the cache, not how a run is
  configured. Refused: passing `FileSet` its three settings where it is, which cuts the import but
  leaves run logic in the store.
- **Workers return counts, they do not share them.** A parallel loop's results are gathered by
  value, as rayon's `map` and `collect` do
  ([`ParallelIterator`](https://docs.rs/rayon/latest/rayon/iter/trait.ParallelIterator.html)); the
  lights already come back in order. Refused: relaxed atomics, which are right but make a report
  depend on a side channel the entry must patch in afterwards.
- **The empty role is decided once**, in `MasterBuild`, and `MasterStack` returns a master
  ([push ifs up](https://matklad.github.io/2023/11/15/push-ifs-up-and-fors-down.html)).
- **A format is matched in its decoder.** `CfaDecoder` and `LinearDecoder` hold the format dispatch
  and `LoadCtx::cfa` and `LoadCtx::linear` call them. Refused: the five crate-private `LoadCtx`
  methods each decoder forwards to today, a second route to each decode.
- **Kept as they are**, each looked at for a merge and refused: `ScratchPool` beside `Recycled`,
  one leases buffers to threads and the other keeps one `Vec`'s allocation; `Subtractor`,
  `Subtraction` and `MasterSubtraction`, a master in its role, its fit to one frame and the check
  over a stack; `MasterParts`, the checked input a bundle and a build share; `FrameStep`, as the
  combine must not name calibration; `imposed_flags`, one rule with two callers; the many
  `mod.rs` and `tests.rs` folders, which the layout rule asks for.
- **A test holds the module order, for lumos and scenarium alike.** Both state one, as matklad asks
  for the absence of a dependency to be called out
  ([ARCHITECTURE.md](https://matklad.github.io/2021/02/06/ARCHITECTURE.md.html)), and nothing checks
  either. One scanner in `common`'s `internals` serves both; `palantir` keeps its own, as a submodule
  stays standalone. Refused: a scanner in lumos alone, which leaves scenarium's order untested; the
  order in prose only, which let the `ingest` edge in; `cargo modules --acyclic`
  ([cargo-modules](https://github.com/regexident/cargo-modules)), which takes no list of layers and
  refuses the kept cycles too.

# Plan

Each batch leaves the gate green. Batches 1 to 3 are in order; the others need only what they name.
No batch changes the public API or a file format; the snapshots must not move. Batch 4 moves the
master cache's keys once.

## Batch 1: one stored frame, and the store without ingest

Files: `frame_store/*`, `ingest/*`, `combine/frame_cache/loader`, `combine/frame_read`,
`drizzle/drizzle_run.rs`, `pipeline/{light_files,align_stack_run,frame_parking}.rs`, and the tests
and benches that build a `StoredFrame`.

- [ ] `frame_store/stored_frame.rs`, `stored_image.rs`: `WrittenFrame` and `StoredFrame` are one
      frame twice → `StoredFrame { image, samples, quality, admitted }`; `FrameWrite::write` returns it.
- [ ] `decode_cache/kept_frame.rs`: `KeptFrame` is a third form → `DecodeCache::{keep, reuse,
      restore}`, `kept_image.rs`, `kept_sink.rs`; `FrameSpill` to `pub(super)`.
- [ ] `combine/frame_cache/loader/mod.rs`: `LoadedFrame` carries metadata its frame dropped → read
      `frames[0].image.metadata`.
- [ ] `frame_store/file_set.rs`: `Loaded::{kept, measured}` always agree → one `kept`; move the file
      and `FrameLoadError` to `ingest`.
- [ ] `frame_store/run_storage.rs`: `holding(&IngestConfig)` → callers use `RunStorage::new`.
- [ ] `ingest/frame_admission.rs`: built by `FrameIntake` alone, which forwards six methods to it →
      merge, `IntakePlan::spreads` in place of `measuring_spread`; its tests move with it.
- [ ] Tests: a warped frame whose only flags are `NO_DATA` stores none, and the same image parked
      keeps them until `into_reference_frame`; a frame kept, then reused, equals the one written,
      metadata included.

## Batch 2: the combine's run and set

After batch 1. Files: `combine/{stack_config,frame_cache,stack,reducer}`, `ingest/frame_origin.rs`,
`calibration/{master_stack,master_subtraction}`, `drizzle/{drizzle_config,drizzle_run}.rs`,
`pipeline/{registered_set,align_stack_config,align_stack_run}.rs`.

- [ ] `stack_config/mod.rs`: a settings type runs the combine, behind a closure → `Combiner`,
      `StackConfig::begin`.
- [ ] `frame_cache/{mod,core}.rs`, `loader`: `FrameCache`, `LoadedCache`, `CacheCore` →
      `StoredSet`, `MeasuredSet`; `RegisteredSet` and `DrizzleRun::accumulate` stop carrying the
      metadata and shape. The test constructors `from_images` and `plain` move with their types; a
      `#[cfg(test)]` `frames_mut` on `StoredSet` serves the tests that set a frame's noise.
- [ ] `frame_cache/frame_step.rs`: `SteppedPaths`, `changes_frames` and the `Option` impl → a
      `step: Option<&S>` argument.
- [ ] `frame_cache/mod.rs`, `process_chunked`: about 300 lines that allocate planes, attach rows and
      gather pixels → `OutputPlanes` and `RowGather`. It is the combine's hot loop: bench the
      `combine` integration group before and after, and drop the split if it costs time.
- [ ] `combine/stack/`: a folder with no concept of its own → `planned_combine.rs` with
      `CombineCost`, `reducer/rejected_mean.rs`, `measured_set/quantization`; its 2600 lines of
      tests move to the module each one tests.
- [ ] `drizzle_config.rs`, `drizzle_run.rs`: `begin` does not validate → it does, and
      `DrizzleRun::validate` goes. `AlignStackRun` and `DrizzleRun` hold a `Combiner`.
- [ ] `master_stack.rs`: a dark's conditions are checked after the norms are measured → before, on
      the `StoredSet`, so a mismatched set fails sooner. A set with both faults now names the
      conditions.
- [ ] Tests: no frames and an invalid setting give the same errors from every entry, in one table;
      an invalid setting is refused before a missing file is opened.

## Batch 3: the pipeline's lights

After batch 2. Files: `pipeline/*`, `calibration/calibration_masters`.

- [ ] `detected_frame.rs`: two types and three field-replacing methods → `DetectedLight` with
      `try_map`; `FrameRegistrar::park` takes it and returns `ParkedLight`, so
      `register_warp_and_stack` no longer unzips and zips the diagnostics.
- [ ] `calibration_notes/`: shared atomics → `CalibrationOutcome` on each light and
      `CalibrationMasters::report`; the entry no longer patches the report.
- [ ] `frame_parking.rs`: a wrapper and a counter around the tier → `PipelineFrame::{in_place,
      parked, store_reference}` and the derived `parked_count`; `StagePlan`'s width goes to
      `DetectedLights`.
- [ ] `align_stack_run.rs`: `LightIntake` and `intake.intake` → `LightWorker::detect` with
      `FrameIntake::frame_count`.
- [ ] `light_files.rs`: `Preparation` repeats `LightFiles`' variants → `LightFiles::calibrated` and
      `LightFiles::linear`.
- [ ] `align_stack_config.rs`: `Reference`, `ReferenceCandidate` → `reference.rs`;
      `CalibratedLights` → `calibrated_lights.rs`; the doc of `validate` names manual weights, which
      no longer exist.
- [ ] `light_shape.rs`: takes the whole config for its planned combine → `PlannedCombine`.
- [ ] Tests: the counts of `calibration_notes/tests.rs` against `CalibrationMasters::report`; a
      light that fails to register still counts in the report; `parked_count` over reference found
      or named, resident or spilled, cache kept or not.

## Batch 4: the master build

After batch 2. Files: `calibration/{calibration_masters,master_stack,master_cache,master_recipe}`.

- [ ] `calibration_masters/mod.rs`, `build_from`: tuples of a master, its role and its key →
      `MasterBuild`, `KeyedMaster`; `MastersConfig` moves with them.
- [ ] `master_stack.rs`: `run` returns `None` for paths its caller already checked → `CfaImage`; the
      empty roles stay tested through `CalibrationMasters::build`.
- [ ] `master_recipe.rs`: a type that exists to be hashed into the key → `MasterKey::of`, with its
      cases in the key's test. The test adds a decode option to what moves the key.

## Batch 5: the decoders

Files: `io/{load_ctx,decoder}`, `calibration/calibration_masters/tests`, `io/tests`.

- [ ] `load_ctx.rs`: `cfa_sharing`, `linear_sharing`, `cfa_read`, `linear_read` and `cfa_peek` are
      each called by one decoder method → their bodies move into `CfaDecoder` and `LinearDecoder`,
      and `LoadCtx::{cfa, linear}` call `Decoder::load` with new gains. `LoadCtx::raster` becomes
      `pub(crate)`, as `LinearDecoder` opens a raster through it.
- [ ] The tests that call `LoadCtx::cfa_peek` call `CfaDecoder::peek`.

## Batch 6: files and names

After batches 1 and 3, which move some of the same files.

- [ ] `registration/register.rs`, `registrar.rs`: `PreparedPair` in a file of another name,
      `ReferenceCatalog` beside `Registrar`, `check_catalog` shared across → `prepared_pair.rs` and
      `reference_catalog.rs`, the catalog check in the latter.
- [ ] `image/cfa/demosaic/mosaic_view.rs`: the patterns import a demosaic for their trait →
      `image/cfa/mosaic_pattern.rs`.
- [ ] `image/flags/quality_map.rs` → `image/quality_map.rs`; `io/decoder/fnv1a.rs` → `fnv1a.rs`.
- [ ] `pipeline/tests/mod.rs`: a folder of one file → `pipeline/tests.rs`.
- [ ] `AlignStackConfig` and `pipeline/mod.rs` docs: links to types this plan removed.
- [ ] `lib.rs`: the `pub use` list mixes `frame`, `frame_store`, `ingest` and `progress` into the
      combine's group, and gives each image op its own → one group a module, in the order above.
- [ ] `AGENTS.md`: "the frame cache reads files" names a type that is gone; add the decisions above
      that last, and delete this file.

## Batch 7: the module order

After batches 1 and 6, which make lumos's order true. Files: `common/src/internals/{mod,module_order}.rs`,
`lumos/src/internals/{mod,module_order}.rs`, `scenarium/src/internals/{mod,module_order}.rs`, `AGENTS.md` of
lumos and scenarium.

- [ ] `common/src/internals/module_order.rs`: `ModuleOrder`, its scan taken from
      `palantir/src/internals/module_order.rs`. Tests: each fault `assert_held` names, on a source tree
      in a temporary folder; an edge to an earlier tier, a comment, a gated tail and a bench pass.
- [ ] `lumos/src/internals/module_order.rs`: the tiers of *Module layout*, `internals` and `bench`
      outside, `("image", "io")` kept. Draw the order in lumos's `AGENTS.md`, beside the kept cycle.
- [ ] `scenarium/src/internals/module_order.rs`: `{containers, data} → identity → runtime → decl → library →
      {graph, builtin} → exec → worker`, `internals` outside, `("identity", "decl")` and
      `("identity", "graph")` kept, the id aliases. Its `AGENTS.md` names the test.
