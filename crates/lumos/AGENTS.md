# Lumos

Astronomical stacking pipeline: **load / decode (RAW, FITS) → calibrate →
detect stars → register → combine (stack or drizzle)**, then an optional
non-linear **stretch**, strictly after all linear-domain work. CPU only:
vector kernels written once over the `simd` crate's `Isa` (AVX2+FMA, NEON, a
portable fallback) and rayon. Pixels are **planar** f32, one plane per
channel, normalized to `[0, 1]`.

## Scope

The **most precise and the fastest** stacking pipeline, growing toward a
**science data product**: the linear master plus per-pixel quality planes
(coverage, weight, variance) a downstream tool measures it with — photometry,
source extraction, error bars.

- **The stacked master comes first.** A science extra must stay simple and
  ride on data the pipeline already computes. Machinery that serves neither
  the image nor its measurement is removed, not carried.
- **Thin-plate-spline distortion stays**, even without a production caller.
- **Precision outranks speed.** Never trade the stacked result's accuracy for
  throughput.
- **No photometric color calibration**: it needs a star catalogue the program
  does not hold. `ColorBalance` scales the channels by the camera's setting or
  by gains its caller states.

## Layers

```
error, fnv1a, math, memory, progress, recycled, scratch_pool, unsafe_send_ptr
← bit_buffer2, config_field
← image ← noise ← frame ← io
← bg_mesh, frame_store, stack_product
← image_ops, ingest, star_detection
← registration ← combine
← calibration, drizzle
← pipeline
```

- **A module imports only the layers before it**, and none of its own, so each is read, tested and
  changed apart, as scenarium's do. `internals::module_order` holds it, by `common`'s
  `ModuleOrder`. Refused: the order in prose alone, which let an import from the frame store back
  to `ingest` in; `cargo modules --acyclic`
  ([cargo-modules](https://github.com/regexident/cargo-modules)), which takes no list of layers
  and refuses the kept cycle too.
- **Kept: `image` ↔ `io`.** The one top-level cycle, through `write_fits` and `write_raster`: a
  type and its codec, placed by the I/O decisions below.

## Memory

- **The memory budget is soft: it steers caching and spilling, and never refuses
  work.** A run reads the memory it plans for once, at its entry — the
  caller's override, else what the system reports available — and plans with
  a share of it how many frames stay in memory while the rest spill to the
  run's scratch, and how wide each stage runs: it trades memory for disk I/O. A stage that
  needs more than the budget runs anyway; it logs its overcommit and
  continues.
- **A set too large for the memory spills only the frames that do not fit.** A
  set stays whole where the narrowest step of each stage it waits through fits
  beside it; else its stage runs as wide as it can, and what that leaves holds
  frames. A frame's place in its set alone says where it lies, so a run repeats
  exactly. The prepared lights in memory are the first the warp takes and the
  warped ones the last it stores: what waits falls as what stays rises, so the
  peak is the larger of the two sets, not their sum. Refused: a set in memory or
  on the disk as one, which writes and reads all of a set a frame too large; the
  most frames at any width, which always ends at one worker; the first warped
  lights kept, which adds the two sets.
- **No decode or stage is refused for its size.** Nothing compares what a file
  or a stage needs with the budget or with the system's memory. The system
  itself may refuse: the samples a raster's header states, a FITS image's
  planes and the flags beside either are asked for with a way to fail, and the
  load then fails with an error that names the file, as a header states any
  size in a few bytes. Any other allocation the system cannot back stops the
  process. Refused: a ceiling of a share of the available memory or of the
  physical RAM, which blocks files the machine can load.

## I/O

- **A codec reads a reader and writes a writer; a path stays at the edge.**
  FITS images, calibration bundles, stack products and rasters decode over
  `Read + Seek` and encode over `Write + Seek`, and report path-free errors.
  The loaders, the pipeline's entry points and the save fns open the paths and
  name them in the error, as the `image` crate splits `ImageReader::new(reader)`
  from `open`. Tests decode from bytes. Refused: paths
  through the codecs, which tie every test to a temporary file.
- **A path-taking entry point stays a method of its config**, as
  `StackConfig::stack_paths`: `ingest`'s `FileSet` reads its files either way.
  Refused: moving these entry points into `pipeline`, which needs free fns or a
  type of its own for them.

## API and types

- **One entry per source, a method of its config.** `align_stack_images`, `align_stack_paths`
  and `calibrate_align_stack_paths` stay distinct constructors of a run, named by their source
  ([C-CTOR](https://rust-lang.github.io/api-guidelines/predictability.html#c-ctor)); they share
  their run, their planner and their argument order. Refused: one entry over an input enum.
- **`LinearImage` and `CfaImage` are `Frame<PlanarImage>` and `Frame<MosaicPlane>`**, one set of
  accessors over a sealed `Samples` trait, as the `image` crate's
  [`ImageBuffer`](https://docs.rs/image/latest/image/struct.ImageBuffer.html) stands under
  `RgbImage` and `GrayImage`. Refused: two structs with the same three companions, whose checks
  had drifted apart.
- **`DecodeConfig` is the one statement of how a file decodes**: `LoadCtx`, `IngestConfig`, the
  decode cache's key and a master's key all read it, and each key digests it whole, so a new option
  keys both caches by construction.
- **A checked configuration is a type**: a run starts from `Combiner::checked` or
  `Registrar::checked`, so none starts on settings nobody validated and none are validated twice
  ([C-VALIDATE](https://rust-lang.github.io/api-guidelines/dependability.html)). Refused: a run
  that borrows the settings and counts its frames, as the pipeline and the drizzle need them
  checked before they know how many frames survive.
- **A format is matched in its decoder**, `CfaDecoder` or `LinearDecoder`, and `LoadCtx::cfa` and
  `LoadCtx::linear` call them. Refused: the match in `LoadCtx`, a second route to each decode.
- **`ImageError` is a path and its `LoadError`**: one case per decoder, its own error kept whole,
  and the outcomes a caller tells apart whichever decoder met them — a cancel, a refusal as
  scientific input, nulls the policy refuses — one case each.
- **Kept: the calibration bundle** (`read_bundle`, `write_bundle`), the masters' public file
  form beside the per-role cache, with no caller in the workspace.

## Loading

- **`DATAMAX` is the array's maximum**, "the maximum valid physical value represented by the
  array" ([FITS keyword dictionary](https://heasarc.gsfc.nasa.gov/docs/fcg/standard_dict.html)):
  it decides a float HDU's scale and flags nothing by default. A saturation level is read from
  `SATURATE`, SExtractor's default `SATUR_KEY`, and taken as given ("the level at which
  arises saturation"); a load that reads `DATAMAX` as MaxIm DL's saturation level
  ([header definitions](https://cdn.diffractionlimited.com/help/maximdl/FITS_File_Header_Definitions.htm))
  takes 0.95 of it, the RAW decoder's margin below an ADC ceiling. `SATURATE` wins where both are
  stated; a written file carries no `DATAMAX`.
- **`ROWORDER` states the rows as stored**, the keyword being the "order of the rows in image
  array" ([Siril, FITS orientation](https://siril.readthedocs.io/en/stable/file-formats/FITS.html)),
  with `BAYERPAT` in that convention. A file with no card states no order and is compared with
  none, its `BAYERPAT` read first row first, and a frame of no source order is written with no card;
  a master and a light that state other orders are refused. Refused: taking a silent file as
  `TOP-DOWN`, which refuses a master that may fit and hides one that does not;
  `TOP-DOWN` always with the truth in a keyword only lumos reads; reordering rows on write, which
  mirrors a master against its sub-frames.
- **A sensor frame that names no pattern is mono unless its pixels show a mosaic.** No capture
  program states that a sensor is mono, and Siril takes such a file as mono
  ([source](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/demosaicing.c)); the check
  of the pixels is lumos's own, on the medians of the four positions of a 2 × 2 grid. A bias or a
  dark of such files states no pattern, as it is subtracted by position, and the report counts
  them. Refused: mono with a warning alone, which gives a color camera a mono master; a refusal by
  default, which shuts out every mono camera; an inferred flat under a mosaic light, as a flat is
  normalized per color. Not caught: a sky too dark to tell the colors apart, and X-Trans, whose
  2 × 2 positions hold nearly equal shares of green.
- **`PEDESTAL` is taken off at decode, its sign ignored**, as PixInsight writes positive and MaxIm
  DL negative what both mean as an added constant
  ([forum](https://pixinsight.com/forum/index.php?threads/fits-pedestal-values-in-files-calibrated-using-maxim-dl.6820/)).
  Beside normalized samples it is read in 16-bit units, which is lumos's own reading of a keyword
  no standard defines. Refused: keeping it in the samples, which leaves two programs' masters apart.
- **An integer FITS that states no saturation level shows its own**: a maximum near `2^b − 1` that
  eight samples share, as a 14-bit camera stored unscaled in 16 bits clips at a quarter of its
  container. Refused: the container's level alone, which flags none of its stars.
- **What lumos records of an image holds while the file is as lumos wrote it**: its checksums there and
  its scaling the one the record repeats in `LUMSCALE`. Siril keeps the cards it does not know, resets
  a float image's scaling to `BSCALE = 1` and writes checksums only when asked
  ([source](https://gitlab.com/free-astro/siril/-/blob/master/src/io/fits_keywords.c)), so the record
  of a frame it saved is of other samples. Such a frame reads as any program's, with no record, flags
  or gain; a stack product or a bundle, which is nothing without its record, is refused. Refused:
  `BSCALE` alone, which says nothing of who wrote it; a refusal of every such file, which shuts out a
  frame a person only looked at and saved.
- **A float file's scale is one rule, for FITS and TIFF, and its largest sample has to fit it.**
  Samples past what a normalized image holds that nothing declares, and samples a normalized image holds
  beside a `DATAMAX` past it, are refused with the setting that answers them, `Full Scale` in the
  editor. Refused: 65535 for the first, as Siril divides, which is a guess that a 12-bit or a summed
  frame proves wrong; the second divided, which leaves a master that subtracts nothing.
- **A full scale reads a set's normalized files with its files in ADU**: it is the unit of samples
  divided before and the divisor of the rest, so one setting relates a master another program
  normalized to integer lights. Refused: refusing such a master, which no one setting for the set
  then loads.
- **`preview` reads a three-plane FITS cube as RGB** whatever `FitsCubeInterpretation` says, and
  clamps a mosaic's preview to `[0, 1]` from either container, recorded as `clipped`, through one
  `LoadCtx::demosaic_preview`; `linear` and `cfa` keep refusing an undeclared cube.

## Demosaic

- **The kernels see the colors balanced by the frame's own stars**: the gains that give red, green
  and blue the same contrast in the light above the sky, off the pattern's cells that show it in two
  colors. A demosaic interpolates what differs between colors, so a star whose colors differ in
  contrast loses or gains flux, 23 % of red at half green's response. The camera's setting serves
  where too few cells show. Refused: that setting first, which is of the scene it was set for and
  which no astronomy camera's file states; the sky's ratio, which is of the light pollution.
- **The stars' balance tests saturation where it reads the samples**, by level where the decoder
  flagged none, as the dark scale and calibration do. Refused: flagging inside the demosaic, which
  gives a preview a flag plane and other flags than its file's.
- **A balance tile's noise is at least its rounding's**, the stated quantization σ over the root of
  the photosites averaged: under a sky quieter than a step the MAD is 0, and no star shows. Refused:
  half a step, a second constant for one quantity.
- **RCD sees its samples raised to 3σ above zero**, and by nothing where the sky is there already.
  Its ratio divides by low-passed samples, which on a dark-subtracted sky are noise. Siril maps a
  float frame's lowest sample to zero before librtprocess
  ([source](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/demosaicing_rtp.cpp)).
  Refused: a fixed level, which costs a bright star part of its contrast.
- **A clipped photosite is flagged as far as it moves a pixel by a tenth of its noise**, a null as
  far as any value is read. Refused: the full reach for both, which takes a frame's sound pixels
  around each star that clips in it out of the stack.
- **The inverse variance plane is of the photosites' noise**, and the report gives the factor a sum
  over an aperture takes, one over the photosites' share, as DrizzlePac gives a drizzle's
  noise correlation ratio
  ([handbook](https://hst-docs.stsci.edu/drizzpac/chapter-3-description-of-the-drizzle-algorithm/3-3-weight-maps-and-correlated-noise)).

## Calibration

- **A sensor setting both sides state must agree** for a bias or a dark — gain, ISO, offset,
  binning — as [Siril's calibration](https://siril.readthedocs.io/en/latest/preprocessing/calibration.html)
  asks; a side that states nothing counts as unverified, and a filter differing between flat and
  light is recorded, not refused. Refused: recording a stated difference and calibrating anyway.
- **A master loses its bias to a bias of its own setting alone.** A flat-dark of another setting
  stays whole and takes the offset out of the flat itself; a dark of another is taken whole from the
  lights, with a warning, and the bias serves the flats alone. So Siril works by hand: its darks
  hold the offset and its bias calibrates the flats
  ([calibration](https://siril.readthedocs.io/en/stable/preprocessing/calibration.html)). Refused:
  refusing the set, by which the person leaves the bias out and the flats lack one; dropping the
  bias whenever there are flat-darks, which loses their scaling where the settings agree. Cost: such
  a dark is not scaled to another exposure, and hot pixels are found with the bias pattern in.
- **Dark current changes 12 % a degree**, doubling every 5.5–6.3 °C (Widenhorn et al., Proc. SPIE
  4669, 2002). A dark-scale fit replaces the exposure ratio where its relative standard error is
  below that ratio's uncertainty — `12 % · max(|ΔT|, 1 °C)` where a temperature and the exposure
  compared, a third where either did not — as PixInsight accepts its scale on a noise criterion
  ([master frames](https://pixinsight.com/tutorials/master-frames/)). That error is the sandwich
  form ([White 1980](https://www.jstor.org/stable/1912934)), as a hot pixel's shot noise grows with
  the excess the fit weighs it by. Refused: a pixel count as the gate; one σ from the residuals'
  MAD, which understates the error two to four times.
- **A dark's scale is fitted on its 16 384 brightest hot pixels**, chosen on the dark alone, and
  each one's level in the dark and in the light is read over the same photosites. Refused: a clip
  of its own for each, which leaves in the light's level the warm pixels its noise hides and reads
  the scale up to 4 % low; every hot pixel, fifteen times the work.
- **A defect is screened on its color's mesh and confirmed on a ring**, a dead pixel as a hot one.
  Refused: the median of the nearest neighbours, which in two dead columns are dead themselves and
  vouch for each other.
- **The masters' share of a light's noise is measured on the light**, by how far its calibrated
  samples go against the masters', and reported, as a stack of undithered lights keeps it whole.
  Refused: the spread of a master, which counts the sensor's fixed pattern as noise; a covariance
  term in the inverse variance, which needs every frame's shift at every pixel.
- **A master cache keys by what lumos composes**: `MasterKey`, one blake3 digest of the versions
  of the decode and of the master stack, the decode options, the role, each frame's name and
  identity, and the subtracted masters' keys, read before the stack. Refused: an FNV-1a digest of
  the settings within it, a second hash; FNV-1a stays where a `const` needs a digest. The cache is
  a `&dyn MasterCache` that never fails a build — a miss on load, a report on store — as Siril's
  and PixInsight's process containers keep masters by their inputs.
- **A kept master states its own key**, in its header, so one file holds the master and what it was
  stacked from, and a cache tells its own files from a person's, which it never replaces. The key
  counts while lumos's record of the file does. Refused: a marker beside the master, two files a
  crash can part, whose absence says nothing of whose the master is; the file's identity kept
  elsewhere, which a copy to another disk loses.
- **An empty role is decided once**, in `MasterBuild`, and `MasterStack` always returns a master
  ([push ifs up](https://matklad.github.io/2023/11/15/push-ifs-up-and-fors-down.html)).
- **The cosmic-ray pass is an option of the calibrated lights**, so linear lights cannot ask for
  it, and a worker keeps its `CosmicRayDetector`'s scratch from one light to the next. The node
  leaves it off: it is for sets too small for the stack to outvote a hit.
- **A cosmic ray is told from a star by the light beside it in the whole mosaic**, LSST's third
  condition ([`CR.cc`](https://github.com/lsst/meas_algorithms/blob/main/src/CR.cc)), after
  L.A.Cosmic's own tests: in a plane of one color a star of FWHM 2.5 px is as sharp as a hit, and
  those tests took the core of every one. It bars a seed, never the growth, and a pass judges every
  color before it repairs any, as a hit's other colors must be gone before its middle shows as one.
  Refused: a mask of stars made before the first pass, which kept over half of each 3 × 3 hit.
- **The pass takes each figure where it is asked for**, from the Laplacian on: a median of 25 or 49
  values a pixel is most of L.A.Cosmic's work, and few pixels have a Laplacian that can pass.
  Refused: a plane of the frame's size for each figure, as astroscrappy keeps them, many times
  slower.

## Detection

- **A saturated star is kept and flagged**, by any saturated pixel in its core, as SExtractor's
  `FLAGS` bit 4 ([flagging](https://sextractor.readthedocs.io/en/latest/Flagging.html));
  registration matches on it and fits without it. Refused: dropping it, which keeps the brightest
  stars out of the pattern match.
- **A clipped core's centre is its plateau's**, the barycentre of the pixels above half its height,
  as Siril walks a plateau's edge to its centre
  ([`star_finder.c`](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/star_finder.c)).
  Refused: the windowed centroid, which on a plateau wider than its window starts at a peak the
  noise chose and diverges.
- **The FWHM is measured by default**, from the narrowest cluster of the bright sources' widths, as
  LSST tells stars from galaxies by the narrow locus of their sizes
  ([`objectSizeStarSelector`](https://github.com/lsst/meas_algorithms/blob/main/python/lsst/meas/algorithms/objectSizeStarSelector.py)).
  Refused: a fixed width, which sizes the filter, the window and the aperture wrong on every other
  optic; the median of all widths or their half-sample mode, which nebula knots outnumber.
- **A shape cut is relative to its frame, over a floor.** Siril accepts axis ratios down to 0.5.
  Refused: a fixed eccentricity limit, below which a trailed night has no stars.
- **A plane's noise scale stands beside its sky's σ**: a demosaic lowers a pixel's σ and not a
  star's, so a flux takes the σ times the correlation and a threshold the pixel's own.
- **Flux and SNR are measured over a circle of radius `1.75·FWHM`**, each boundary pixel weighed
  by its exact area inside, as photutils'
  [`CircularAperture`](https://photutils.readthedocs.io/en/stable/api/photutils.aperture.CircularAperture.html)
  `exact` method, so neither figure steps with the FWHM. Refused: a whole-pixel square.
- **A fitted position's σ is the sandwich covariance**
  ([White 1980](https://www.jstor.org/stable/1912934)): the fit's weights are not the inverse of
  the pixels' variance, which the inverse Hessian alone assumes. Refused: the Hessian scaled by the
  fit's own χ², wrong up to five times.
- **A region has no maximum area by default**, as SExtractor ships `DETECT_MAXAREA 0`. Refused: a
  limit derived from the FWHM, which needs a profile to turn brightness into area.
- **A background tile reads at most 1024 samples**, its median and MAD each to about 4 % at
  one σ, which the mesh's spline and median filter average further. Refused: every pixel, four times
  the statistics' cost for a precision no stage downstream resolves.
- **A mosaic's noise is the 3σ-clipped RMS of its same-color differences**, as Siril takes a FITS
  image's ([`quantize.c`](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/quantize.c)).
  Refused: a MAD, which on integers moves in steps of one ADU. A tile keeps its MAD, over the
  frame's stated quantization σ.
- **Kept: two separations.** `deblend_min_separation` says which peaks are two stars;
  `duplicate_min_separation` drops the fainter of two stars nearer than it, photutils'
  [`DAOStarFinder`](https://photutils.readthedocs.io/en/stable/api/photutils.detection.DAOStarFinder.html)
  `min_separation`.

## Registration

- **Lens distortion is corrected by default**: `Auto` fits a SIP correction of every order from 2 up
  to the configured one beside the plain models, and the GRIC (Torr 1998, made for nested models)
  charges it two parameters a term, so a frame with no lens, or too sparse to show one, registers by
  the plain model it would have had. Between two frames through one lens the field left is the lens's
  difference over the dither, quadratic for a cubic lens, which no homography holds. Refused: off by
  default, as Siril and PixInsight, whose guide says to avoid it "unless it is really necessary"
  ([distortion](https://www.pixinsight.com/tutorials/sa-distortion/index.html)): there it is no
  choice a score can turn down; SIP candidates alone, which drop a light of 8–20 pairs a plain model
  fits.
- **SIP orders are raised one at a time from the last fit**, the lowest from the plain homography, as
  astrometry.net's `solver/tweak2.c`. Refused: a straight fit of the configured order, which keeps
  the frame's middle and extrapolates, tens of pixels off at the corners at an RMS of 0.25; opening
  the radius gate again once a fit settles, which measured the same with the ladder and took up to
  40 % longer.
- **The GRIC caps a pair at the final fit's own gate**, χ²₀.₉₉₉(2). Refused: Torr's 4, past which
  13 % of true pairs lie, so the few corner stars that show a lens in a sparse field never repay the
  terms that follow them.
- **The GRIC's scale comes from the most general fit with three numbers a parameter**, where the
  estimate is within 8 %, or from the simplest fit when none has as many. The criterion takes the σ
  of the noise itself, estimated apart from the candidate it scores
  ([Torr 2002](https://www.robots.ox.ac.uk/~phst/Papers/IJCV03-model/ijcv03.zip), eq. 43 and 47).
  The cost: a lens in a field of nine or ten matched stars may go uncorrected. Refused: the most
  general fit always, by which a sparse frame with no lens is bent by its own noise; no candidate
  under three numbers a parameter, no better without a lens and worse with one; BIC with an unknown
  variance, which keeps the rigid model less often.
- **A registration beats chance**: its pairs are held against what a random field of the target's
  star density would give within the same residual, as astrometry.net accepts a match by its odds
  (`solver/verify.c`). Two unrelated skies of 2000 stars always share some twenty pairs under the
  best of many transforms. Refused: a least share of inliers, which a small overlap fails; a higher
  `min_matches`, which sparse fields fail.
- **Triangles are formed over equally many stars of both frames**, the brightest: a deep frame's
  joined neighbours a shallow one does not see. They ask only the model's minimal sample of pairs,
  and `min_matches` holds the fit, which finds the pairs they missed.
- **The ratio tolerance is 0.005**: chance matches grow with its square, and over the hundreds of
  pixels between the brightest stars a centroid's error is a tenth of it. In simulated pairs that
  share a quarter of 1500 stars 0.01 lost 42 in 200, 0.005 lost 12, and no pair needed more.
- **The final fit's constants are those of a 2-D residual**: a Cauchy constant of 4, 98.5 %
  efficient, inside a gate at χ²₀.₉₉₉(2). Refused: Holland and Welsch's 2.3849, the 95 % of one
  dimension, whose robustness the gate already gives.
- **A position σ the catalogs miss is an excess variance the final fit estimates**: each pass
  takes the `σ_e²` that puts the median of `dᵢ/√(σᵢ² + σ_e²)` at the Rayleigh median
  `√(2 ln 2)`, `median(dᵢ²/(2 ln 2) − σᵢ²)` in closed form, and weighs each pair by
  `1/(σᵢ² + σ_e²)`, 0 where the formal σ explains the residuals, as Astrometry.net and SCAMP add a
  systematic floor in quadrature to each centroid's error.
- **The excess variance is unbiased for the parameters fitted**: over `n` pairs and a fit of `k`
  parameters, `dᵢ²` counts `N/(N − k)` times, `N = 2n`, as Kanatani divides the residual by `rN − p`
  ([Model Selection for Geometric Inference](https://iim.cs.tut.ac.jp/member/kanatani/papers/acmodel.pdf),
  §4.7). The factor stands on `dᵢ²`, not on `σᵢ²`, which is stated and not fitted. Refused: Torr and
  Murray's `1 + 5/(n − p)`, too wide for the small models and too narrow for SIP orders 3 and 4; a
  factor per pair from its leverage, no nearer in simulation.
- **A SIP fit's rotation and scale are closed form**: with the terms partialled out, the weighted
  Procrustes angle `atan2(Σ r̃ × t̃, Σ r̃ · t̃)` (Schönemann 1966) and, for a similarity, the scale
  that angle's cross-covariance has over `Σ |r̃|²`, then one solve for the terms.
- **A `ReferenceCatalog` owns its stars**, checked and made once for every target; a reference no
  light can register to fails the run as its own error. A `Star` is `Copy`, and a borrow would tie
  the catalog to the frame they were moved out of.
- **The reference proves itself.** Lights are tried in the order of their FWHM, weighed by the
  stars a fit reads as Siril's weighted FWHM is, until one aligns half of the others, as Siril's
  two-pass registration checks its choice. At most five are tried, and a light that aligned to an
  earlier one is not, so the bound counts fields. A light with under half the most stars is tried
  after all others. Refused: the lowest FWHM alone, which makes a sharp frame of another field the
  whole stack; leaving out the lights of few stars, which hands the run to a stray on a denser
  field.
- **`Aligned` is made apart from the warp**: the two-pass run gathers every light's in an
  `Alignment`, a one-pass worker makes its own. Refused: the catalog inside `FrameRegistrar`, which
  registers again what the trials already did.
- **An anchor is a case of `Reference`**, so a named light and an outside grid cannot both be asked
  for: masters of several filters aligned to one image share its pixels, as by Siril's `-extref=`
  (`src/core/command.c`). It is the image's stars and size, and one of the lights is still the one
  the others' gains and backgrounds are fitted to. Refused: an optional argument of every entry
  point, a second statement of the grid.
- **A master starts on a whole pixel of its reference's grid** (`Framing`), so its reference is copied
  and the pixels it shares with another framing are the same, bit for bit. Refused: a fractional
  origin, which interpolates the one frame that needs none; the box alone cut out of a finished
  stack, which has no data beyond the reference.
- **The origin is part of the `WarpTransform`**, so no reader of a warp can leave it out. Refused: an
  output frame beside each warp, which the drizzle, the blot and the result's caller would each add.
- **A SIP warp samples nothing past its source's footprint**: a polynomial turns back far from the
  stars it was fitted to and would sample the source a second time.
- **A union is cut at one reference frame beyond each side**, which only a much larger light or a wrong
  fit passes. Its size is known once the lights are registered, so the tier of the warped lights is
  planned again when it is larger than the reference.
- **The filter is off by default and one-sided** (`FrameFilter`): it judges on what the reference is
  chosen by, and by eccentricity, as Siril's filters do, also off. A light it keeps has its weight
  from its noise. Refused: a weight by sharpness as the default, which costs extended sources 3 to
  8 % of their SNR.
- **Each group of lights has its own masters** (`LightGroup`), so nights with flats of their own are
  one run. Refused: a run a night and a stack of the stacks, which rejects and weighs a night at a
  time.
- **The warp keeps surface brightness**, sampling the source at each output pixel with no
  Jacobian, as Siril, PixInsight's StarAlignment and DSS register; a pixel outside the source's
  footprint reads 0 with no coverage.
- **Ringing is floored, not judged by its lobes**: a sample is never below the least valid pixel of
  the 4 × 4 around it, so a star keeps the same share of its flux at any brightness over any sky.
  Refused: PixInsight's lobe ratio
  ([interpolation](https://pixinsight.com/doc/docs/InterpolationAlgorithms/InterpolationAlgorithms.html)),
  which takes a star's wing over a low sky for an undershoot and lifts it, by up to 6 % of the
  star's flux; no floor, as [SWarp](https://github.com/astromatic/swarp) and LSST, which leaves dark
  rings at clipped stars and stays as `Ringing::Kept`.
- **A flagged tap is filled from its neighbours**, a cubic along each axis that has them: a signed
  kernel needs a value at each tap, so LSST interpolates its bad pixels before a warp
  ([`isrTask`](https://github.com/lsst/ip_isr/blob/main/python/lsst/ip/isr/isrTask.py)). Refused:
  dropping the tap and normalizing, which beside a star is off by percents of its peak; the median
  of the eight neighbours calibration stores, no better.

## Combine

- **`Combine` is three cases**: `Median`, `Mean`, `RejectedMean { rejection, small_n, trails }`, the
  reducer chosen once, not per pixel. Refused: `Mean(Rejection::None)`, a "no rejection" spelled
  inside the rejection.
- **No manual weights.** When a caller needs one, the weight rides on the frame, as IRAF
  `imcombine`, ccdproc and PixInsight hold it per frame. Refused: a `Vec` in the configuration.
- **The variance planes state the clipped mean's asymptotic variance**, `σ²/(n·Z·tv)` for a band
  of ±k (Huber, *Robust Statistics*, §3.2). At ten frames it overstates the realized variance by
  3–19 %, where the survivors' own variance reads 6–12.5 % low: overstating is the conservative
  side. Refused: a finite-sample table, which holds for Gaussian frames alone.
- **A small-N pixel of one or two samples takes the weighted mean**, whose variance is exact; of
  three or more it keeps the median and states `f(n)·mean(vᵢ)/n`, `f` the Gaussian median's
  small-sample factor, tabulated to 32 samples and checked against quadrature. Refused: 0, which a
  consumer reads as no data.
- **Each frame is fitted to the set's reference over their own overlap**, as Siril solves its
  overlaps pair by pair (`src/stacking/normalization.c`), and a frame that shares nothing with it
  is named. Refused: the intersection of all frames, which one far frame empties.
- **A light is fitted to the registration reference as it parks**, while both are in memory, and
  stored with its norm. The reference is held until the last light is fitted, one light more that
  the plan counts, and the set is stored whole with norms or without. Refused: fitting after the
  last light is stored, which reads a spilled set once more; fitting to the reference's planes on
  disk, which reads them once a light.
- **A light's gain comes from its matched stars**, the median ratio of their fluxes over 1.75 × each
  frame's own FWHM, as Siril takes it for its weights (`src/registration/global.c`) and SWarp a
  photometric scale (`src/field.c`): a ratio of pixels moves with the seeing. A pair weighs by its
  noise and what all pairs scatter beyond theirs, so no single bright star decides. A channel with
  under ten pairs, as green and blue have behind a filter that passes red alone, takes the gain of
  the channel that measured its own best: the exposure and the haze are the light's, and the air
  tells its colors apart by far less than a few bright pixels miss a gain by. With no such channel
  the light takes the median ratio of the pixels bright in both frames, a channel where fewer than
  sixteen are again that of the best measured, and with no channel measured the gain the frames'
  domains state, 1 where one states none; the report counts both. Refused: one route a set, where
  one sparse light takes the stars from all others; a route a channel, which moves the light's
  color; a Deming fit over the pixels, which assumes one noise variance where the residual grows
  with the signal and moved a sound ratio by up to a third; the ratio of two blank skies' spreads, which is that of
  their noises.
- **A frame's background is matched by a quadratic, or by a plane where a quadratic would
  extrapolate**, fitted to tile medians of what is left between the two frames, as LSST matches a
  warp's background by binned differences
  ([MatchBackgroundsTask](https://pipelines.lsst.io/api/lsst.pipe.tasks.matchBackgrounds.MatchBackgroundsTask.html));
  the six terms are this crate's own. The order hangs on where the fit is read: a quadratic stays
  while its leverage at each corner of the frame's own pixels is at most a tile's, so the background
  is nowhere less certain than one tile's median, a bound of ours. Panels of a mosaic share a strip,
  and a quadratic fitted to 30 % of a frame is 11 times as uncertain at its far side as a plane.
  Montage corrects each image of a mosaic by a plane
  ([mBackground](https://irsa.ipac.caltech.edu/Montage/docs/mBackground.html)); leverage is the
  usual measure of extrapolation
  ([JMP](https://jmp.com/support/help/en/16.0/jmp/extrapolation-control-metrics.shtml)). Where too
  little is shared for one, the two medians give an offset. Refused: an offset alone, under which a
  turning gradient widens the spread at a frame's edges until the rejection keeps a trail there; a
  mesh, which follows a nebula when the gain is a little wrong; a gate on the plane in its turn,
  which at the least tiles a fit takes is off by 0.07σ of a frame at worst, where an offset leaves
  the gradient between two panels.
- **A stack is in the sample domain of its reference**, else in the first a frame declares: the norms
  map every frame into it, and the header, the scale and the EGAIN state it. Refused: the first
  declared always, which was another frame's than the one the header describes.
- **The stack's scale is that of the frame least noisy once normalized**, `min Σ(g·σ)²`, the frame
  a weighting by `1/(g·σ)²` ranks first, and its level that frame's mean. The shape of the sky
  stays the reference's, which was measured over the whole output. Refused: that frame's own shape,
  which its fit holds only over what it shares with the reference.
- **Point-source weights divide by the FWHM, not by its square**, and are asked for. In sky-limited
  sets of Gaussian stars the first comes within a thousandth of the best single weight for a point
  source; the square, Siril's `wFWHM` (`src/stacking/median_and_mean.c`), falls behind it on the
  point source and costs an extended one 6 %. Refused: as the default, as noise weights alone are
  exact for a nebula.
- **A saturated sample is a lower bound.** Above the mean of a pixel's unflagged samples it stays
  and flags the pixel; at or below it, it leaves. Refused: leaving it out always, which picks the
  frames by their value and reads a core up to 31 % low; keeping it always, which spoils a set of
  mixed exposures.
- **A sample mostly filled from around its pixel leaves while `min_survivors` better ones remain**,
  at a coverage under 0.9, where a warp's guess beside a star is off by over 1 % of the peak.
  Refused: the border's floor alone, which gives the guess a measurement's weight; no weight for
  any sample a bad pixel reaches, as SWarp, which discards nine in ten that are off by 0.1 %.
- **A sigma clip's band widens with the image's structure**, by what the medians of the 3 × 3 pixels
  around range over beyond their noise, as DrizCR's tolerance has a derivative term
  ([drizzlepac](https://github.com/spacetelescope/drizzlepac), `drizCR.py`). A clip of single pixels
  "will tend to reject pixels in the cores of stars on the best-seeing exposures" (Bosch et al.
  2018, quoted in [arXiv:2209.09253](https://arxiv.org/abs/2209.09253), §1). The noise allowed for is
  what nine medians range over in 19 sets of 20, not the average, which widened the band at half of a
  flat sky's pixels. Refused: a noise share proportional to the signal, IRAF's `snoise`, too small in
  a star's wings. Not cured: a few frames sharper than the rest. A mosaic has no such term, its
  neighbours being of other colors.
- **Each sample is held to its own σ** under both scales of a sigma clip, as IRAF's `ccdclip` does:
  one σ for all hides an outlier of a precise frame, which weighs the most, behind the noisy ones.
- **The batch clip takes pixels of unequal count**, eight at once by a sorting network, what a pixel
  lacks or lost padded to the ends. A run with 1 % defects leaves about 3.5 % of a frame's samples
  out, so eight neighbours rarely have equal counts. The scalar pass is its reference and takes the
  pixels the survivor floor decides. Refused: equal counts alone, which sends most real pixels to
  the scalar pass.
- **A pixel a first pass cuts nothing of is done there**: a wider band cuts no more, so only the
  others, a quarter at thirty frames, wait for the medians around them. A chunk is walked in bands
  of rows for that, one row read past either end, so a chunk can be combined again alone.
- **A cut trail takes its faint edges with it when asked** (`TrailGrowth`). A trail falls to a few σ of
  its frame at its edges, where no test of single pixels sees it, and leaves two ridges as long as
  itself. The samples a frame lost above the band are read as a picture, as LSST finds artifacts in
  each exposure's difference rather than by a clip ([DMTN-080](https://dmtn-080.lsst.io/)): its long
  thin components grow, and the chunks they touch are combined again without them. Long and thin by
  the second moments, so the ring a star of another seeing leaves is round and grows nothing. Off by
  default, as it reads a set twice. Not cured: two trails crossed in one frame, which are not thin.
- **3σ for lights**, as Siril (`src/core/settings.c`) and ccdproc's `combine`. Refused: 2.5σ, which
  costs 5 % of the exposure at every pixel for a gain where an outlier lies.
- **Three samples take their median**, under every rejection but the CCD model's, which knows the
  outlier of three without a spread to measure: the survivor floor would average a hit in. A trim,
  which takes as many from both ends, takes the median of four as well, and meets
  `StackConfig::min_survivors` by dropping less at both. Refused: a trim exempt from the minimum,
  whose 40 % of five leaves one sample and no scatter. Flats
  are clipped as darks are, from four frames up. Refused: a floor of eight for flats, whose median
  costs up to 1.5 times the mean's variance.
- **A trim's planes state the trimmed mean's variance**, the scatter's by
  Tukey and McLaughlin's winsorized squares (*Sankhyā* A 25, 1963), the model's by a Gaussian's at
  the shares cut. Refused: the survivors' own scatter, which leaves out the tails
  the trim took.
- **A master states the electrons of all its frames as its `EGAIN`**, SWarp's maximum equivalent gain
  (`src/coadd.c`): the mean of sixteen frames has a sixteenth of one's photon noise, which one
  frame's gain overstates. The least of the channels', and none for a median, whose noise is no
  fixed share of a mean's. It is that of the master's own pixels: a frame's electrons times how many
  of its pixels one of the grid covers, so a stack on an anchor of finer pixels states fewer, and a
  drizzle at scale `s` divides it by `s²`, as either keeps the sky's brightness. Refused: the
  reference frame's.
- **A stack's record is part of its header** (`StackRecord`), so a master that is stacked again adds
  the frames it holds and not one. The count and the total exposure are Siril's `STACKCNT` and
  `LIVETIME`, the end FITS's `MJD-END`; `DATE-OBS` is the first frame's, and `EXPTIME` stays what
  each was taken at, which a dark is matched on. What one frame does not state is unknown of the
  stack. Refused: a field of `StackProduct`, which a written and reread master would lose.
- **A master carries no plate solution**, its reference's dropped. Refused: carrying it, which
  demosaic, framing and drizzle would each have to move; a second solve, which costs seconds.
- **`RunShape` lives in `frame_store`**: it joins a plan to the storage the run writes, and in
  `memory` it would make the two depend on each other.

## Drizzle

- **A drizzle follows the registered stack**: that stack gives each frame its scale and its weight
  and is clean of what one frame alone holds, so a frame is held to it on its own pixels, then
  dropped into the one set of sums of the run. As DrizzlePac's median, blot and final drizzle, and
  [PixInsight](https://www.pixinsight.com/developer/pcl/doc/html/classpcl_1_1DrizzleData.html)'s
  drizzle data. Refused: a drizzle in the warp's place with the drizzled frames clipped, as Siril
  does, where a star's samples differ by their phase in the drop: clean undersampled stars lost 1.9 %
  of their flux; a stored frame of the output's size each.
- **The noise a pixel is held to knows the seeing**: it is as much larger as the frames the stack kept
  scatter beyond theirs, by the stack's own dispersion over its modelled variance. DrizzlePac's
  bands, a noise and a step to the neighbours, are made for a telescope whose stars do not change:
  on a set whose seeing widens by 40 % they cut 4 % of the flux of clean stars. Refused: a wider
  step, the range of the 3 × 3 pixels around, which still cut 2.7 %.
- **A stack that rejects nothing judges nothing**: it holds a share of each hit, and holding a frame
  to it would cut the good pixels beside the bad ones.
- **A pixel at its bound leaves where the stack pixel under it holds a measurement**, whether or not
  outliers do, as a mean cannot use a lower bound beside values. Beside a clipped star of the stack
  it leaves only when it lies no higher than the stack there, as a long exposure clips where a short
  one does not and its bound above the stack is still light. Refused: the bounds of every stack
  pixel within the blot's reach, which kept hits beside a clipped star.
- **A frame's own trails stay out of its drizzle** as they stayed out of the stack: the stack's
  marks, grown past what a band finds, are read where each pixel lies on it. Refused: growing them again on
  each frame's own pixels, a second search for what the stack found.
- **A mosaic is stacked demosaiced and dropped by color**: the demosaiced frames measure its scale and
  its outliers, and no color of the output is interpolated from another.
- **A registered run drizzles only when asked**, a mosaic too, and hands back both masters, as
  `Stack Lights` computes a plane for a reader of its output alone. Siril (`-drizzle`) leaves it to
  the caller too: few or undithered lights leave holes in red and blue.
- **A run that drizzles keeps what each light drops from beside its warped frame**, a mosaic light its
  calibrated mosaic, in memory or in the run's scratch, and the plan prices it. Refused: the light
  decoded and calibrated again after the stack, twice the I/O and the work.
- **The sums hold a plane only for what was asked for**, and count the frames that reach a pixel in
  `f32`, exact to 2²⁴ of them and the coverage's own memory. Refused: `u16`, which needs a refusal
  past 65 535 lights.

## Image ops

- **A fill takes no part in a statistic or a filter and keeps its value; a map of each sample by
  itself treats it as any.** A filter or a model mixes pixels, so a border no frame reached would
  bleed into the sky beside it, and what it writes there would pass for data; a curve, a gain or a
  shift spreads nothing. Refused: a fill left out of the maps too, a branch at each pixel for a
  value nothing reads.

## Ownership

- **One stored frame, one struct**, `StoredFrame`, with its image's descriptor and metadata, and a
  set reads its shape and metadata off its frames. Refused: dropping the metadata to save a small
  header a frame, which forces a second type beside it; a context beside the frames that states
  both again, which can disagree with them.
- **`FileSet` is `ingest`'s**: the store knows planes, tiers and the decode cache, not how a run is
  configured. Refused: `FileSet` in the store with its settings passed in, which leaves run logic
  there.
- **Workers return counts, they do not share them.** A light carries its own outcome out of the
  parallel loop by value, as rayon's `map` and `collect` gather
  ([`ParallelIterator`](https://docs.rs/rayon/latest/rayon/iter/trait.ParallelIterator.html)).
  Refused: atomics the workers share, right but a side channel the report depends on.
- **Kept apart, each looked at for a merge**: `ScratchPool`, which leases buffers to threads, and
  `Recycled`, which keeps one `Vec`'s allocation; `Subtractor`, `Subtraction` and
  `MasterSubtraction`, a master in its role, its fit to one frame and the check over a stack;
  `FrameStep`, as the combine must not name calibration.
- **The scratch pool's leases own a share of it** (`Arc` with a generation), so a stage keeps them
  in the structs it hands the next one; its owner alone reshapes it, and a stale or reshaped lease
  is dropped on return. Refused: a lease that borrows its pool, a lifetime on every detection
  stage and fixture for no behaviour.
- **`Parked` holds a stored frame exactly when the light is stacked.** Refused: an
  `Option<StoredFrame>` beside the light's outcome, which could disagree.
