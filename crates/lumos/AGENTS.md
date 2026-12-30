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

- **The memory budget is soft: it steers caching and spilling, and never refuses work.** A run reads
  it once, at its entry, and plans with it how many frames stay in memory and how wide each stage
  runs. A stage that needs more runs anyway and logs its overcommit.
- **A set too large for the memory spills only the frames that do not fit.** A frame's place in its
  set alone says where it lies, so a run repeats exactly. The prepared lights kept are the first the
  warp takes and the warped ones the last it stores, so the peak is the larger of the two sets, not
  their sum. Refused: a set in memory or on the disk as one; the most frames at any width, which
  always ends at one worker.
- **No decode or stage is refused for its size.** Only the system may refuse: an allocation whose
  size a file's header states is asked for with a way to fail, and the load then fails with an error
  that names the file. Refused: a ceiling as a share of the memory, which blocks files the machine
  can load.

## I/O

- **A codec reads a reader and writes a writer; a path stays at the edge.** The loaders, the
  pipeline's entry points and the save fns open the paths and name them in the error, as the `image`
  crate splits `ImageReader::new(reader)` from `open`. Refused: paths through the codecs, which tie
  every test to a temporary file.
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
  `RgbImage` and `GrayImage`. Refused: two structs with the same companions, whose checks drift
  apart.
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

- **`DATAMAX` is the array's maximum**, "the maximum valid physical value represented by the array"
  ([FITS keyword dictionary](https://heasarc.gsfc.nasa.gov/docs/fcg/standard_dict.html)): it decides
  a float HDU's scale and flags nothing by default. A saturation level is read from `SATURATE`,
  SExtractor's default `SATUR_KEY`. A load may be told to read `DATAMAX` as MaxIm DL's saturation
  level ([header
  definitions](https://cdn.diffractionlimited.com/help/maximdl/FITS_File_Header_Definitions.htm));
  `SATURATE` wins where both are stated.
- **`ROWORDER` states the rows as stored**, with `BAYERPAT` in that convention ([Siril, FITS
  orientation](https://siril.readthedocs.io/en/stable/file-formats/FITS.html)). A file with no card
  states no order and is compared with none; a master and a light that state other orders are
  refused. Refused: taking a silent file as `TOP-DOWN`, which refuses a master that may fit and
  hides one that does not; reordering rows on write, which mirrors a master against its sub-frames.
- **A sensor frame that names no pattern is mono unless its pixels show a mosaic.** No capture
  program states that a sensor is mono, and Siril takes such a file as mono
  ([source](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/demosaicing.c)); the check
  of the pixels is lumos's own. A bias or a dark states no pattern, as it is subtracted by position.
  Refused: mono with a warning alone, which gives a color camera a mono master; a refusal by
  default, which shuts out every mono camera. Not caught: a sky too dark to tell the colors apart,
  and X-Trans, whose 2 × 2 positions hold nearly equal shares of green.
- **`PEDESTAL` is taken off at decode, its sign ignored**, as PixInsight writes positive and MaxIm
  DL negative what both mean as an added constant
  ([forum](https://pixinsight.com/forum/index.php?threads/fits-pedestal-values-in-files-calibrated-using-maxim-dl.6820/)).
  Beside normalized samples it is read in 16-bit units, lumos's own reading, as no standard defines
  the keyword.
- **An integer FITS that states no saturation level shows its own**: a maximum near `2^b − 1` that
  eight samples share, as a 14-bit camera stored unscaled in 16 bits clips at a quarter of its
  container. Refused: the container's level alone, which flags none of its stars.
- **What lumos records of an image holds while the file is as lumos wrote it**: another program that
  saves the file may keep the cards it does not know over samples it rescaled, as Siril does
  ([source](https://gitlab.com/free-astro/siril/-/blob/master/src/io/fits_keywords.c)). Such a frame
  reads as any program's, with no record, flags or gain; a stack product or a bundle, which is
  nothing without its record, is refused. Refused: a refusal of every such file, which shuts out a
  frame a person only looked at and saved.
- **A float file's scale is one rule, for FITS and TIFF, and its largest sample has to fit it.**
  Samples that contradict the scale, or pass a normalized image's with nothing declared, are refused
  with the setting that answers them, `Full Scale` in the editor. Refused: dividing by 65535, as
  Siril does, a guess that a 12-bit or a summed frame proves wrong.
- **A full scale reads a set's normalized files with its files in ADU**: it is the unit of samples
  divided before and the divisor of the rest, so one setting relates a master another program
  normalized to integer lights.
- **`preview` reads a three-plane FITS cube as RGB** whatever `FitsCubeInterpretation` says;
  `linear` and `cfa` keep refusing an undeclared cube.

## Demosaic

- **The kernels see the colors balanced by the frame's own stars**: a demosaic interpolates what
  differs between colors, so a star whose colors differ in contrast loses or gains flux. The
  camera's setting serves where too few stars show. Refused: that setting first, which is of the
  scene it was set for and which no astronomy camera's file states; the sky's ratio, which is of the
  light pollution.
- **The stars' balance tests saturation where it reads the samples**, by level where the decoder
  flagged none, as the dark scale and calibration do. Refused: flagging inside the demosaic, which
  gives a preview a flag plane and other flags than its file's.
- **A balance tile's noise is at least its rounding's**: under a sky quieter than a step the MAD is
  0, and no star shows.
- **RCD sees its samples raised to 3σ above zero**, and by nothing where the sky is there already.
  Its ratio divides by low-passed samples, which on a dark-subtracted sky are noise. Refused: a
  fixed level, which costs a bright star part of its contrast.
- **A clipped photosite is flagged as far as it moves a pixel by a tenth of its noise**, a null as
  far as any value is read. Refused: the full reach for both, which takes sound pixels around each
  clipped star out of the stack.
- **The inverse variance plane is of the photosites' noise**, and the report gives the factor a sum
  over an aperture takes, as DrizzlePac gives a drizzle's noise correlation ratio
  ([handbook](https://hst-docs.stsci.edu/drizzpac/chapter-3-description-of-the-drizzle-algorithm/3-3-weight-maps-and-correlated-noise)).

## Calibration

- **A sensor setting both sides state must agree** for a bias or a dark — gain, ISO, offset,
  binning — as [Siril's calibration](https://siril.readthedocs.io/en/latest/preprocessing/calibration.html)
  asks; a side that states nothing counts as unverified, and a filter differing between flat and
  light is recorded, not refused. Refused: recording a stated difference and calibrating anyway.
- **A master loses its bias to a bias of its own setting alone.** A flat-dark of another setting
  stays whole and takes the offset out of the flat itself; a dark of another is taken whole from the
  lights, with a warning, and the bias serves the flats alone. So Siril works by hand
  ([calibration](https://siril.readthedocs.io/en/stable/preprocessing/calibration.html)). Refused:
  refusing the set, by which the person leaves the bias out and the flats lack one. Cost: such a
  dark is not scaled to another exposure.
- **Dark current changes 12 % a degree**, doubling every 5.5–6.3 °C (Widenhorn et al., Proc. SPIE
  4669, 2002). A dark-scale fit replaces the exposure ratio where its relative standard error is
  below that ratio's uncertainty, as PixInsight accepts its scale on a noise criterion ([master
  frames](https://pixinsight.com/tutorials/master-frames/)). That error is the sandwich form ([White
  1980](https://www.jstor.org/stable/1912934)), as a hot pixel's shot noise grows with the excess
  the fit weighs it by. Refused: a pixel count as the gate; one σ from the residuals' MAD, which
  understates the error.
- **A dark's scale is fitted on its brightest hot pixels, chosen on the dark alone.** Refused: a
  clip of its own for the light, which leaves in the warm pixels its noise hides and reads the scale
  low; every hot pixel, many times the work.
- **A defect is screened on its color's mesh and confirmed on a ring**, a dead pixel as a hot one.
  Refused: the median of the nearest neighbours, which in two dead columns are dead themselves and
  vouch for each other.
- **The masters' share of a light's noise is measured on the light** and reported, as a stack of
  undithered lights keeps it whole. Refused: the spread of a master, which counts the sensor's fixed
  pattern as noise; a covariance term in the inverse variance, which needs every frame's shift at
  every pixel.
- **A master cache keys by what lumos composes**: `MasterKey`, one blake3 digest of everything that
  decides the master, read before the stack. FNV-1a stays where a `const` needs a digest. The cache
  is a `&dyn MasterCache` that never fails a build: a miss on load, a report on store.
- **A kept master states its own key**, in its header, so one file holds the master and what it was
  stacked from, and a cache tells its own files from a person's, which it never replaces. Refused: a
  marker beside the master, two files a crash can part; the file's identity kept elsewhere, which a
  copy to another disk loses.
- **An empty role is decided once**, in `MasterBuild`, and `MasterStack` always returns a master
  ([push ifs up](https://matklad.github.io/2023/11/15/push-ifs-up-and-fors-down.html)).
- **The cosmic-ray pass is an option of the calibrated lights**, so linear lights cannot ask for it.
  The node leaves it off: it is for sets too small for the stack to outvote a hit.
- **A cosmic ray is told from a star by the light beside it in the whole mosaic**, LSST's third
  condition ([`CR.cc`](https://github.com/lsst/meas_algorithms/blob/main/src/CR.cc)), after
  L.A.Cosmic's own tests: in a plane of one color a sharp star passes for a hit. It bars a seed,
  never the growth. Refused: a mask of stars made before the first pass, which kept over half of
  each hit.
- **The pass takes each figure where it is asked for**, as few pixels have a Laplacian that can
  pass. Refused: a plane of the frame's size for each figure, as astroscrappy keeps them, many times
  slower.

## Detection

- **A saturated star is kept and flagged**, by any saturated pixel in its core, as SExtractor's
  `FLAGS` bit 4 ([flagging](https://sextractor.readthedocs.io/en/latest/Flagging.html));
  registration matches on it and fits without it. Refused: dropping it, which keeps the brightest
  stars out of the pattern match.
- **A clipped core's centre is its plateau's**, as Siril walks a plateau's edge to its centre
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
- **Flux and SNR are measured over a circle of radius `1.75·FWHM`**, each boundary pixel weighed by
  its exact area inside, as photutils'
  [`CircularAperture`](https://photutils.readthedocs.io/en/stable/api/photutils.aperture.CircularAperture.html)
  `exact` method, so neither figure steps with the FWHM.
- **A fitted position's σ is the sandwich covariance** ([White
  1980](https://www.jstor.org/stable/1912934)): the fit's weights are not the inverse of the pixels'
  variance, which the inverse Hessian alone assumes.
- **A region has no maximum area by default**, as SExtractor ships `DETECT_MAXAREA 0`. Refused: a
  limit derived from the FWHM, which needs a profile to turn brightness into area.
- **A background tile reads a bounded sample of its pixels**: its median and MAD are then as precise
  as any stage downstream resolves.
- **A mosaic's noise is the 3σ-clipped RMS of its same-color differences**, as Siril takes a FITS
  image's ([`quantize.c`](https://gitlab.com/free-astro/siril/-/blob/master/src/algos/quantize.c)).
  Refused: a MAD, which on integers moves in steps of one ADU.
- **Kept: two separations.** `deblend_min_separation` says which peaks are two stars;
  `duplicate_min_separation` drops the fainter of two stars nearer than it, photutils'
  [`DAOStarFinder`](https://photutils.readthedocs.io/en/stable/api/photutils.detection.DAOStarFinder.html)
  `min_separation`.

## Registration

- **Lens distortion is corrected by default**: `Auto` fits SIP corrections beside the plain models,
  and the GRIC (Torr 1998, made for nested models) charges each term, so a frame with no lens, or
  too sparse to show one, registers by the plain model it would have had. Between two frames through
  one lens the field left is quadratic, which no homography holds. Refused: off by default, as Siril
  and PixInsight ([distortion](https://www.pixinsight.com/tutorials/sa-distortion/index.html)),
  where it is no choice a score can turn down; SIP candidates alone, which drop a light of few pairs
  a plain model fits.
- **SIP orders are raised one at a time from the last fit**, the lowest from the plain homography,
  as astrometry.net's `solver/tweak2.c`. Refused: a straight fit of the configured order, which
  keeps the frame's middle and extrapolates, tens of pixels off at the corners.
- **The GRIC caps a pair at the final fit's own gate**, χ²₀.₉₉₉(2). Refused: Torr's 4, past which
  many true pairs lie, so the few corner stars that show a lens in a sparse field never repay the
  terms that follow them.
- **The GRIC's scale comes from the most general fit with three numbers a parameter**, or from the
  simplest fit when none has as many. The criterion takes the σ of the noise itself, estimated apart
  from the candidate it scores ([Torr
  2002](https://www.robots.ox.ac.uk/~phst/Papers/IJCV03-model/ijcv03.zip), eq. 43 and 47). Cost: a
  lens in a field of nine or ten matched stars may go uncorrected. Refused: the most general fit
  always, by which a sparse frame with no lens is bent by its own noise.
- **A registration beats chance**: its pairs are held against what a random field of the target's
  star density would give within the same residual, as astrometry.net accepts a match by its odds
  (`solver/verify.c`). Two unrelated dense skies always share some pairs under the best of many
  transforms. Refused: a least share of inliers, which a small overlap fails; a higher
  `min_matches`, which sparse fields fail.
- **Triangles are formed over equally many stars of both frames**, the brightest: a deep frame joins
  neighbours a shallow one does not see. They ask only the model's minimal sample of pairs, and
  `min_matches` holds the fit, which finds the pairs they missed.
- **The ratio tolerance is 0.005**: chance matches grow with its square, and between the brightest
  stars a centroid's error is a tenth of it.
- **The final fit's constants are those of a 2-D residual**: a Cauchy constant of 4 inside a gate at
  χ²₀.₉₉₉(2). Refused: Holland and Welsch's 2.3849, the 95 % of one dimension, whose robustness the
  gate already gives.
- **A position σ the catalogs miss is an excess variance the final fit estimates**, in closed form
  from the median residual, and adds to each pair's own, as Astrometry.net and SCAMP add a
  systematic floor in quadrature. It is 0 where the formal σ explains the residuals.
- **The excess variance is unbiased for the parameters fitted**, as Kanatani divides the residual by
  `rN − p` ([Model Selection for Geometric
  Inference](https://iim.cs.tut.ac.jp/member/kanatani/papers/acmodel.pdf), §4.7). The factor stands
  on the residual, not on the stated σ, which is not fitted. Refused: Torr and Murray's `1 + 5/(n −
  p)`, too wide for the small models and too narrow for SIP orders 3 and 4.
- **A SIP fit's rotation and scale are closed form**: with the terms partialled out, the weighted
  Procrustes angle (Schönemann 1966), then one solve for the terms. Refused: one coupled solve twice
  as tall and twice as wide.
- **A `ReferenceCatalog` owns its stars**, checked and made once for every target; a reference no
  light can register to fails the run as its own error. A `Star` is `Copy`, and a borrow would tie
  the catalog to the frame they were moved out of.
- **The reference proves itself.** Lights are tried in the order of their FWHM, weighed by their
  star count as Siril's weighted FWHM is, until one aligns half of the others, as Siril's two-pass
  registration checks its choice. The tries are bounded, and a light that aligned to an earlier one
  is not tried, so the bound counts fields. Refused: the lowest FWHM alone, which makes a sharp
  frame of another field the whole stack; leaving out the lights of few stars, which hands the run
  to a stray on a denser field.
- **`Aligned` is made apart from the warp**: the two-pass run gathers every light's in an
  `Alignment`, a one-pass worker makes its own. Refused: the catalog inside `FrameRegistrar`, which
  registers again what the trials already did.
- **An anchor is a case of `Reference`**, so a named light and an outside grid cannot both be asked
  for: masters of several filters aligned to one image share its pixels, as by Siril's `-extref=`
  (`src/core/command.c`). One of the lights is still the one the others' gains and backgrounds are
  fitted to.
- **A master starts on a whole pixel of its reference's grid** (`Framing`), so its reference is
  copied and the pixels it shares with another framing are the same, bit for bit. Refused: a
  fractional origin, which interpolates the one frame that needs none.
- **The origin is part of the `WarpTransform`**, so no reader of a warp can leave it out. Refused: an
  output frame beside each warp, which the drizzle, the blot and the result's caller would each add.
- **A SIP warp samples nothing past its source's footprint**: a polynomial turns back far from the
  stars it was fitted to and would sample the source a second time.
- **A union is cut at one reference frame beyond each side**, which only a much larger light or a
  wrong fit passes.
- **The filter is off by default and one-sided** (`FrameFilter`): it judges on what the reference is
  chosen by, and by eccentricity, as Siril's filters do, also off. A light it keeps has its weight
  from its noise. Refused: a weight by sharpness as the default, which costs extended sources SNR.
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
  which takes a star's wing over a low sky for an undershoot and adds flux; no floor as the default,
  as [SWarp](https://github.com/astromatic/swarp) and LSST, which leaves dark rings at clipped stars
  and stays as `Ringing::Kept`.
- **A flagged tap is filled from its neighbours**, by a cubic: a signed kernel needs a value at each
  tap, so LSST interpolates its bad pixels before a warp
  ([`isrTask`](https://github.com/lsst/ip_isr/blob/main/python/lsst/ip/isr/isrTask.py)). Refused:
  dropping the tap and normalizing, which beside a star is off by percents of its peak.

## Combine

- **`Combine` is three cases**: `Median`, `Mean`, `RejectedMean { rejection, small_n, trails }`, the
  reducer chosen once, not per pixel. Refused: `Mean(Rejection::None)`, a "no rejection" spelled
  inside the rejection.
- **No manual weights.** When a caller needs one, the weight rides on the frame, as IRAF
  `imcombine`, ccdproc and PixInsight hold it per frame. Refused: a `Vec` in the configuration.
- **The variance planes state the clipped mean's asymptotic variance** (Huber, *Robust Statistics*,
  §3.2). At few frames it overstates the realized variance where the survivors' own understates it,
  and overstating is the conservative side. Refused: a finite-sample table, which holds for Gaussian
  frames alone.
- **A small-N pixel of one or two samples takes the weighted mean**, whose variance is exact; of
  three or more it keeps the median and states the Gaussian median's small-sample variance. Refused:
  0, which a consumer reads as no data.
- **Each frame is fitted to the set's reference over their own overlap**, as Siril solves its
  overlaps pair by pair (`src/stacking/normalization.c`), and a frame that shares nothing with it
  is named. Refused: the intersection of all frames, which one far frame empties.
- **A light is fitted to the registration reference as it parks**, while both are in memory, and
  stored with its norm; the plan counts the reference as one light more. Refused: fitting after the
  last light is stored, which reads a spilled set once more.
- **A light's gain comes from its matched stars**, the median ratio of their fluxes over an aperture
  of each frame's own FWHM, as Siril takes it for its weights (`src/registration/global.c`) and
  SWarp a photometric scale (`src/field.c`): a ratio of pixels moves with the seeing.
  - A channel with too few pairs, as green and blue behind a filter that passes red alone, takes the
    gain of the best measured channel: the exposure and the haze are the light's, not a color's.
    With no such channel the bright pixels decide, then the gain the frames' domains state, and the
    report counts both.
  - Refused: one route a set, where one sparse light takes the stars from all others; a Deming fit
    over the pixels, which assumes one noise variance where the residual grows with the signal.
- **A frame's background is matched by a quadratic, or by a plane where a quadratic would
  extrapolate**, fitted to tile medians of what is left between the two frames, as LSST matches a
  warp's background by binned differences
  ([MatchBackgroundsTask](https://pipelines.lsst.io/api/lsst.pipe.tasks.matchBackgrounds.MatchBackgroundsTask.html)).
  - The fit's leverage at the frame's corners decides, the usual measure of extrapolation
    ([JMP](https://jmp.com/support/help/en/16.0/jmp/extrapolation-control-metrics.shtml)): panels of
    a mosaic share a strip, where Montage too takes a plane
    ([mBackground](https://irsa.ipac.caltech.edu/Montage/docs/mBackground.html)). Where too little
    is shared for one, the two medians give an offset.
  - Refused: an offset alone, under which a turning gradient widens the spread at a frame's edges
    until the rejection keeps a trail there; a mesh, which follows a nebula when the gain is a
    little wrong.
- **A stack is in the sample domain of its reference**, else in the first a frame declares: the
  header, the scale and the EGAIN state that domain. Refused: the first declared always, which may
  be another frame's than the one the header describes.
- **The stack's scale is that of the frame least noisy once normalized**, and its level that frame's
  mean. The shape of the sky stays the reference's, which was measured over the whole output.
- **Point-source weights divide by the FWHM, not by its square**, and are asked for. The square,
  Siril's `wFWHM` (`src/stacking/median_and_mean.c`), falls behind on the point source and costs an
  extended one more. Refused: as the default, as noise weights alone are exact for a nebula.
- **A saturated sample is a lower bound.** Above the mean of a pixel's unflagged samples it stays
  and flags the pixel; at or below it, it leaves. Refused: leaving it out always, which picks the
  frames by their value and reads a core low; keeping it always, which spoils a set of mixed
  exposures.
- **A sample mostly filled from around its pixel leaves while `min_survivors` better ones remain.**
  Refused: the border's floor alone, which gives the guess a measurement's weight; no weight for any
  sample a bad pixel reaches, as SWarp, which discards nine good ones in ten.
- **A sigma clip's band widens with the image's structure**, by what the medians of the 3 × 3 pixels
  around range over beyond their noise, as DrizCR's tolerance has a derivative term
  ([drizzlepac](https://github.com/spacetelescope/drizzlepac), `drizCR.py`). A clip of single pixels
  "will tend to reject pixels in the cores of stars on the best-seeing exposures" (Bosch et al.
  2018, quoted in [arXiv:2209.09253](https://arxiv.org/abs/2209.09253), §1). Refused: a noise share
  proportional to the signal, IRAF's `snoise`, too small in a star's wings. Not cured: a few frames
  sharper than the rest. A mosaic has no such term, its neighbours being of other colors.
- **Each sample is held to its own σ** under both scales of a sigma clip, as IRAF's `ccdclip` does:
  one σ for all hides an outlier of a precise frame, which weighs the most, behind the noisy ones.
- **The batch clip takes pixels of unequal count**, what a pixel lacks or lost padded to the ends,
  as a run with a few defects rarely has equal counts side by side. The scalar pass is its reference
  and takes the pixels the survivor floor decides.
- **A pixel a first pass cuts nothing of is done there**: a wider band cuts no more, so only the
  others wait for the medians around them.
- **A cut trail takes its faint edges with it when asked** (`TrailGrowth`), as at its edges a trail
  falls below what any test of single pixels sees. The samples a frame lost above the band are read
  as a picture, as LSST finds artifacts in each exposure's difference rather than by a clip
  ([DMTN-080](https://dmtn-080.lsst.io/)), and only its long thin components grow, so the ring a
  star of another seeing leaves grows nothing. Off by default, as it reads a set twice. Not cured:
  two trails crossed in one frame, which are not thin.
- **3σ for lights**, as Siril (`src/core/settings.c`) and ccdproc's `combine`. Refused: 2.5σ, which
  costs exposure at every pixel for a gain where an outlier lies.
- **Three samples take their median**, under every rejection but the CCD model's, which knows the
  outlier of three without a spread to measure: the survivor floor would average a hit in. A trim
  takes the median of four as well, as it takes as many from both ends, and meets
  `StackConfig::min_survivors` by dropping less at both. Flats are clipped as darks are, from four
  frames up.
- **A trim's planes state the trimmed mean's variance**, by Tukey and McLaughlin's winsorized
  squares (*Sankhyā* A 25, 1963). Refused: the survivors' own scatter, which leaves out the tails
  the trim took.
- **A master states the electrons of all its frames as its `EGAIN`**, SWarp's maximum equivalent
  gain (`src/coadd.c`), for the master's own pixels, whatever the grid. The least of the channels',
  and none for a median, whose noise is no fixed share of a mean's. Refused: the reference frame's,
  which overstates a mean's photon noise.
- **A stack's record is part of its header** (`StackRecord`), so a master that is stacked again adds
  the frames it holds and not one. The keywords are Siril's and FITS's own; `EXPTIME` stays what
  each frame was taken at, which a dark is matched on. What one frame does not state is unknown of
  the stack. Refused: a field of `StackProduct`, which a written and reread master would lose.
- **A master carries no plate solution**, its reference's dropped. Refused: carrying it, which
  demosaic, framing and drizzle would each have to move; a second solve, which costs seconds.
- **`RunShape` lives in `frame_store`**: it joins a plan to the storage the run writes, and in
  `memory` it would make the two depend on each other.

## Drizzle

- **A drizzle follows the registered stack**: that stack gives each frame its scale and its weight
  and is clean of what one frame alone holds, so a frame is held to it on its own pixels, then
  dropped into the run's one set of sums. As DrizzlePac's median, blot and final drizzle, and
  [PixInsight](https://www.pixinsight.com/developer/pcl/doc/html/classpcl_1_1DrizzleData.html)'s
  drizzle data. Refused: a drizzle in the warp's place with the drizzled frames clipped, as Siril
  does, which costs clean undersampled stars flux, as their samples differ by their phase in the
  drop.
- **The noise a pixel is held to knows the seeing**, by the stack's own dispersion over its modelled
  variance. DrizzlePac's bands are made for a telescope whose stars do not change, and under a
  changing seeing they cut clean stars. Refused: a wider step to the neighbours, which still cut
  them.
- **A stack that rejects nothing judges nothing**: it holds a share of each hit, and holding a frame
  to it would cut the good pixels beside the bad ones.
- **A pixel at its bound leaves where the stack pixel under it holds a measurement**, as a mean
  cannot use a lower bound beside values. Beside a clipped star of the stack it leaves only when it
  lies no higher than the stack there, as a long exposure clips where a short one does not. Refused:
  the bounds of every stack pixel within the blot's reach, which kept hits beside a clipped star.
- **A frame's own trails stay out of its drizzle** as they stayed out of the stack, by the stack's
  marks. Refused: growing them again on each frame's own pixels, a second search for what the stack
  found.
- **A mosaic is stacked demosaiced and dropped by color**: the demosaiced frames measure its scale and
  its outliers, and no color of the output is interpolated from another.
- **A registered run drizzles only when asked**, a mosaic too, and hands back both masters, as
  `Stack Lights` computes a plane for a reader of its output alone. Siril (`-drizzle`) leaves it to
  the caller too: few or undithered lights leave holes in red and blue.
- **A run that drizzles keeps what each light drops from beside its warped frame**, and the plan
  prices it. Refused: the light decoded and calibrated again after the stack, twice the I/O and the
  work.
- **The sums hold a plane only for what was asked for.**

## Image ops

- **A fill takes no part in a statistic or a filter and keeps its value; a map of each sample by
  itself treats it as any.** A filter mixes pixels, so a border no frame reached would bleed into
  the sky beside it; a curve, a gain or a shift spreads nothing.

## Ownership

- **One stored frame, one struct**, `StoredFrame`, with its image's descriptor and metadata, and a
  set reads its shape and metadata off its frames. Refused: a context beside the frames that states
  both again, which can disagree with them.
- **`FileSet` is `ingest`'s**: the store knows planes, tiers and the decode cache, not how a run is
  configured.
- **Workers return counts, they do not share them**, as rayon's `map` and `collect` gather. Refused:
  atomics the workers share, right but a side channel the report depends on.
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
