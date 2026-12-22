# Review: lumos against the best stackers

Scope: `lumos/src`, with its callers in `lens/src/astro`. Compared with the sources of Siril, DSS,
SWarp, SExtractor, SEP, photutils, ccdproc, astroscrappy, DrizzlePac, astrometry.net, LSST's
pipelines, RawTherapee and GraXpert, and with PixInsight's published documents. Those are named below by
project and path, as `lumos/scripts/clone-refs.sh` clones them into `lumos/.tmp/refs`.

Measurements are in [`research/2026-12-22-lumos-review.md`](research/2026-12-22-lumos-review.md),
called *the research file* here. Paths are under `lumos/src` unless they start with a crate.

# Proposal

The parts are at or above the field: the kernels, the centroid, the deblending, the demosaicers, the
drizzle geometry, the memory tiers and the I/O match or beat the references. What costs the master
its accuracy sits between the parts: a figure is estimated from data that cannot give it, or a known
one is not handed on.

## Root causes

1. **Pixel values stand in for star photometry.** The gain between two lights is a regression over
   pixels, which a change of seeing, sub-pixel phase or sampling moves. On the real lights it is up
   to 34 % off and differs by channel, so the default master has a colour cast; on drizzled frames
   it is worse. Weights and rejection both rest on it.
2. **A difference of shape is taken for noise.** Three steps assume that two samples of one star
   differ by noise alone: the ringing clamp takes a star's wing for an undershoot, the rejection
   takes a change of seeing for an outlier, and both run on drizzled samples that differ by phase.
   Star flux then depends on brightness and seeing.
3. **A sample is left out because of its own value, and nobody hears of it.** Saturated samples
   leave a core built from the worst frames, without a flag; a dropped tap is replaced by the mean of the
   others; an interpolated guess enters at full weight.
4. **What the frame states does not reach the step that needs it.** Its gain never reaches the star
   measurement, the interpolation's correlation reaches neither the SNR nor the denoise, its FWHM is a
   constant, its colour response is assumed 1, and a master states one frame's gain.
5. **Absolute limits test the night, not the source.** The eccentricity and roundness cuts, the
   bounding-box edge test, the fixed stamp and the midtones limit refuse good data of a trailed,
   wide or deep set.
6. **A choice is made once and never checked against its outcome.** `Reference::Auto` keeps a stray
   as reference, a SIP fit never takes back the corners its first pass lost, eight chance pairs make a
   registration, dead columns vouch for each other, and a background fit never re-admits a tile.
   The caller is told of none of these.
7. **Resampling comes before the decisions that need the input grid.** Drizzle normalizes and
   rejects after it spreads the pixels, and stores each frame at 13 to 37 times its size to do so.
8. **The FITS reader asks for facts no capture program writes.** Raw frames of a mono camera are
   refused, and so are `[0, 1]` masters of other programs.

Repairs of one place alone are in the plan without a root cause here.

## Data structures

A type not listed keeps its shape. Derives are `Debug, Clone` and, where every field allows it,
`Copy, PartialEq`, unless shown. A `*Config` field is validated by its config's `validate`.

### Normalization and weights

```rust
// frame/frame_norm.rs: plain values, so the stored frame can hold them
/// How a frame's samples map onto the reference's: `gain·x + background(pos)`.
pub(crate) struct SlotNorm { pub(crate) gain: f32, pub(crate) background: BackgroundMatch }
pub(crate) enum BackgroundMatch {
    Constant(f32),
    /// Coefficients of 1, u, v, u², uv, v², with u and v in [-0.5, 0.5] over the frame.
    Quadratic([f32; 6]),
}
impl BackgroundMatch { pub(crate) fn row(self, y: usize, size: USize2) -> RowPolynomial; }
/// `c[0] + c[1]·x + c[2]·x²` for one row.
pub(crate) struct RowPolynomial(pub(crate) [f32; 3]);
impl SlotNorm { pub(crate) const IDENTITY: Self; }
pub(crate) struct FrameNorm { pub(crate) slots: ArrayVec<SlotNorm, 3>, pub(crate) source: GainSource }
pub(crate) enum GainSource {
    Reference,
    /// The fewest pairs and the largest error of its channels.
    Stars { pairs: u32, relative_error: f32 },
    /// The median ratio of bright pixels: too few star pairs.
    Pixels,
    /// 1: too few bright pixels either.
    Assumed,
    /// `Normalization::Multiplicative`: the ratio of the frames' medians.
    Medians,
    /// `Normalization::None` over frames of different sample domains: the domains' own map.
    Stated,
}

// combine/normalization/star_photometry.rs
/// Aperture fluxes of a frame's stars on its own unwarped pixels, one entry a star of its catalog;
/// `None` for a saturated star, or one whose aperture leaves the frame or holds an excluded pixel.
pub(crate) struct StarPhotometry { fluxes: Vec<Option<ArrayVec<StarFlux, 3>>> }
pub(crate) struct StarFlux { pub(crate) flux: f64, pub(crate) sigma: f64 }
impl StarPhotometry {
    pub(crate) fn measure(image: &LinearImage, stars: &[Star], median_fwhm: f32) -> Self;
}

// combine/normalization/star_gain.rs
pub(crate) struct StarGain { pub(crate) gain: f32, pub(crate) relative_error: f32, pub(crate) pairs: u32 }
impl StarGain {
    pub(crate) const MIN_PAIRS: usize = 10;
    /// One a channel; `None` when a channel has too few pairs.
    pub(crate) fn of(reference: &StarPhotometry, frame: &StarPhotometry, matches: &[StarMatch])
        -> Option<ArrayVec<Self, 3>>;
}

// combine/normalization/fit_side.rs: replaces SlotPlanes, a view of a whole set
/// One frame as a fit reads it: its whole planes, wherever they lie, and what its source measured.
pub(crate) struct FitSide<'a> {
    pub(crate) planes: FrameChunk<'a>, pub(crate) admitted: &'a Admitted,
    pub(crate) samples: Option<&'a [StoredPlane]>,      // as StoredFrame::samples
}
// combine/frame_read/frame_chunk.rs: a second source of the view
impl<'a> FrameChunk<'a> { pub(crate) fn of_buffers(frame: &'a impl FrameBuffers) -> Self; }

// combine/normalization/pair_fit.rs: replaces NormFit, Estimator, PerChannelNorms
/// Fits one frame to the reference over the pixels both measured.
pub(crate) struct PairFit<'a> {
    /// The frame's index, which an error names.
    pub(crate) idx: usize,
    pub(crate) frame: FitSide<'a>, pub(crate) reference: &'a FitSide<'a>,
    pub(crate) desc: PlanarDesc, pub(crate) slots: Slots, pub(crate) kind: Fitted, pub(crate) cancel: &'a CancelToken,
}
impl PairFit<'_> {
    /// What one fit holds beside the two frames, for the memory plan.
    pub(crate) const fn heap_bytes(desc: PlanarDesc) -> usize;
    pub(crate) fn fit(self, stars: Option<&ArrayVec<StarGain, 3>>) -> Result<FrameNorm, StackError>;
}

// frame_store/stored_frame.rs: two fields more
pub(crate) struct StoredFrame { /* as today */ pub(crate) norm: Option<FrameNorm>, pub(crate) median_fwhm: Option<f32> }
// combine/error.rs
NoCommonCoverage { idx: usize },
UnknownFwhm { idx: usize },         // PointSource over a frame no detection measured, as UnknownGain

// combine/stack_config/weighting.rs
pub enum Weighting { Equal, Noise, /** `1/((g·σ)²·FWHM)` */ PointSource }
```

- `StarFlux`: radius `1.75 ×` the frame's own median FWHM, sky the median of the existing annulus. `StarGain::of`
  keeps pairs above 20σ and unsaturated on both sides. Gain `exp` of the median of `ln(F_ref/F_frame)` weighted by
  `1/(s_ref² + s_frame²)`; error `1.2533·1.4826·MAD/√n`.
- `PairFit`: the pixel route returns the median ratio of the pixels above 5σ on both sides, today's
  seed, or 1 when fewer than `MIN_LEVER_PAIRS` exist. The offset is the exact median over the
  overlap, as today. The quadratic is fitted to tile medians of `reference − gain·frame`, tiles
  `max(64, width/24)` px, two passes of a 3σ clip, `Constant` below 24 tiles half measured.
- `StarGain::of` gives one gain a channel or none at all, so a light's channels never mix routes. `fit` reads
  the source's own medians where neither side has quality planes, as today.
- `StoredFrame::norm` is `Some` for every frame of a set or for none, asserted. A registered run fits each light to
  the registration reference as it parks. `MeasuredSet::new` fits any other set to its first frame, and rebases both kinds.
- The rebase composes each norm with the inverse of the least noisy frame's, so that frame passes unchanged, as today.
  The result of two quadratics is a quadratic: `gain/g₀`, `(background − background₀)/g₀`.

### Warp

```rust
// registration/resample/warp_config.rs
pub struct WarpConfig { pub method: InterpolationMethod, pub ringing: Ringing }
#[derive(Default)]
pub enum Ringing {
    /// A sample is never below the least valid tap of the 4 × 4 around it, widened by the stretch.
    #[default] Floored,
    Kept,
}
// registration/resample/warp_kernel/phase_table.rs
/// The kernel's weights at 4097 phases with their sums; for a reach of eight taps or fewer.
pub(super) struct PhaseTable { first: i32, count: usize, rows: Vec<[f32; 8]>, sums: Vec<f32> }
// registration/resample/filled_window.rs
/// One pixel's two-dimensional weights with each excluded tap's moved onto its neighbours. Kept in
/// `RowScratch` and refilled a pixel, as a stretched kernel has no fixed width.
pub(super) struct FilledWindow { first: USizeVec2, size: USizeVec2, weights: Vec<f32> }
impl FilledWindow { pub(super) fn confidence(&self) -> f32; } // (ΣW)²/ΣW²
// combine/pixel_coverage.rs
impl PixelCoverage { pub(super) const WELL_SUPPORTED: f32 = 0.9; pub(crate) fn well_supported(self) -> bool; }
```

Removed: `ClampingThreshold`, `RingingClamp`, `LobeSums`, `LobeWeights`. A flagged tap `b` with
four valid neighbours on an axis takes `(4f(−1) + 4f(1) − f(−2) − f(2))/6`; with the nearest two, their
mean; usable axes average; with none it is dropped as today. No flagged value enters a sum.

### Combine

```rust
// combine/rejection/sigma_clip_config.rs
pub struct SigmaClipConfig {
    pub sigma: SigmaBounds,        // default 3
    pub max_iterations: u32,
    pub scale: RejectionScale,
    /// How much of the local range of the median image widens the band; 0 turns it off.
    pub structure: f32,            // default 1, finite and ≥ 0
}
pub enum Rejection { SigmaClip(..), Winsorized(..), Trim(..), Gesd(..) }   // LinearFit removed
// combine/rejection/pass.rs
pub(crate) struct Pass<'a> { /* as today */ pub(crate) tolerance_floor: f32 }
pub(crate) struct SampleBand { pub(crate) centre: f32, pub(crate) bounds: SigmaBounds, pub(crate) scale: f32 }
// combine/measured_set/median_rows.rs
/// The per-pixel medians of the row being combined and of the rows beside it, and the sorted
/// samples of that row and the next, so no row is sorted twice. In `CombineScratch`, which charges it.
pub(super) struct MedianRows { medians: [Vec<f32>; 3], sorted: [Vec<[f32; 8]>; 2] }
impl MedianRows { pub(super) fn structure(&self, x: usize) -> f32; }
// combine/rejection/batch/mod.rs
/// Sigma clip over eight neighbouring pixels; the scalar pass is its reference. A sample left out
/// is `+∞`, which sorts last, so each lane keeps its own count.
pub(crate) struct BatchClip<'a> { network: &'a SortNetwork, lanes: &'a mut [[f32; 8]], counts: [u32; 8] }
/// Batcher's merge exchange for one frame count, made once a combine.
pub(crate) struct SortNetwork { count: usize, comparators: Vec<(u32, u32)> }
// combine/stack_config/combine.rs
pub enum Combine {
    Median, Mean,
    RejectedMean { rejection: Rejection, small_n: Option<SmallN>, trails: Option<TrailGrowth> },
}
// combine/stack_config/trail_growth.rs
pub struct TrailGrowth { pub min_length_px: u32 /* 40 */, pub grow_px: u32 /* 3 */ }
// combine/combined.rs: what a later stage needs of a combine
pub(crate) struct Combined { pub(crate) product: StackProduct, pub(crate) terms: Vec<FrameTerms> }
pub(crate) struct FrameTerms {
    pub(crate) norm: FrameNorm, pub(crate) weights: ArrayVec<f32, 3>, pub(crate) noise: ArrayVec<CcdNoise, 3>,
}
// stack_product/run_report.rs
pub struct CombineReport {
    /* as today */
    pub rejected_low: u64, pub rejected_high: u64,
    /// Lights scaled by pixels because too few star pairs measured their gain.
    pub pixel_gain_frames: u64,
    /// Lights whose gain nothing measured, taken as 1.
    pub assumed_gain_frames: u64,
    /// By which a sum of the variance plane over an aperture is multiplied, per channel.
    pub aperture_variance_ratio: [f64; 3],
}
```

- The structure term is `s·max(0, range₃ₓ₃(m) − 3·1.2533·σ_model/√n)`, `m` the per-pixel median.
- `RejectionScale::Robust`: each residual in units of its own sample's σ, times
  `max(1, robust spread of those)`. With one σ for all samples it is today's band.
- A saturated sample leaves only when it lies at or below the weighted mean of the unflagged ones.
  Above it, it stays as a lower bound and the pixel is flagged.
- A sample that is not `well_supported` leaves while `min_survivors` better ones remain.
- The combine hands its workers bands of at least 16 rows, not single rows, so the two halo medians of a band cost at most
  an eighth more sorts.
- In `BatchClip`, lanes of equal count take the MAD as the windowed minimum `minᵢ max(c − vᵢ, vᵢ₊ᵣ − c)`, others by a second
  pass of the network over `|v − c|`. A lane that would fall below `min_survivors` goes to the scalar pass.
- `TrailGrowth`'s second pass reads only the rows a grown mask touches; `CombineCost` charges its bit a sample.
- `Weighting::PointSource` divides by the frame's FWHM over the reference's, so the weight plane keeps its scale.

### Run

```rust
// pipeline/alignment.rs
/// One light against the reference.
pub(super) enum Aligned { Registered(Box<RegistrationResult>), Dropped(RegistrationError) }
impl Aligned { pub(super) fn of(catalog: &ReferenceCatalog<'_>, stars: &[Star]) -> Self; }
/// Every light registered to one reference, before any is warped.
pub(super) struct Alignment {
    pub(super) reference: usize,
    /// The other lights in input order, the reference left out.
    pub(super) others: Vec<Aligned>,
    /// How the reference itself lies on an anchor's grid; `None` when the grid is its own.
    pub(super) on_anchor: Option<Box<RegistrationResult>>,
}
impl Alignment {
    const MAX_TRIALS: usize = 5;
    /// `ranked` holds one candidate at least, the named light alone under `Reference::Idx`.
    pub(super) fn found(lights: &[DetectedLight], ranked: &[usize], registrar: &Registrar,
                        cancel: &CancelToken) -> Result<Self, AlignStackError>;
    /// Every light against the anchor's stars; the reference is the first of `ranked` that registers.
    pub(super) fn to_anchor(lights: &[DetectedLight], ranked: &[usize], anchor: &Anchor, registrar: &Registrar,
                            cancel: &CancelToken) -> Result<Self, AlignStackError>;
}
// pipeline/reference.rs
pub(super) struct ReferenceCandidate { usable: usize, median_fwhm: Option<f32>, median_eccentricity: Option<f32> }
impl Reference {
    /// The lights to try as reference, best first. `Auto`: by `fwhm·(1 + 2(max − n)/max)` over lights with
    /// `2n ≥ max` and `n ≥ required`; with none, the light of most usable stars alone. `Idx`: that light.
    /// `Anchor`: as `Auto`.
    pub(super) fn ranked(&self, candidates: &[ReferenceCandidate], required: usize) -> Vec<usize>;
}
// pipeline/frame_registrar.rs
pub(super) struct FrameRegistrar<'a> {
    run: &'a AlignStackRun<'a>, tier: &'a StorageTier,
    reference: HeldReference, desc: PlanarDesc, scratch: WarpScratch,
}
/// The reference light, resident while the others are fitted to it.
pub(super) struct HeldReference {
    /// With `FrameQuality::for_reference`.
    frame: NewFrame<LinearImage>, admitted: Admitted, photometry: StarPhotometry, median_fwhm: Option<f32>,
    /// Its planes on disk, when it was parked there; they become the stored frame.
    parked: Option<StoredImage>,
    detection: DetectionDiagnostics, calibration: Option<CalibrationOutcome>,
    /// `Alignment::on_anchor`, moved here for the light's outcome.
    on_anchor: Option<Box<RegistrationResult>>,
}
impl HeldReference {
    pub(super) fn new(light: DetectedLight) -> Self;
    /// Under an anchor the reference is a warped light too, its photometry indexed by the anchor's stars.
    pub(super) fn warped(light: DetectedLight, on_anchor: Box<RegistrationResult>, config: WarpConfig,
                         output: OutputFrame, scratch: &WarpScratch) -> Self;
}
impl<'a> FrameRegistrar<'a> {
    pub(super) fn new(run: &'a AlignStackRun<'a>, tier: &'a StorageTier, reference: HeldReference) -> Self;
    /// `idx` is the light's place in the input, for its log lines and errors.
    pub(super) fn park(&self, warped: &mut Option<WarpResult>, idx: usize, light: DetectedLight, aligned: Aligned)
        -> Result<ParkedLight, AlignStackError>;
    /// Stores the reference once no light is fitted to it any more.
    pub(super) fn into_reference(self) -> Result<ParkedLight, AlignStackError>;
}
// pipeline/align_stack_config.rs
pub struct AlignStackConfig {
    pub detection: StarDetectionConfig, pub registration: RegistrationConfig, pub warp: WarpConfig,
    pub stack: StackConfig, pub reference: Reference,
    pub framing: Framing, pub filter: Option<FrameFilter>, pub drizzle: Option<DrizzleConfig>,
}
// pipeline/reference.rs: no longer `Copy`
pub enum Reference { #[default] Auto, Idx(usize), Anchor(Anchor) }
// pipeline/anchor.rs
/// The stars and size of an image outside the run, whose grid the master takes.
pub struct Anchor { stars: Vec<Star>, size: USize2 }
impl Anchor {
    pub const fn new(stars: Vec<Star>, size: USize2) -> Self;
    pub fn of(image: &LinearImage, detection: &StarDetectionConfig) -> Result<Self, InvalidConfigField>;
}
// pipeline/framing.rs
/// Which part of the sky the master shows: the reference's own frame, what every light covers, or what any does.
pub enum Framing { #[default] Reference, Common, Union }
impl Framing { pub(super) fn output(self, reference: USize2, warps: &[&WarpTransform], light: USize2) -> Option<OutputFrame>; }
// registration/resample/output_frame.rs: a field of `Warp`, and what `OutputGrid::new` takes
/// The output's place on the reference's pixel grid, in whole pixels, so an unwarped reference is copied.
pub(crate) struct OutputFrame { pub(crate) origin: IVec2, pub(crate) size: USize2 }
// pipeline/frame_filter.rs
/// Leaves out a light worse than the set's median by more than this many robust σ, on either measure.
pub struct FrameFilter { pub max_score_deviation: Option<f32>, pub max_eccentricity_deviation: Option<f32> }  // Some(3.0) each
impl FrameFilter { pub(super) fn dropped(&self, candidates: &[ReferenceCandidate]) -> Vec<Option<DropReason>>; }
// pipeline/drop_reason.rs: what `FrameRegistration::Dropped`, `Parked::Dropped` and `AllFramesDropped` hold from batch 16 on
pub enum DropReason { Unregistered(RegistrationError), Filtered { measure: FilterMeasure, value: f32, limit: f32 } }
pub enum FilterMeasure { Score, Eccentricity }
// pipeline/calibrated_lights.rs
pub struct LightGroup<'a, P> { pub paths: &'a [P], pub masters: &'a CalibrationMasters }
pub struct CalibratedLights<'a, P> { pub groups: &'a [LightGroup<'a, P>], pub cosmic_ray: Option<&'a CosmicRayConfig> }
// pipeline/error.rs
AllFramesDropped { count: usize, #[source] first: Box<RegistrationError> }      // DropReason from batch 16
Anchor(#[source] RegistrationError),        // no light can register to the anchor's stars
NoCommonArea,                               // Framing::Common over lights that share no pixel
```

- `Alignment::found` returns the first candidate that aligns at least half of the other ranked lights, else the
  one that aligned most, the earlier on a tie. A candidate whose catalog is refused is passed over; when all are, the
  first one's refusal is `AlignStackError::Reference`. Lights register in parallel within a candidate; the token is read between candidates.
- `Reference::Idx` over files keeps its one-pass schedule. The run prepares the reference, makes the
  `ReferenceCatalog` of its stars and the `HeldReference`; each worker then calls `Aligned::of` and `park` on its own light.
- The plan charges the warp and the one-pass stage one resident light more, and `PairFit::heap_bytes` a worker. Their
  normalization stage goes: `found_reference` gives three stages, `named_reference` two.
- The one pass holds for `Reference::Idx` with `Framing::Reference` and no filter; any other choice needs every light measured first.
- Under `Reference::Anchor` each light registers to the anchor, with no trials, and the first ranked light that registers is
  the one the norms are fitted to. `StarGain` pairs two lights through the anchor's stars. `AlignStackResult` keeps the
  reference's index as a field, as no light is then `FrameRegistration::Reference`.
- `Framing` maps each light's border, sampled every 64 px, through its inverse warp. `Common` is the largest rectangle inside
  every light, from the run of columns they share in each row, rounded inward. `Union` is the box around all, rounded outward and cut at one
  reference frame beyond each side, which only a much larger light or a wrong fit passes. The tier of the
  warped lights is then planned from the real size, before any is warped.
- `FrameFilter` runs before `Reference::ranked`, on the same score, from five lights up. Its σ is `1.4826·MAD`, at least 2 % of
  the median score and 0.02 in eccentricity. It never drops a light the caller named. The run takes the filtered lights out before
  the alignment and puts their outcomes back at the end, in input order, as it does the reference's.
- `LightGroup`s number their lights in the order given; `CalibrationReport` sums over them.

### Registration

```rust
// registration/distortion/sip/mod.rs
pub struct SipConfig { pub max_order: SipOrder /* Four */, pub reference_point: Option<DVec2> }
// registration/transform_model.rs
impl Default for TransformModel { /* WithSip(ModelChoice::Auto, SipConfig::default()) */ }
// registration/final_fit/fit_catalogs.rs
impl FitCatalogs {
    /// Fits from `seed`; reopens the radius gate while it admits more pairs, at most `MAX_REOPENINGS` (12) times.
    pub(crate) fn fit(&self, seed: &WarpTransform, model: FitModel, radius: f64) -> Result<FinalFit, FinalFitFailure>;
}
// registration/chance.rs
/// How far a fit's pairs exceed what a random sky would give: `n·KL(k/n ‖ p)`, `p = 1 − exp(−π·r²·ρ)`.
pub(super) struct ChanceTest { pub(super) in_reach: usize, pub(super) radius: f64, pub(super) density: f64 }
impl ChanceTest { const MIN_SCORE: f64 = 40.0; pub(super) fn passes(&self, pairs: usize) -> bool; }
// registration/error.rs: ModelFailure gains
ByChance { pairs: usize, expected: f64 }
// registration/reference_catalog.rs: the catalog gains its own triangles, made once
triangles: ReferenceTriangles
```

### Detection and star measurement

```rust
// star_detection/star_detection_config/filter_config.rs: replaces max_eccentricity, max_roundness
pub eccentricity_floor: f32,                    // 0.866, an axis ratio of 0.5
pub max_eccentricity_deviation: Option<f32>,    // Some(3.0), σ above the brighter half's median
pub max_roundness: f32,                         // 1.0
// star_detection/star_detection_config/fwhm_config.rs: Default
mode: Some(FwhmMode::Auto { fallback: 4.0 })
// star_detection/centroid/clipped_centre.rs
/// The centre of a star with a clipped core: the barycentre of its pixels above half way from the
/// sky to the clip, each weighed by its height there and 1 where saturated.
pub(super) struct ClippedCentre { pub(super) pos: DVec2, pub(super) sigma: f64 }
// star_detection/bg/sky_noise.rs: one field more
pub(crate) correlation: f64,                    // ≥ 1; 1 for a frame never demosaiced
// star_detection/star_detector/stages/prepared_frame/mod.rs and centroid::MeasurePlanes
electrons_per_unit: Option<f64>,                // the config's, else the frame's own
// image/metadata/mosaic_noise.rs: one field more
pub photosite_share: [f32; 3],
// math/lm_controller/mod.rs: LmFit
inverse_hessian: Option<[[f64; N]; N]>          // replaces inverse_hessian_diagonal
// star_detection/centroid/profile_problem.rs: LmModel gains
fn score_covariance(&self, data: FitData<'_>, params: &[f64; N], noise: StarNoise) -> [[f64; N]; N];
```

`DetectionDiagnostics` gains `median_eccentricity: Option<f32>`. The cut is
`min(0.95, max(floor, median + k·σ))`. A saturated star is tested on its SNR alone.

### Calibration, mosaics and noise

```rust
// calibration/defect_map/ring_reference.rs
/// The level of the ring in the dark and in the light, over the photosites both kept.
pub(crate) struct PairedLevels { pub(crate) dark: f64, pub(crate) light: f64 }
impl RingReference {
    pub(crate) fn paired(&mut self, dark: RingFrame<impl Fn(usize) -> f64>, light: RingFrame<impl Fn(usize) -> f64>,
                         mask: &BitBuffer2, cfa: &CfaType, pos: USizeVec2) -> Option<PairedLevels>;
}
// calibration/defect_map/mod.rs: HotPixels gains, chosen on the dark alone
/// Positions in `idxs` of the 16 384 of largest excess.
pub(crate) brightest: Vec<u32>,
// calibration/cosmic_ray/star_gate.rs
/// Keeps a seed that has light on every side: a star, not a hit.
pub(super) struct StarGate<'a> { mosaic: &'a Buffer2<f32>, cfa: CfaType, bgs: PixelBgs<'a> }
impl StarGate<'_> { pub(super) fn is_star(&self, pos: USizeVec2, noise: f32) -> bool; }
// image/cfa/star_balance.rs
/// The gains that give a mosaic's stars equal contrast in its colours, from the light itself.
pub(crate) struct StarBalance { gains: [f32; 3], cells: usize }
impl StarBalance { pub(crate) fn measure(mosaic: &CfaImage) -> Option<Self>; pub(crate) const fn gains(&self) -> [f32; 3]; }
// image/cfa/demosaic/mod.rs
impl Demosaic { pub(crate) const fn bound_reach(self) -> usize; }   // 5, 6, 8 px
// noise/mosaic_sampling.rs: `sigma` is a 3σ-clipped RMS about 0
```

### Drizzle

```rust
// drizzle/drizzle_config.rs
pub struct DrizzleConfig {
    pub sampling: DrizzleSampling, pub fill_value: f32, pub min_weight_fraction: f32,
    pub rejection: Option<BlotRejection>,       // Some(default)
}
// drizzle/blot_rejection.rs
/// How far a pixel may lie from the blotted master `m`: `|x − m| ≤ noise_sigmas·σ(m) + gradient·g`.
pub struct BlotBand { pub noise_sigmas: f32, pub gradient: f32 }        // each finite and ≥ 0
pub struct BlotRejection {
    pub hit: BlotBand,          // 3.5, 1.2
    /// For the 3 × 3 around a hit.
    pub neighbour: BlotBand,    // 3.0, 0.7
}
// drizzle/outlier_mask.rs
pub(crate) struct OutlierMask { rejected: BitBuffer2 }
impl OutlierMask {
    pub(crate) fn of<S: Samples>(frame: &DrizzleFrame<Frame<S>>, clipped: &LinearImage, terms: &FrameTerms,
                                 rejection: BlotRejection) -> Self;
}
// drizzle/drizzle_stage.rs: replaces DrizzleRun's second half
/// One output for all frames, filled a frame at a time after the registered stack.
pub(crate) struct DrizzleStage<'a> { config: &'a DrizzleConfig, clipped: &'a LinearImage, drizzler: Drizzler, sums: OutputSums }
impl<'a> DrizzleStage<'a> {
    /// `quality` is the registered pass's; `output` comes with batch 16, the reference's own size until then.
    pub(crate) fn new(config: &'a DrizzleConfig, clipped: &'a LinearImage, input: PlanarDesc, deposit: Deposit,
                      quality: QualityPlanes, output: OutputFrame) -> Result<Self, DrizzleError>;
    pub(crate) fn add<S: Samples>(&mut self, frame: &DrizzleFrame<Frame<S>>, terms: &FrameTerms) -> Result<(), DrizzleError>;
    /// The planes over `config`'s fill gate, with the report and record of the `registered` product.
    pub(crate) fn finish(self, registered: &StackProduct) -> StackProduct;
}
// drizzle/accumulator/mod.rs: Drizzler and OutputSums
impl Drizzler {
    pub(crate) fn scatter<S: Samples>(&mut self, frame: &DrizzleFrame<Frame<S>>, terms: &FrameTerms,
                                      mask: Option<&OutlierMask>, sums: &mut OutputSums) -> Result<u64, DrizzleError>;
}
// OutputSums gains, each only when its plane is asked for, one a weight plane
variance: Option<ArrayVec<Buffer2<f32>, 3>>, square: Option<ArrayVec<Buffer2<f32>, 3>>, frames: Option<ArrayVec<Buffer2<u32>, 3>>,
// pipeline/align_stack_result.rs
pub struct AlignStackResult { pub product: StackProduct, pub drizzled: Option<StackProduct>, lights: Vec<LightOutcome> }
// stack_product/run_report.rs
pub struct DrizzleReport { pub unconverged_points: u64, pub masked_pixels: u64, pub noise_correlation: Option<f32> }
```

Removed: `FrameQuality::Drizzled`, `DropPlanes`, `FramePlane::DropWeight`, `FrameGate::Drizzled`,
`SetCoverage::PerChannel`, `PerChannelNorms`, `DrizzleConfig::stack`. The four `drizzle_*` entries take
the settings of their registered pass as an argument:

```rust
// drizzle/registered_pass.rs
pub struct RegisteredPass { pub warp: WarpConfig, pub stack: StackConfig }
```

- `OutlierMask::of` samples the clipped master at `WarpTransform::inverse` of each input pixel through the warp's own
  `FrameSampler`, in the channel of the photosite's colour, and takes it back to the frame's units:
  `(m − background)/gain`. `g` is the largest difference to its four neighbours. A pixel the master does not cover is kept.
  A frame that states no gain has no photon term, so the gradient alone protects its stars.
- A norm's background is read where the drop lands, in the reference's coordinates. The reference itself is
  drizzled through the identity.
- A band marks the output pixels a frame reached in a bit row, so `frames` counts a frame once.
- With `drizzle` set, a mosaic light keeps its calibrated mosaic beside its demosaiced form until the stage ends, in
  RAM or in the run's scratch, and the plan charges it. A mono light is its own source and is kept once.

### FITS and product

```rust
// io/fits/fits_load_config.rs: `undeclared_cfa` replaces `unstated_bayer_pattern`
/// The sensor of a file that names no pattern.
pub enum UndeclaredCfa {
    /// Mono, unless its pixels show a mosaic, which is refused.
    #[default] Infer,
    Mono,
    Pattern(Mosaic),
}
// io/fits/decode/phase_levels.rs
/// The medians of the four positions of a 2 × 2 grid, and the mean of their `1.4826·MAD`.
struct PhaseLevels { medians: [f32; 4], sigma: f32 }
impl PhaseLevels { fn measure(plane: &Buffer2<f32>) -> Self; fn shows_mosaic(&self) -> bool; }
// io/fits/error.rs: FitsRefusal, in place of MissingCfaPattern
LooksMosaic { medians: [f32; 4], sigma: f32 },
// io/fits/fits_load_config.rs
pub enum FitsFloatScale { Auto, Normalized { unit: Option<f64> }, FullScale(f64) }
// io/fits/metadata/stated_cfa.rs
pub(super) enum StatedCfa { Absent, Unphased, Bayer(BayerPattern), XTrans(XTransPattern) }
// io/fits/decode/plan.rs: replaces SampleScale's one figure
/// What a stored value is divided by, and what one unit of the result is worth in the source's unit.
struct SampleScale { divisor: f64, scale: f64, origin: ScaleOrigin }
// stack_product/stack_record.rs
pub struct StackRecord {
    pub frame_count: usize, pub total_exposure_s: Option<f64>,
    /// The earliest frame's `DATE-OBS`, as it states it.
    pub start: Option<String>,
    /// The latest `DATE-OBS` plus its exposure, a Modified Julian Date.
    pub end_mjd: Option<f64>,
}
```

`shows_mosaic` is true where the largest and least median differ by more than half of `sigma` and by more than 1 % of
the medians' mean. The second limit spares a mono flat, whose noise is small against the slight unevenness of
its rows and columns. The refusal names `UndeclaredCfa` and the nodes' setting. The pattern's
origin, declared or inferred, stays on `DerivedFacts`, and the run counts the inferred ones.

`StackProduct` gains `record: StackRecord`. Its header's `egain` is `(Σw)²/Σ(w²·k/e)`, `None` when a
frame states no gain or the combine is a median.

### Image ops

```rust
// image_ops/extract_bg/mod.rs: replaces rejection_sigma
pub reject_above: f32 /* 2 */, pub reject_below: f32 /* 4 */, pub iterations: usize /* 20 */
// image_ops/denoise/mod.rs
pub enum Threshold { Hard, Soft, #[default] Bivariate }             // scales 4, k 3, strength 1
// image_ops/color_calibration/color_balance.rs
pub struct ColorBalance { gains: Rgb }                              // finite, > 0, divided by their greatest
impl ColorBalance {
    pub fn checked(gains: Rgb) -> Result<Self, OpError>;  pub fn new(gains: Rgb) -> Self;
    pub fn of_camera(header: &ObservationHeader) -> Option<Self>;
    pub fn apply(&self, image: &mut LinearImage);
}
// image_ops/stretch/mod.rs
pub enum StretchMethod { Auto { curve: AutoStretch, shadow_sigmas: f32, target_bg: f32 }, Asinh { .. }, Ghs { .. } }
```

## Ownership graph

```
AlignStackRun<'a>
├─ borrows AlignStackConfig ─ owns Anchor, when it has one   caller's, for the run
├─ owns Registrar, Combiner, IngestRun
├─ owns Vec<DetectedLight>                                 until each is parked
├─ owns Alignment                                          its Aligned moved into park, one a light
├─ owns ReferenceCatalog                                   in the one-pass schedule, borrowed by every worker
├─ owns StorageTier
├─ owns FrameRegistrar<'run>                               borrowed by every warp worker
│  ├─ borrows AlignStackRun, StorageTier
│  ├─ owns HeldReference ─ owns NewFrame<LinearImage>, StarPhotometry
│  └─ owns WarpScratch ─ PerWorker, one owner a worker
├─ owns [Option<WarpResult>; workers]                      one lent to each worker, `&mut`
└─ owns Vec<ParkedLight> ─ owns StoredFrame ─ owns FrameNorm
   ├─ owns the calibrated mosaic, a StoredImage            only when the run drizzles mosaics
   └─ moves into StoredSet → MeasuredSet → Combined

DrizzleStage<'c>                                           after the combine
├─ borrows DrizzleConfig, Combined::product.image
├─ owns Drizzler, OutputSums                               one for the run
└─ add: borrows one DrizzleFrame and its FrameTerms, owns its OutlierMask for the call

── threads: the one rayon pool. Lights cross by value, everything shared by `&`; counts return by value.
```

Shared ownership in shipped code; no `Rc` or `RefCell` exists.

| Holder | Verdict |
|---|---|
| `Arc<dyn Fn>` progress callback, `progress/progress_callback` | kept: the caller's callback goes to several stages and outlives each |
| `Arc<FlatGain>`, `prepared_flat`, `frame_gain`, `stored_gain` | kept: one plane every calibrated light reads; frames outlive the masters |
| `Mutex<Vec<Arc<FlatGain>>>`, `shared_gains`, `decode_cache` | kept: parallel decodes find each gain once |
| `Arc<Mutex<Shelf>>`, `scratch_pool` | kept: settled in `lumos/AGENTS.md` |
| `Mutex` take-once cells, `ingest/file_set` | kept: one parallel job takes each |
| `OnceLock` facts a frame, `ingest/frame_intake` | kept: one writer each, later frames read them |
| `OnceLock` gain key, `image/flat_gain` | kept: the hash of an immutable plane |
| static `OnceLock` tables, `lanczos_lut`, `pixel_quadrature` | kept: constants |
| atomics, `progress/stage_counter` | kept: live progress |
| atomics, `labeling/union_find` | kept: a union across bands without a lock |
| `AtomicU64`, `frame_store/run_scratch` | kept: unique names of a run's files |
| `AtomicUsize deblended_components`, `stages/detect` | **replaced**: each task returns its count, the loop sums |
| `PerWorker` scratch, eleven places | kept: one owner a worker |

## Call graph

```
AlignStackConfig::calibrate_align_stack_paths(CalibratedLights, &IngestConfig, ProgressMonitor)
      -> Result<AlignStackResult, AlignStackError>                                          pipeline
└─ AlignStackRun::stack(LightSource) -> Result<AlignStackResult, AlignStackError>
   ├─ detect(LightSource) -> Result<DetectedLights, _>              [I/O: decode, park when spilling]
   │  ├─ CalibrationMasters::calibrate(&mut CfaImage) -> Result<CalibrationOutcome, CalibrationError>
   │  │  └─ DarkScale::fit → RingReference::paired(..) -> Option<PairedLevels>
   │  ├─ CosmicRayDetector::reject(&mut CfaImage, &CosmicRayConfig) → StarGate::is_star
   │  ├─ CfaImage::demosaic(..) → StarBalance::measure(&CfaImage) -> Option<StarBalance>
   │  └─ StarDetector::detect(&LinearImage) -> DetectionResult
   ├─ FrameFilter::dropped(&self, &[ReferenceCandidate]) -> Vec<Option<DropReason>>
   ├─ Reference::ranked(&self, &[ReferenceCandidate], usize) -> Vec<usize>
   ├─ Alignment::found(&[DetectedLight], &[usize], &Registrar, &CancelToken) -> Result<Alignment, _>,
   │     under an anchor Alignment::to_anchor(.., &Anchor, ..)
   │  └─ Aligned::of(&ReferenceCatalog, &[Star]) -> Aligned
   │     └─ ReferenceCatalog::register(&[Star]) -> Result<RegistrationResult, RegistrationError>
   │        └─ ModelSearch::fit → FitCatalogs::fit(&WarpTransform, ..) → ChanceTest::passes
   ├─ Framing::output(self, USize2, &[&WarpTransform], USize2) -> Option<OutputFrame>
   ├─ HeldReference::{new, warped}(DetectedLight, ..) → StarPhotometry::measure                   [I/O when parked]
   ├─ FrameRegistrar::park(&self, &mut Option<WarpResult>, usize, DetectedLight, Aligned) -> Result<ParkedLight, _>
   │  ├─ StarPhotometry::measure(&LinearImage, &[Star], f32) → StarGain::of(..) -> Option<_>
   │  ├─ WarpResult::warp_into(&SourceImage, Warp, &WarpScratch)
   │  ├─ PairFit::fit(self, Option<&_>) -> Result<FrameNorm, StackError>
   │  └─ StorageTier::store(..) -> Result<Stored, FrameStoreError>                  [I/O when spilling]
   ├─ FrameRegistrar::into_reference(self) -> Result<ParkedLight, _>                [I/O when spilling]
   ├─ Combiner::combine(StoredSet) -> Result<Combined, StackError>                  [I/O when spilled]
   │  ├─ MeasuredSet::new: fits a frame without a norm, rebases all on the least noisy
   │  └─ row → MedianRows::structure → BatchClip, else the scalar pass → TrailGrowth's second pass
   └─ with `drizzle`: DrizzleStage::new → add a light → finish(self, &StackProduct) -> StackProduct   [I/O: parked lights]
      └─ OutlierMask::of(..) → Drizzler::scatter(&DrizzleFrame, &FrameTerms, Option<&OutlierMask>, &mut OutputSums)

the same, with `Reference::Idx` over files: one pass
├─ prepare and detect the reference → ReferenceCatalog, HeldReference::new
├─ a worker a light: prepare → detect → Aligned::of(&ReferenceCatalog, &[Star]) → FrameRegistrar::park
└─ FrameRegistrar::into_reference → Combiner::combine → DrizzleStage, as above

DrizzleConfig::drizzle_{images,paths,cfa_images,cfa_paths}(frames, RegisteredPass, ..)      drizzle
├─ WarpConfig::warp a frame at scale 1, a mosaic demosaiced for this pass alone
├─ Combiner::combine -> Combined
└─ DrizzleStage as above

StackConfig::stack_{images,paths} -> Result<StackProduct, StackError>                       combine
└─ Combiner::combine, its norms all from PairFit's pixel route
```

## Module layout

```
frame/            + frame_norm.rs
combine/          + combined.rs, pixel_samples.rs (from reducer/)
  normalization/  + star_photometry.rs, star_gain.rs, fit_side.rs, pair_fit.rs, background_match_fit.rs
                  − norm_fit.rs, per_channel_norms.rs, slot_planes.rs, photometric_gain.rs (its seed moves to pair_fit.rs)
  measured_set/   + median_rows.rs
  rejection/      + batch/{mod.rs, sort_network.rs, simd.rs}     − linear_fit_clip_config.rs
  stack_config/   + trail_growth.rs
registration/     + chance.rs
  resample/       + filled_window.rs, output_frame.rs, warp_kernel/phase_table.rs − ringing_clamp/
star_detection/centroid/  + clipped_centre.rs
calibration/cosmic_ray/   + star_gate.rs
calibration/subtraction/  + without_bias (from calibration_masters/)
image/cfa/        + star_balance.rs
io/fits/          + metadata/stated_cfa.rs, decode/phase_levels.rs
stack_product/    + stack_record.rs
drizzle/          + blot_rejection.rs, outlier_mask.rs, registered_pass.rs, drizzle_stage.rs  − drizzle_run.rs
pipeline/         + alignment.rs, anchor.rs, drop_reason.rs, framing.rs, frame_filter.rs
image_ops/color_calibration/  + color_balance.rs
```

The layers of `lumos/AGENTS.md` hold as they are: `frame_norm` sits in `frame` so that `frame_store`
can keep it without importing `combine`; `combine` already comes after `registration` and
`star_detection`, whose matches and stars it reads; `drizzle` comes after `combine` and before
`pipeline`. No new top-level edge points backwards. Two inner cycles go: `rejection` ↔ `reducer` and
`master_build` ↔ `calibration_masters`. The other inner groups are a type and its own entry, and stay.

## Decisions

- **A light's gain comes from matched stars.** The ratio of aperture fluxes, each over 1.75 × its own
  frame's FWHM, as Siril takes the median flux ratio of matched stars for its weights (`siril/src/registration/global.c:287`)
  and SWarp a photometric scale (`swarp/src/field.c:1072`). Refused: the Deming fit, which assumes one
  noise variance where the residual grows with the signal; the pixel median ratio as the main
  route, which still moves with the seeing.
- **The gain's route is chosen a light, and counted.** Refused: one route a set, which lets one sparse
  light take the star gain from all others. The two routes agree within 5 % on the real lights.
- **Each light is fitted to the registration reference alone, over their own overlap**, while both are
  in memory. It is the one frame every light overlaps, as Siril solves overlaps pair by pair
  (`siril/src/stacking/normalization.c`). Refused: the intersection of all frames, which one far light
  empties; a read of the spilled set after registration. The final scale stays the least noisy frame's.
- **The background match is a quadratic.** LSST matches each warp's background to a reference image by their
  binned difference ([MatchBackgroundsTask](https://pipelines.lsst.io/api/lsst.pipe.tasks.matchBackgrounds.MatchBackgroundsTask.html));
  six terms are this review's own. Refused: a mesh, which follows nebulae
  when the gain is a little wrong; one offset, which leaves a turning gradient to the rejection.
- **The reference stays in memory while lights are fitted to it.** One light more in RAM, counted by the plan. Refused:
  fitting to its planes on disk, which reads them once a light; fitting after the last light is parked, which
  reads the whole spilled set again.
- **A fit reads one frame's view, `FitSide`, not a set's.** The reference lies in a `LinearImage`, the light in a
  `WarpResult`, and other sets in `StoredFrame`s; `FrameChunk` already is that view for the combine. Refused: storing a light before its fit.
- **Star photometry covers the whole catalog.** The final fit matches nearly every star anyway, and one index then
  serves both. Refused: measuring matched stars alone, which in one pass needs the reference measured before any match is known.
- **Ringing is floored, not judged by its lobes.** Refused: PixInsight's lobe ratio
  ([interpolation](https://pixinsight.com/doc/docs/InterpolationAlgorithms/InterpolationAlgorithms.html)), which
  lifts star wings by up to 6 % and whose own page says "clamping is not free" and tabulates its flux error; no
  floor, as SWarp (`swarp/src/interpolate.c`) and LSST, which leaves dark rings at clipped stars. The floor's
  form is this review's own.
- **A flagged tap is filled from its neighbours.** *Changes the rule in `flagged_sources.rs`.* A signed
  kernel needs a value at each tap, so LSST interpolates its bad pixels before a warp
  (`ip_isr/python/lsst/ip/isr/isrTask.py:1774`). Dropping stays right for drizzle, where a pixel is one drop.
- **The rejection's band widens with the image's structure**, as DrizCR's tolerance has a derivative
  term (`drizzlepac/drizzlepac/drizCR.py`). Clipping single pixels "will tend to reject pixels in the cores of stars on the
  best-seeing exposures", even at 10σ (Bosch et al. 2018, quoted in [arXiv:2209.09253](https://arxiv.org/abs/2209.09253), §1). Refused: a noise share
  proportional to the signal, IRAF's `snoise`, too small in the wings. Not cured: a few frames sharper than the rest.
- **The batch clip takes pixels of unequal count.** A run with 1 % defects leaves about 3.5 % of a frame's samples out, so of
  30 frames about a third of the pixels keep all, and eight neighbours rarely do (derived). `+∞` padding is how a
  sorting network holds a short lane. Refused: equal counts alone, which sends most real pixels to the scalar pass.
- **3σ for lights**, as Siril (`siril/src/core/settings.c:238`) and ccdproc. Refused: 2.5σ, which costs
  5 % of the exposure at every pixel for a gain where an outlier lies.
- **A saturated sample is a lower bound.** Refused: leaving it out, which picks the frames by their
  value; keeping it always, which spoils a set of mixed exposures.
- **The reference proves itself.** Candidates are tried in order until one aligns half the lights, at
  most five, as Siril (`siril/src/registration/global.c:1312`). Refused: the lowest FWHM alone.
- **One `Aligned` serves both schedules.** The two-pass run gathers them in `Alignment`, a one-pass worker makes its own.
  Refused: a `Reference` case inside it, which could stand at the wrong index; the catalog inside `FrameRegistrar`,
  which registers a second time what the trials already registered.
- **A registration beats chance**, as astrometry.net accepts a match by its odds
  (`astrometry.net/solver/engine.c:673`). Refused: a share of inliers, which a small overlap fails. The limit of 40 is this review's own.
- **SIP orders are raised one at a time from the last fit**, as astrometry.net's `tweak2.c`. Refused: a
  straight fit of the configured order, which extrapolates from the frame's middle.
- **A shape cut is relative to its frame, with a floor.** Siril accepts axis ratios to 0.5
  (`siril/src/core/settings.c:76`). Refused: a fixed 0.8, below which a trailed night has no stars.
- **The FWHM is measured by default**, as every preset does. Its estimate becomes the half-sample mode
  ([Bickel and Frühwirth](https://arxiv.org/abs/math/0505419)), as nebula knots can outnumber stars.
- **The mosaic's noise is a clipped RMS**, as Siril's (`siril/src/algos/quantize.c:1201`). Refused: a
  MAD, which on integers moves in steps of one ADU.
- **A mosaic is balanced by its own stars before a demosaic**, the header's balance second. Refused: the
  header alone, which FITS cameras do not write and a camera's setting changes. Siril does not balance;
  this goes past it.
- **Drizzle follows the registered stack**, takes its norms, weights and clipped master, and rejects on the
  input grid, as DrizzlePac and [PixInsight](https://www.pixinsight.com/developer/pcl/doc/html/classpcl_1_1DrizzleData.html).
  Chosen by the owner. Refused: `Resample::{Warp, Drizzle}` in `.notes/TODO.md`, where drizzle takes the warp's place and
  norms and rejection see drizzled samples; Siril does so and has the same loss; drizzle for callers with warps in hand alone.
- **A colour set drizzles only when asked** (chosen by the owner): `drizzle: Some(..)`, or in the editor a reader of the node's
  drizzled output, as the node computes its coverage and weight planes on demand. Siril (`-drizzle`) and DSS leave it to the
  user. Refused: whenever the dither gives five samples of each colour, a master whose look changes with the
  number of frames; always, which leaves holes in small sets.
- **Lens distortion is corrected by default, once the ladder lands** (chosen by the owner). The GRIC tries the plain models beside it and took
  no correction in 180 synthetic pairs without a lens. Refused: off, as Siril and PixInsight, whose guide says to avoid it "unless it is really
  necessary" ([distortion](https://www.pixinsight.com/tutorials/sa-distortion/index.html)): there it is no choice a score can turn down; off with a warning, which asks for a second run.
- **An anchor is a case of `Reference`**, so a named light and an outside grid cannot both be asked for. `Reference` loses `Copy`,
  which one `match` relies on. As Siril's `-extref=` (`siril/src/core/command.c:11014`). Refused: an optional argument of every entry point; an `Arc`.
- **An output frame starts on a whole pixel** of the reference's grid. Refused: a fractional origin, which would interpolate the one
  frame that needs none.
- **The filter is off by default and one-sided.** Siril offers the same measures (`siril/src/core/command.c:11144`), also off. Refused: a weight
  by sharpness as the default, which costs extended sources 3 to 8 % of their SNR.
- **The reference's plate solution stays dropped.** A second solve costs seconds; a carried one is a value that demosaic, framing and
  drizzle must each move.
- **The ops after the stack get repairs and `ColorBalance` alone.** Refused for now: photometric colour calibration, which
  needs a star catalogue the program does not have.
- **A drizzle's sums hold no count that can overflow or that nobody asked for**: `u32` frames, each plane an `Option`. Refused: `u16`,
  which needs a refusal past 65 535 lights.
- **A stack ends at `MJD-END`**, which the FITS standard defines beside `DATE-OBS` and which is a sum of numbers. Refused: `DATE-END`,
  which needs a calendar written by hand, as `fits-well` turns a date into a Julian day and not back.
- **A file that names no pattern is mono unless its pixels show a mosaic** (chosen by the owner). Siril takes it as
  mono (`siril/src/algos/demosaicing.c:387`); the check on the pixels and its limits are this review's own, to be measured
  before they ship. Refused: mono with a warning alone, which gives a colour camera a grey master; a refusal by
  default, which shuts out every mono camera. Not caught: a sky too dark to tell the colours apart, and X-Trans, whose
  2 × 2 positions hold nearly equal shares of green.
- **A dark's scale is fitted on its 16 384 brightest hot pixels.** Their error is 0.12 % and the
  threshold selects them least. Refused: an even stride, three times the scatter; all, fifteen times the work.
- **Denoise takes one measured ratio for its coarser layers.** Refused: a σ a layer, which counts nebula
  as noise, up to 12 times too high. The rule is this review's own; the shrink is Siril's BiShrink.

### Decisions of `lumos/AGENTS.md` this changes

Each is rewritten there by the batch named.

- *The norms' reference is the frame least noisy once normalized*: still the final scale; each light is first fitted to the registration reference (8).
- *`Combine` is three cases*: `RejectedMean` gains `trails` (10).
- *A position σ the catalogs miss is an excess variance*: the same condition in closed form, `max(0, median(d²/(2 ln 2) − v))`, as `d²/(v + e) > 2 ln 2` exactly when `d²/(2 ln 2) − v > e` (4).
- *`Auto` under SIP*: its orders start at 2, each from the last fit (9).
- *A dark-scale fit replaces the exposure ratio*: the same rule, its error in the sandwich form (7).
- The doc of `flagged_sources.rs`: an excluded tap is filled, not dropped (2).

# Plan

Most effect on the master first. A batch names the ones it needs. Every batch ends green; one that moves snapshots says so.
Whoever finishes an item deletes it, and a decision
above moves to `lumos/AGENTS.md` with the batch that makes it true.

## Batch 1: the combine's wrong values, on today's structure

`combine/{normalization, rejection, reducer, measured_set, stack_config}`, `lens/src/astro/config`. Moves every stack snapshot.

- [ ] `normalization/photometric_gain.rs`: the Deming fit moves a sound seed by up to 34 %. Return the seed when `MIN_LEVER_PAIRS`
  pairs exist, else gain 1; delete the fit and its error. Tests: 100 stars, equal exposures, 12 seeds: every gain within 5 % of 1 (today 0.41–1.33); a
  blank field: exactly 1; a real-data test holding each gain within 5 % of the star ratio.
- [ ] `norm_fit.rs:72-115`: one far-off frame empties every frame's sample. `PairFit` over `FitSide` fits each frame to the set's reference over their own overlap;
  `NoCommonCoverage { idx }` names the frame that shares nothing. Drizzled sets keep `PerChannelNorms` until batch 12. Test: A covers the left 40 %, B the right 40 %, gains 1/2 and 1/4: exactly 1, 2, 4.
- [ ] `measured_set/sample/mod.rs:121-160`: saturated samples left out bias a core by up to −31 % and unflag it. Apply the lower-bound rule.
  Tests: 0.90 × 6 and 1.0 × 4 saturated → 0.94, flagged; 2.0 × 5 and 1.0 × 5 saturated → 2.0, unflagged; `measured_set/tests.rs:571` pins the old rule and becomes 0.475, flagged.
- [ ] `rejection/mod.rs:97`: three darks stack as a plain mean, so one hit enters the master. `SmallN::median_below(4)` for Winsorized; a trim takes at least one sample from each end
  asked for a share, from three samples up. Tests: {1, 1, 100} → 1 with the fallback counted; trim 10 % of {1, 1, 1, 1, 100} → 1.
- [ ] `stack_config/mod.rs`: `LIGHT_SIGMA` and `SigmaClipConfig::DEFAULT` to 3.0.
- [ ] `StackConfig::flat`: flats below eight frames take the median, 1.4 times the variance. Use `Combine::winsorized(3.0)`.
- [ ] `small_n` returns `None` for `SigmaClip` with `CcdModel`, which measures no spread; its floor of survivors is then 2 at three frames.
- [ ] `rejection/mod.rs:137`: a trim's dispersion is 37–45 % low. State the trimmed mean's own variance. Test: within 2 % of a Monte-Carlo variance at N = 50.
- [ ] Delete `Rejection::LinearFit`: it is sigma clip about another centre. No node offers it.
- [ ] `CombineReport` gains `rejected_low` and `rejected_high`. Test: ten samples with one at ±50σ each → 1 and 1.
- [ ] `normalization/mod.rs:222` and `registration/model_search.rs:179`: `min_by` with `total_cmp` for the two hand-written minima.

## Batch 2: the warp

`registration/resample`, `combine/{pixel_coverage, frame_read}`, `lens/src/astro/config`. Moves every registered snapshot.

- [ ] `ringing_clamp/mod.rs:58`: the clamp adds up to 6 % flux to faint-sky stars. `WarpConfig::ringing` with the floor; delete the clamp and its types.
  Tests: `warp(a·f + b) = a·warp(f) + b` within rounding for a in {0.01, 1, 100}, b in {0, 1}; FWHM 2.5 at sky 0 and a tenth of the peak: flux within 0.05 %; a clipped star never reads below the sky.
- [ ] `flagged_sources.rs`, `tap_window.rs`: a dropped tap costs 3 to 15 % of a star's peak. `FilledWindow` in the masked path. Tests: a
  quadratic field with one flagged pixel equals the unflagged result; a flagged NaN never enters.
- [ ] `pixel_coverage.rs:24`: a guess enters at full weight. Add `WELL_SUPPORTED`, left out through `leave_out_flagged`. Tests: five frames, one at coverage 0.5: left out; three: kept.
- [ ] `warp_kernel/mod.rs`: 32 table reads and six reductions a pixel depend on the phase alone. `PhaseTable`, once a warp, for speed alone: last in this batch, and kept only if a whole run gains. The prototype was 1.3 to 2.1 times faster on one thread, but on four threads it was twice as fast at 45°, within 14 % near 0°, 90° and 180°, and up to 10 % slower on a warp with scale 1.05. In a whole run it used memory without bound and never finished, cause not found, so its gain there is unknown. Build the table once an owner, assert its size, and measure under a memory limit. The bit-identity tests of each tier extend to it.
- [ ] `frame_sampler/mod.rs:180` pass `SampleMethod`, not a struct of it; one `LANE_IDX`; `SourcePos::clamped_to_centers`' doc names its real caller.

## Batch 3: the run chooses well and says what it did

`pipeline`, `lens/src/astro/nodes`. Needs nothing.

- [ ] `pipeline/reference.rs:37`: two sharp strays of twelve lights become the whole stack, returned as a success. `Alignment::found`, `Aligned::of` in both schedules; `park` takes an `Aligned` and stores the reference at once, as today. Tests: one and two strays in ten: reference among
  the ten, strays dropped; 5 and 5: the sharper group; `Idx` of a stray still anchors on it.
- [ ] `pipeline/reference.rs:41`: the score ignores the star count. `Reference::ranked` replaces `select`. Tests: (100, 3.0), (60, 2.9) → first; (100, 3.0), (98, 2.8) → second; (100, 3.0), (49, 1.0) → first.
- [ ] `align_stack_run.rs:185`: the reference is chosen by all stars and refused by its unsaturated ones. Count `usable` with `check_catalog`'s own rule.
- [ ] `lens/src/astro/nodes/stacking.rs:85`: dropped lights and the whole `RunReport` are thrown away. One line of counts and reference, one warning naming each dropped light with its error
  chain, one a non-zero calibration group. Test: three lights, one blank: one warning with its file name.
- [ ] `AllFramesDropped` keeps the first reason as its source; a dropped light logs at `warn`.
- [ ] Docs: `RegistrationConfig::wide_scale` says the default limits rotation; `Coverage`'s port says it counts frames.

## Batch 4: registration's gates

`registration`. Needs nothing; its first item before any gate is opened.

- [ ] `model_search.rs:229`: unrelated skies register, 13 of 200 at 2000 stars. `ChanceTest` after the fit. Tests: two random skies of 2000 stars refused; 17 % overlap and 8 shared of 12 stars register.
- [ ] `reference_catalog.rs:100`: a shallow light shares few triangles with a deep reference. Form both sides from the brightest `min(max_stars, n_ref, n_target)`. Test: 150 stars against their 20 brightest.
- [ ] `prepared_pair.rs:93`: eight votes are asked before the fit recovers pairs. Gate votes at `min_points`, the fit at `min_matches`. Test: a fixed field of eight shared stars.
- [ ] `fit_catalogs.rs:22,134`: constants of a one-dimensional residual. `CAUCHY_TUNING` 4.0, the gate at `CHI2_999_2DOF`.
- [ ] `fit_catalogs.rs:248`: 65 medians a pass for a closed form. `max(0, median(d²/(2 ln 2) − v))`; delete the bisection.
- [ ] `fit_catalogs.rs:30`: converge to 1e-4 px, not 1e-9: 60 % fewer passes, the warp moved by 2e-5 px. A registration of 1000 stars goes from 16 to 10 ms with the item above; ten lights spend 0.05 s here in a run of 27 s, so it counts for thousands of stars.
- [ ] `triangle/triangle_config.rs:67`: tolerance 0.005, as candidates grow with its square; the reference's triangles are made once, in `ReferenceCatalog`. `precise_wide_field` says tighter and sets 0.02. Triangles and votes: 6.9 → 4.0 ms at 1000 stars; the kept triangles are not measured.
- [ ] `registration_result/mod.rs:6`: one summary line, not two.

## Batch 5: FITS and raster intake

`io`, `image/metadata`, `lens/src/astro`. Changes the decode key, so caches rebuild.

- [ ] `io/fits/metadata/mod.rs:369`: a mono camera's frames are refused. `UndeclaredCfa`, the pattern's origin on `DerivedFacts`, an inferred mono master taking its light's pattern with a warning. Tests: no
  `BAYERPAT` → mono; `'TRUE'` with `Infer` or `Mono` → `UnstatedBayerPhase`; a declared mono master under an RGGB light: refused; an inferred mono light under an RGGB flat: refused. The mono pipeline tests write no `CFATYPE`.
- [ ] `PhaseLevels` in the CFA decode of a file that names no pattern. Tests: a sky of 25, 50, 50, 25 over a pedestal of 1000, σ 7 → 25 apart against limits of 3.5 and 10.4: `LooksMosaic`, with `Mono` → mono; its bias and dark → mono; a mono
  flat at 30 000 whose odd columns read 0.5 % higher → 150 against 300: mono. Before it ships, run it over frames of a real mono camera; the bundled data has none.
- [ ] `Stack Lights` and `Build Masters` take a "Sensor" setting: `Auto`, `Mono` and the four Bayer patterns.
- [ ] `io/fits/metadata/mod.rs:437`: `INVALID`, `NONE`, blank and 36-letter patterns are refused. `StatedCfa`, table-tested, with Siril's flips.
- [ ] `decode/plan.rs:186`: a `[0, 1]` master is refused, and `FullScale` makes it subtract nothing. Split `SampleScale`; `Normalized { unit }`; refuse `FullScale` on samples already divided. Test: light 2148, 3048, 12048, 2048 over a
  bias of 2048 → 100, 1000, 10000, 0.
- [ ] `io/raster.rs:28`: a raster is refused by the memory free at that moment, against `lumos/AGENTS.md`. Decode without a cap.
- [ ] `image_metadata.rs:19`: electrons a unit ignore `BUNIT` and miss a float ADU frame. Tests: `EGAIN` 2: `adu` 131070, `electron` 65535, float ADU 131070.
- [ ] `derived_facts.rs:137`: 14-bit data in 16 bits never flags saturation. Take a level near `2^b − 1` that eight samples share. Tests: 20 pixels at 16383 flag; one does not; a frame peaking at 9000 does not.
- [ ] `domain_keywords.rs:19`: `PEDESTAL` is ignored. Subtract its magnitude at decode, never from a lumos file. Test: 1100 with ±100 → 1000/65535.
- [ ] `io/fits/metadata/mod.rs:85`: `FLENGTH` is metres. Test: 0.8 → 800.
- [ ] `io/fits/error.rs:532`: the message names `FitsLoadOptions`; it is `FitsLoadConfig`.
- [ ] `lens/src/astro/nodes/io.rs:16`: the nodes take camera RAW alone. `CFA_EXTENSIONS` beside `RAW_EXTENSIONS`, a file kind "Astro Frames" with a new id. Tests: it takes `a.fits`, `a.fit.fz`, `a.raf`, not `a.png`; a run over three mono FITS.
- [ ] `frame/frame_stats/mod.rs:213`: each frame copies a plane for its median. `RadixMedian`, 96 MB less a frame in flight at 24 MP.

## Batch 6: detection and star measurement

`star_detection`, `math/lm_controller`, `image/metadata/mosaic_noise.rs`, `lens/src/astro/config`. Moves detection snapshots.

- [ ] `centroid/mod.rs:96`: the brightest stars are dropped or several pixels off. `ClippedCentre` for a region with a saturated pixel, tested on SNR alone. Tests: the clipped rows of the research file: 100 of 100
  kept and flagged, median error under 0.06 px; `check()` asks for one report, not at most one.
- [ ] `filter_config.rs:26`: a trailed light loses its stars. The relative cut and roundness 1. The FWHM pass takes the same floor; diagnostics state the median eccentricity. Tests: eccentricity 0.6, 0.7, 0.8: all kept; a pair at 0.7 registers within 0.005 px.
  This does not sharpen the bundled master; it keeps other nights usable.
- [ ] `fwhm_config.rs:48`: `Auto` by default. The node's `expected_fwhm` gains `measure_fwhm: bool` beside it, on: `Auto { fallback }`, off: `Fixed`; `max_eccentricity` becomes `eccentricity_floor`; `stages/fwhm/mod.rs:113`: the half-sample mode in log FWHM, from the 1000 brightest. Tests: FWHM 2, 8, 11 within 1 %; 100 stars at 3.5 with 150 knots at 9–14 → 3.5 ± 0.1.
- [ ] `measurement_config.rs:64`: the frame's gain never arrives. `PreparedFrame::electrons_per_unit`, over `Σw²` for combined channels. Tests: egain 1.5 at 65535 → 98302.5; three equal weights → 294907.5; the config wins.
- [ ] `centroid/mod.rs:130`: correlated pixels counted as independent. `SkyNoise::correlation = √(Σw²σ²/f)/σ_plane`. Tests: Bayer 1.05409 and X-Trans 1.09545 of the photosite σ; mono 1.
- [ ] `stages/detect/mod.rs:195`: a bright star is dropped by its box. Test its peak against the margin, by default the stamp radius. Test: flux 3 and 30 at 20 px: both kept.
- [ ] `measure_grid.rs:13`: a 15 px stamp cuts stars wider than 8.6 px. Derive 35 from `MAX_FWHM`; the metrics' array becomes a worker's buffer.
- [ ] `stages/prepared_frame/mod.rs:168`: 21 800 stars are fitted for 346. Photometry and the SNR cut first, the profile fit for survivors. Test: the catalog of a 30 000-star field does not change.
- [ ] `gaussian_fit`, `moffat_fit`: σ wrong up to five times. Sandwich covariance. Test: photon noise at SNR 200, Gaussian and β 3.5: mean variance within 9.5 % of the mean square error.
- [ ] `circular_aperture.rs:17`: exact overlap for pixels wholly in or out. Return 1 or 0 first. 1.6 times faster at FWHM 2.5 and 4, 2.3 at 8.5.
- [ ] `profile_problem.rs:10`: `PIXEL_MEAN_TOLERANCE` 1e-4 and a vector reweighting pass. The tolerance alone makes a fit 1.4 to 2.4 times faster and moves no star by more than 2e-4 px; the vector pass is not measured.
- [ ] `stages/detect/mod.rs:134`: sum returned counts, no shared atomic.
- [ ] Docs of `measurement_config.rs:11-22`, `star.rs:32`, `measure_grid.rs:72`, `centroid/tests/basic.rs`: errors, times and window as measured. `the_position_sigma_matches_the_scatter` becomes a table over profile, noise and method, one row demosaiced.

## Batch 7: calibration and mosaic noise

`calibration`, `noise`. Moves master snapshots, and so keys masters anew.

- [ ] `defect_map/mod.rs:457`: dead columns and blocks vouch for each other and are divided by the flat's floor. Screen with `ColorMesh`, confirm with `RingReference`. Tests: columns 1 to 8 wide and blocks to 14 × 14 on mono, Bayer and X-Trans: all found, none else; a hard vignette. On 24 MP: 236 → 36 ms mono, 420 → 84 Bayer, 453 → 83 X-Trans.
- [ ] `noise/mosaic_sampling.rs:180`: σ moves in steps of 1.05 ADU, so weights are off by up to 3 times. The clipped RMS. Test: σ 1.3, 1.6, 2.3, 3.5 on integers → `√(σ² + 1/12)` within 1.5 %. Tile σ of `ClippedStats` on integer mono frames has the same step: raise it to the quantization σ.
- [ ] `calibration/dark_scale.rs`: the light's ring keeps warm pixels the dark's drops, so the scale reads 1 to 4 % low. `RingReference::paired`. Test: 20 % hot pixels, truth 1: within 0.01.
- [ ] `calibration/dark_scale.rs`, `HotPixels::brightest`: fit those alone; the sandwich error. Test: pairs (11, 9), light 20, slope 2 → 0.14213. Today's fit of 240 000 takes 58 ms a light on Bayer and 96 on mono; the shorter one is not measured.
- [ ] `DefectMap::correct` repairs on one thread. Gather in parallel, then write; the result is the same bits. 240 000 defects: 16 → 3 ms a light.
- [ ] `CalibrationReport`: the masters' share of a light's variance, a colour; `inverse_variance`'s doc says undithered lights share it.

## Batch 8: gains from stars, fitted in memory

`frame/frame_norm.rs`, `combine/normalization`, `frame_store`, `pipeline/frame_registrar.rs`, `combine/measured_set/row_gather.rs`. Needs 1, 3 and 6.

- [ ] `StarPhotometry`, `StarGain` in `FrameRegistrar::park`. Tests: FWHM 3.0 and 4.2 at transparency 0.7 → 1.4286 within 1 % (today 2.07); channels at 1, 0.8, 0.6 → 1, 1.25, 1.667.
- [ ] `HeldReference`: `park` fits each light against it by `PairFit`, `into_reference` stores it, and `light_shape.rs` plans both. A spilled run then reads 96 GB less at 200 lights of 24 MP. Test: a spilled and a resident run give equal norms, bit for bit.
- [ ] `BackgroundMatch::Quadratic` in the fit and in the gather's kernel. Tests: planes `0.1` and `0.1 + 0.01u − 0.02v` → (0, −0.01, 0.02, 0, 0, 0) within 1e-6; a gradient of 10 % turning through 20 frames: corner noise under 1.10.
- [ ] `CombineReport` counts `pixel_gain_frames` and `assumed_gain_frames`.
- [ ] `Weighting::PointSource`, off by default; `UnknownFwhm` for a frame no detection measured. Test: equal noise at FWHM 2 and 4 → 2 to 1.

## Batch 9: lens distortion

`registration/{final_fit, model_search, distortion/sip, transform_model}`. Needs 4.

- [ ] `fit_catalogs.rs:167`: a SIP fit loses the corners, 4 to 150 px off at an RMS of 0.25. Seed from a warp, reopen the gate, raise the order from the last fit. Tests: the two scenes of the research file: under 0.2 px and 98 % of the pairs.
- [ ] `SipConfig::max_order`; `Auto` tries order 2 up. Tests: a 40 px lens with a 30 px dither takes order 2; no lens takes none.
- [ ] About 150 stars with a strong quintic lens read 1.04 px on the ladder against 0.87 plain: try the GRIC's union from the radius gate, which nobody has measured.
- [ ] Last, the default becomes `WithSip(Auto, ..)`, in `TransformModel` and in the node. Tests: a default run over a 40 px lens with a 30 px dither: corners under 0.1 px; without a lens the warps equal the plain ones, bit for bit.

## Batch 10: rejection that knows structure

`combine/{rejection, measured_set}`. Needs 1 and 8.

- [ ] Structure term: `MedianRows`, rows in bands, one halo row a chunk, `Pass::tolerance_floor`. Tests: 30 noiseless frames of FWHM 3 ± 10 % keep every sample at 1 and not at 0; a 50σ hit on flat sky is cut; a constant field gives 0.
- [ ] `Robust` by each sample's own σ. Tests: a 6σ hit in a precise frame is cut and −6 in a noisy one stays; with equal σ the survivors are today's.
- [ ] `BatchClip`: sort, clip and sum eight pixels at once, short lanes padded. One thread, sort to sums, equal counts: 5 to 6 times faster at 10 and 20 frames, 3.7 at 30 to 100, 3.2 at 300 and 500; unequal counts are not measured. Tests: survivors equal the scalar ones on every tier, at every mix of counts, ties and special values included.
- [ ] `TrailGrowth`, off by default. Tests: a 20σ trail in one of 20 frames leaves under 0.03 σ_master at 3–5 px; a star-shaped blob grows nothing.

## Batch 11: mosaics

`image/cfa`, `stack_product`, `io/raw/quality_report.rs`. Moves demosaic snapshots.

- [ ] `cfa_image.rs:220`: gains of 1 make red and blue star flux 10 to 60 % wrong. `StarBalance`, medians over 128 px tiles. Tests: response 0.5, 1, 0.5 at FWHM 2: red within 2 % (today +23 and +26 %); a starless frame takes the header's.
- [ ] `cfa_image.rs:256`: saturation spreads to 21 × 21 px. `Demosaic::bound_reach` for carried flags, `support` for no data. Test: past the reach a clipped frame differs by less than 0.1σ rms.
- [ ] `rcd/tile.rs`: the ratio step adds noise on a sky below one σ. A pedestal `max(0, 3s − b)` in the view. Tests: sky 0: green under 0.87σ; sky 5σ: the same bits as today.
- [ ] `aperture_variance_ratio` in the report and the header. Tests: RGGB 4, 2, 4; X-Trans 4.5, 1.8, 4.5.
- [ ] `quality_report.rs:87` looks in a folder that does not exist.

## Batch 12: drizzle after the stack

`drizzle`, `combine`, `frame`, `frame_store`, `pipeline`. Needs 3, 8 and 11.

- [ ] `Combiner::combine` returns `Combined`. `DrizzleStage`, `OutlierMask`, `BlotRejection`; one `OutputSums` for the run, 3.6 GB once in place of 3.6 GB a light. Remove the types named above. Tests: 12 clean frames at FWHM 1.5: flux within 0.05 % of
  no rejection (today −1.87 %); true gains 0.8, 1, 1.25 on Bayer: within 1 %; a hit just above the band is masked, just below is not.
- [ ] `AlignStackConfig::drizzle`: each calibrated light is parked and drizzled after the combine, a mosaic by colour. The registered product comes back beside it. `Stack Lights` gains a "Drizzled" output, whose reader turns the stage on, and an input for scale and drop size. Tests: RAW lights through the run against the same warps by hand; Hα-only stars over 30 dithers within 1 %.
- [ ] `output_band.rs`: a drop at pixfrac < 1 maps four corners of its own. Where the map is not affine, shrink the shared lattice's: 1.9 times faster with SIP. An affine map keeps its own corners, as the lattice makes it 15 to 30 % slower. Test: corners within 1e-9 px of the direct ones for an affine map.
- [ ] `drop_quad/mod.rs`: eight overlaps at once, kept only if the whole scatter gains. Not measured.
- [ ] `DrizzleReport::noise_correlation`. Tests: (scale, pixfrac) (2, 0.8) → 2.0211; (1, 1) → 1.5; (1, 0.5) → 1.2.
- [ ] Delete the doc of `drizzle_config.rs:100-106`: that failure no longer exists. Drop the item from `.notes/TODO.md`.

Until this lands, `DrizzleConfig::default()` with `Combine::winsorized(3.0)` halves the loss.

## Batch 13: ops after the stack

`image_ops`, `lens/src/astro`. Needs nothing.

- [ ] `stretch/mod.rs:49`: `AutoStf` refuses a deep master. Delete both midtones limits. Test: median 0.01, σ 3e-6 → median 0.25.
- [ ] `extract_bg/mod.rs:136`: the fit subtracts nebula. Judge every tile again each pass, +2σ and −4σ, 20 passes. Test: a 20σ blob off centre: within 0.15σ rms.
- [ ] `denoise/mod.rs`: `Bivariate`, and ρ measured on layer 1 for the coarser ones. Tests: white noise → 1 ± 0.02; a 100σ star keeps its peak within 0.3σ.
- [ ] `stretch/mod.rs:141`: black from the channels' own medians and σ. Test: at most 0.4 % zeros a channel.
- [ ] `neutralize_bg.rs`: a red nebula takes red from the sky. The darkest quarter of common tiles. Test: 10σ nebula of radius 0.15 → within 0.15σ.
- [ ] `ColorBalance` and its node; the order is background, balance, neutralize.
- [ ] `StretchMethod::Auto { curve, .. }`; `VectorTone` for the MTF and the identity, `ToneCurve` for tests alone.
- [ ] `ml/backend/mod.rs`: a Hann window, 17–20 % less error at no cost. `ml_denoise.rs:3`: these models take a display image; GraXpert's take a linear one.
- [ ] `Scnr` keeps lightness by default. Test: (0.3, 0.5, 0.3) → 0.443 each.

## Batch 14: cosmic rays

`calibration/cosmic_ray`, `lens/src/astro/nodes/stacking.rs`. Needs 7.

- [ ] `bayer.rs`, `masks.rs:57`: the pass erases star cores at FWHM 2.5. `StarGate` on seeds, never on growth; each pass does all four phases before the next. Tests: `bayer_tight_star_eaten_is_a_known_limitation` turns over; FWHM 2.5 white at most 0.5 %; hits of 3 × 3 and 4 × 4 whole.
- [ ] `mono.rs:180`: medians of the whole frame for under 6 % of its pixels. Compute the fine structure at candidates, the rest where `L⁺` allows one. Typical light: 10 times faster on mono, 6 on Bayer; dense field: 6 and 3.9. Test: today's full pass as the reference.
- [ ] Then the node offers the pass.

## Batch 15: what a master states

`combine/measured_set`, `stack_product`. Needs 1.

- [ ] A master states one frame's `EGAIN`, N times too low. The effective gain, as SWarp's (`swarp/src/coadd.c:447`). Tests: 16 × 0.8 → 12.8; weights 1 and 3 at gain 1 → 1.6; one frame without → `None`.
- [ ] `StackRecord` as `STACKCNT`, `LIVETIME`, `DATE-OBS`, `MJD-END`; counts add when masters are stacked. Test: 60, 60, 61 s → 3 and 181 s; with 60 s more → 4 and 241 s.

## Batch 16: wider runs

`pipeline`, `registration/resample`, `lens/src/astro`. Needs 8 and 12. The items stand alone but for the second, which needs the first.

- [ ] `OutputFrame` in `Warp`, `WarpResult::new` and `OutputGrid`: the output's size no longer has to be the source's. Test: an origin of (−3, 2) equals the plain warp moved by whole pixels, bit for bit.
- [ ] `Reference::Anchor`, so masters of several filters share a grid; `Stack Lights` gains an "Align To" image input, refused beside a reference index. Tests: two filter sets on one anchor put their brightest star within 0.05 px; an anchor
  of another size gives a master of that size; a gain through the anchor's stars equals the direct one. A node that merges mono masters into colour goes to `.notes/TODO.md`.
- [ ] `Framing`. Tests: shifts (0, 0), (10, 0), (0, −6) on 100 × 80: `Union` 110 × 86, `Common` 90 × 74, `Reference` 100 × 80; a fit scaled by 5 stays inside three frames a side; two lights that share nothing: `NoCommonArea`. Drop "stacking frames" from `.notes/TODO.md`.
- [ ] `LightGroup`: nights with their own masters in one run. A `Light Set` node joins lights, masters and an optional further set; `Stack Lights` takes one as "Other Nights". Test: flats of 1.0 and 0.5 equal the lights calibrated beforehand, bit for bit.
- [ ] `FrameFilter` and `DropReason`, off by default, a setting of the node. Tests: FWHM 3.0, 3.1, 2.9, 3.0, 6.0 at 3 → median 3.0, σ 0.148, limit 3.44: the last goes, with its value and limit; five equal lights: none; the named light: never.

## Batch 17: structure

- [ ] `SigmaThreshold`, `XTransPattern`: `checked` returns the error, `new` panics on it.
- [ ] `From<Cancelled>` for `CalibrationError` and `MasterBuildError`, then `Cancelled::check(..)?` at the 14 hand-written tests.
- [ ] `io/raw/unpacked_raw.rs:46`: eight loose fields are an `ObservationHeader`.
- [ ] `math::statistics::float::{signed_key, from_signed_key}` in place of the copy in `cosmic_ray/mono.rs:406`.
- [ ] Move `pixel_samples` to `combine/` and `without_bias` to `calibration/subtraction`.
- [ ] Seven tests of debug contracts fail where debug assertions are off; mark them `#[cfg(debug_assertions)]` as five others are: `bg_mesh/tests.rs`, `bit_buffer2/dilation/tests.rs:126`, `defect_map/tests.rs:755`, `tps/tests.rs:210`, `transform/tests.rs:347`, `convolution/tests/mod.rs:83,89`.
- [ ] Split about 25 compound asserts whose halves can fail apart, first those without a message: `null_policy.rs:188`, `pixel_flags.rs:277,443`, `clipped_stats.rs:130,171`.
- [ ] `LumosFormat { name, version }` stamps and checks the six FITS writers; `NeutralizeBg::apply` takes `&self`; `noise`'s `Samples` takes a qualified name; `map_at_most` is `map`; `MlDenoise` and `RemoveStars` share one private struct; `drizzle_run.rs:107` borrows its context; `io/fits/cfa/mod.rs:67` passes no image type.

# Not covered

No master of another program was compared. Real data is one X-Trans set with steady seeing, no strong
gradient and no cooled sensor; the synthetic sizes of the other findings may differ on a given camera. x86 was not
measured. The proposals were measured one at a time, not together.
