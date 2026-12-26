# Performance journal

The hosts and the noise floors hold for every section. The numbers and ideas of the simd work come
first, then the [baselines of 2026-12-24](#baselines-2026-12-24).

Target of the simd work: the `simd` crate and the kernels built on it, in imaginarium (convert, blend,
contrast_brightness, affine_warp) and lumos (sum, convolution, threshold mask, median filter,
centroid, background mesh, demosaic, wavelet, stretch, warp). Branch `perf-simd` from
`3e68f1aa1`, against `master` (`dbfb50926`).

## Hosts

- **x86**: a mobile AMD CPU. Atomic cases pinned to one core with `taskset`; integration cases on
  every core.
- **Mac**: a fanless Apple laptop, macOS: no core pinning; runs drift by a few percent with
  temperature, so a Mac verdict needs three rounds.

## Build RAM peaks

- x86, `cargo bench-all` (darkroom, imaginarium and lumos bench binaries, fat LTO): 11.4 to
  15.3 GiB system-wide used, from about 6 GiB idle. One build at a time.
- Mac, the same with `CARGO_BUILD_JOBS=4`: fits in 8 GiB; one build at a time, none while it
  benches.

## Noise floors

- **x86**, atomic cases pinned to one core, min of two runs a side: A/A within ±1.5 %.
- **Mac**, integration convert cases, base first in every round: A/A up to +40 % on the second
  side, the fanless Apple laptop heating through a round. Fixed by alternating the order (ABBA) and 20 s of
  idle before each run; a Mac verdict takes three rounds.

## Current numbers

Branch start `3e68f1aa1` against master `dbfb50926`, min of two runs a side:

- **x86**: 226 cases — 76 faster, 147 within ±4 %, 3 slower: `atomic/contrast_brightness`
  `mono_f32` +5.6 % (0.29 → 0.31 µs), `atomic/convert` `rgba_u8/rgb_u8` +6.9 % (0.37 → 0.39 µs),
  and lumos's scalar `threshold_mask/row/scalar/6000` +13 %, a reference no production path runs.
- **Mac**, ABBA, three rounds: 226 cases — 54 faster, 131 within ±4 %, 41 slower. In cache:
  contrast `rgb_f32` +52 % and `mono_f32` +8 % (the exact clamp, see the ideas), affine RGBA
  `f32` +12 % and `u16` +6 %, convert `mono_u8/mono_f32` +14 % and `rgb_u8/rgba_u8` +12 %. At full
  frame: affine RGBA `u16` +19 %, blend `rgba_u8` +24 %, and conversions of `rgba_u16`,
  `rgba_f32` and `mono_u8` sources +4 to +69 %, scalar paths among them, within the Mac's
  full-frame A/A of up to +50 %; lumos's lanczos3 warps +6 to +10 %.

Final, tip `94dbf4eee` against master, time ratio min / median / max per group:

- **x86**, atomic pinned, two rounds: affine 0.43 / 0.50 / 0.57, blend 0.48 / 0.53 / 0.75,
  contrast 0.70 / 0.99 / 1.06, convert 0.59 / 0.96 / 1.14; full frame affine 0.45 / 0.96 / 1.00,
  blend 0.34 / 0.83 / 1.00, contrast and convert 0.98–1.01. Above 1.04 only four sub-µs cases whose
  code this loop left alone (contrast `mono_f32`, convert `rgba_u16/rgba_u8`, `rgba_u8/rgb_u8`,
  `rgba_u8/rgba_u16`), within the cross-build noise.
- **Mac**, ABBA, three rounds: atomic affine 0.77 / 0.92 / 1.14, blend 0.85 / 0.90 / 0.95,
  contrast 0.72 / 0.87 / 1.19, convert 0.89 / 1.00 / 1.11. Above 1.04 in cache: affine RGBA `f32`
  1.14 and `u16` 1.07 (the redesign), contrast `rgb_f32` 1.19 (from 1.52; the exact clamp's
  compare-select), convert `mono_u8/rgb_u8` 1.10 and `rgb_u8/rgba_u8` 1.11 (the store is not the
  cause, see the ideas). Full frames 0.24–1.66, within the Mac's full-frame noise.

## Ideas

- **Exact quotient by the full scale without a divide.** The `u8`/`u16` → `f32` paths of blend
  and convert divide by 255 or 65535 for bit-exactness; `vdivps` and its neighbours lead the blend
  RGBA `u8` profile. The reciprocal's product and one fused correction, `q + r · (v − q · d)`,
  give the correctly rounded quotient for every integer of `[0, 255]` and `[0, 65535]`: checked
  exhaustively in exact rational arithmetic (the product alone errs on 126 and 512, as the code
  comments say), and by a test on every tier. Built as candidate 1.
  - x86 candidate 1, blend and convert: convert `u8`/`u16` → `f32` 0.63–0.69 in cache, parity at
    full frame; blend `u8` 1.00–1.08 and `u16` 1.08–1.16 slower. Blend's float pipes are busy,
    and the divider runs beside them: the divide's work moved onto the busy pipes. **Kept for
    convert, rejected for blend.**
  - x86 candidate 2, convert alone: 0.64–0.70 for the six pairs. Unchanged code moved ±5–20 %
    between the two builds (blend `f32` 0.89–0.95, sub-0.5 µs `u16`/`u8` pairs 1.04–1.21): the
    cross-build noise floor of the shortest kernels, which an A/A of one binary does not show.
- **A pair gather for RGBA `u8` affine taps.** Not tried: pinned to one core the warp takes about
  1.8 cycles a pixel, so its four `vpgatherdd` a block are already cheaper than the 16 loads and
  24 shuffles a load-and-transpose would take.
- **NEON `fmin` for a positive bound.** The NEON `f32` contrast loop is 12 vector instructions a
  group, each `min` and `max` a compare and a bit select. For a bound positive in every lane
  (`+∞` included) `fmin` is the specified compare-select, a NaN included; only a NaN or zero bound
  differs. `F32x8::min_positive` states that contract, NEON takes `fmin`: 10 instructions a group
  in contrast's and blend's `f32` clamp. Built as candidate 3, with candidate 2, for the Mac.
- **Kept, commit `2157e92a5`: `F32x8::div_scale`**, the corrected reciprocal on AVX2 alone. Kept
  set against base: x86 convert to `f32` 0.63–0.70; Apple laptop `u8` → `f32` 0.87–0.94 (the widening byte
  load), `u16` → `f32` at parity.
- **Kept, commit `94dbf4eee`: `F32x8::min_positive`**, NEON's `fmin`. Apple laptop: contrast `f32`
  0.83–0.84, blend `f32` 0.89–0.94; x86 unchanged.
- **NEON `append_fourth_u8` as master's `ld3` + `st4`.** Apple laptop `rgb_u8/rgba_u8` and `mono_u8/rgba_u8`
  1.007–1.012: neutral. **Rejected.** The +12 % against master in this case is not the store.
- **No array loop over the pair gather's samples, NEON and AVX2.** The NEON `f32` RGBA affine step
  holds 75 vector stack accesses in about 560 instructions; naming the eight samples and their
  masks instead of looping changed nothing measurable: Apple laptop affine 0.989–1.010, x86 0.985–1.002.
  **Rejected**: the spills are not on the critical path.
- **NEON RGBA `f32` affine in pixel layout.** A redesign: a kernel shape per Isa, against
  `crates/simd/AGENTS.md`. Spiked: Apple laptop in cache 0.816 of base, below master; full frame 0.953.
- **lumos's kernels.** Profiled on x86 (convolution, median filter, threshold mask): inlined into
  their loops, no call left out of line, at parity with master on both hosts. No idea left.
- **An early return of the ringing floor**, `value` as soon as one of its eight lanes lies below it, in
  place of their scalar minimum: three ABBA rounds of `integration/warp/lanczos3` on the Apple laptop,
  mono 1.037 of the time, RGB and flagged mono 1.017. **Rejected.**
- **A similarity under SIP in closed form**, the constant and the terms partialled out once as for a
  rotation, in place of one coupled solve twice as tall and twice as wide. **Kept.** Apple laptop,
  two AB rounds: `registration/final_fit/similarity_sip` 7.08 → 3.89 ms, `integration/register/pair`
  34.9 → 31.4 ms, both over the fixtures drawn anew that day.

## Baselines, 2026-12-24

At `b3b534f15`, on the Mac unless a line names another host, criterion's middle estimate. A spike is
a prototype timed and taken back out.

- **An editor frame over a graph of 1,000 nodes and 1,998 wires, 10 nodes in view**, on the CPU
  (`integration/editor_frame/large_graph`): `cached` 0.59 ms and `pan` 0.67 ms, where the 1280 × 720
  pipeline document takes 0.12 and 0.14 ms. Two spikes, ABBA:
  - A glyph's center derived from its node's place and its offset, with nothing stored for a node out
    of view and no rule yet for a ghost wire's ends: 0.24 ms less in both cases.
  - The cull asked before a node's declaration is resolved: 0.04 ms less in both cases, alone or on
    top of the first.
  - The first is in the code, with the rule for a ghost wire's ends: `cached` 0.60 → 0.37 ms and
    `pan` 0.68 → 0.46 ms.
- **Pack Resources over 100 files of 50 MiB**: 4.1 s, and 3.9 s with every copy there already, all in
  one frame. The files were in the page cache, so a cold disk takes longer.
- **A save of a `.darkroomz` that bundles 20 FITS files of 50 MiB**, 16-bit noise that deflates to
  59 %: 10.9 s, and 10.8 and 10.7 s for the two saves after it with nothing changed. With the
  entries of the replaced archive copied as they lie, and noise that deflates to 70 %: 0.41 s for
  each of the three saves after the first.
- **Detection and registration of the dataset's first and last X-Trans lights**
  (`cargo real-data register_two_lights -- --nocapture`, the precise ground preset): 2,307 and 2,567
  stars, 1,568 matched pairs, and a final fit of 0.3557 px rms, 0.3476 px with the SIP correction.
  - It was 2,090 and 2,362 stars, 1,447 pairs, 0.3551 and 0.3454 px. A tile sampled over all its
    columns puts 5.0 and 4.8 M pixels above the threshold in the two, where a stride in phase with the
    rows put 5.7 and 4.1 M there; with the sky's error counted as a median's, which the SNR of 15 the
    preset asks for reads against, that made 2,044 and 2,062 stars and 1,333 pairs, 0.3558 and
    0.3455 px. Channels weighed by their photosites as well as their noise make the rest.
- **The noise estimate's share of a detection**: 3.7 ms for one 4096 × 4096 plane
  (`noise/frame/mrs_estimate`), 99.8 ms for `integration/detect/typical`, which is one channel and
  measures none this way. On a 24 MP RGB frame, spiked, the three channels take 8.6 of a detection's
  113 ms, 7.6 %.
- **RCD of a 24 MP mosaic**: 85.7 ms with no flags, 108.2 ms with 0.1 % of its photosites repaired
  defects and 24 clipped (`rcd/rggb_flagged`). The scan for an unrepaired photosite run in parallel,
  spiked: four ABBA pairs, 0.951 to 0.981 of the time, 3.4 % less over all, so not taken: 5 % was set
  for it.
- **Labeling**, `detection/labeling/frame`: 0.311 ms typical, 0.965 ms dense, with plain disjoint sets
  a strip in place of one shared atomic set, which took 0.517 and 1.72 ms beside it.
- **Warp**, `integration/warp/lanczos3`: mono 87.5 ms, RGB 166.5 ms, mono flagged 123.9 ms, RGB with
  SIP 179.5 ms.
- **The final fit of a similarity with SIP** over 3,000 stars: 4.67 ms.
- **`min_positive` in the `f32` clamp of contrast and blend**, where a plain `min` stands: three ABBA
  rounds, NEON in cache. Contrast 0.834 of the time for each layout; blend 0.875 to 0.898 for normal,
  add, subtract and multiply, 0.911 to 0.914 for screen, 0.942 to 0.945 for overlay. In µs, before
  and after: contrast RGBA 2.13 and 1.77, blend normal RGBA 2.83 and 2.49.
  - It is in the code, with a blend in place of its destination: integer blends 0.94 to 0.956 of the
    time in cache, a full-frame blend 0.85 to 1.0, two ABBA rounds.
- **Tests over 1 s**, two runs of `cargo gate-test`, all in `lumos`, in seconds:

  | Test | First | Second |
  |---|---|---|
  | `linear_lights_drizzle_after_their_stack` | 3.84 | 4.02 |
  | `calibrated_lights_on_disk_…_around_a_named_reference` | 2.99 | 2.69 |
  | `mosaic_lights_drizzle_by_color_after_their_stack` | 2.67 | 3.59 |
  | `stars_of_one_color_keep_their_flux` | 2.54 | 1.22 |
  | `a_flagged_pixel_reads_what_its_neighbours_interpolate` | 2.48 | 2.28 |
  | `every_pixel_follows_the_rules` | 2.17 | 2.28 |
  | `rendered_frames_register_to_the_transform_…` | 2.05 | 1.31 |
  | `unrelated_skies_do_not_register` | 1.23 | 1.29 |
  | `calibrated_lights_on_disk_…_around_the_found_reference` | 1.21 | 1.02 |
  | `ram_and_streaming_tiers_produce_identical_stacks` | 1.11 | 1.14 |

- **A star's core clipped in the 3 sharpest of 10 frames**, drizzled at scale 2 with the light
  preset. Flux of the core against the same frames unclipped, by the FWHM and by how the seeing
  spreads evenly over the set:

  | FWHM | ±5 % | ±15 % | ±25 % |
  |---|---|---|---|
  | 2 px | −0.12 % | −0.55 % | −2.91 % |
  | 3 px | −0.07 % | −0.19 % | +0.30 % |
  | 4 px | −0.03 % | −0.15 % | −0.02 % |
  | 6 px | −0.03 % | −0.25 % | −0.66 % |

  Two spikes: the saturation flag written after the clip, for a kept sample alone (a), and with it the
  flag read off the one stack pixel under the frame's, not off all the blot's taps (b).
  - Neither changes a number of the table, as the clip cuts none of these cores.
  - A trail of 48 clipped, flagged pixels in one frame of ten: today none is left out and a cell is
    off by 14.9; with (a) all 48 are, and the worst cell is off by 0.0017. (b) adds nothing.
  - Three frames sharper than the other seven, which agree within 2 %, at 4 px: (a) again changes no
    flux. (b) moves the core, without and with the rejection of outliers: by −0.14 and −0.16 % at
    15 % sharper, −4.0 and −9.9 % at 30 %. With the rejection that is nearer to the unclipped
    frames, +0.2 % where it was +11.1 %, as the rejection cuts most of those cores there too, 2,388
    pixels of them: the flag keeps flux the rejection would lose.
- **Ten X-Trans lights stacked with each detection preset**, in a test build. The master's stars are
  found by one detector for all:

  | Preset | Stars a light | Pairs | rms, px | Master's stars | Their FWHM, px | Time, s |
  |---|---|---|---|---|---|---|
  | Default | 4,833 | 3,842 | 0.3624 | 13,271 | 2.174 | 28.8 |
  | Wide field | 4,832 | 3,843 | 0.3633 | 13,532 | 2.178 | 29.3 |
  | High resolution | 2,856 | 2,242 | 0.3362 | 13,350 | 2.177 | 33.6 |
  | Crowded field | 5,604 | 4,359 | 0.3660 | 13,605 | 2.178 | 36.2 |
  | Precise ground | 2,451 | 1,965 | 0.3658 | 12,704 | 2.201 | 40.6 |

- **The load of an uncompressed 12 MP, 12-bit DNG with LibRaw's pixel store zeroed**
  (`LIBRAW_CALLOC_RAWSTORE`), alternating rounds of 150 to 200 loads, medians: Mac 43.2 to 43.6 ms as
  it is and 43.2 to 43.9 ms zeroed; x86 63.2 to 63.8 ms and 64.4 to 65.1 ms, 2 % more.
- **A folder watch that hears its own reads**: on Linux, a copy of the library scanner's loop over
  `notify` 9.0.1, its files read and not parsed, on a folder of two documents nobody touched, starts
  3,533 scans in 60 s, one a frame at 60 Hz, and reads 397 MB (base not recorded). Every event is an open.
- **A sync on a network share, macOS**: on a WebDAV mount `F_FULLFSYNC` fails with `ENOTTY` (25) for a
  file and for a folder, and plain `fsync` succeeds for both. No SMB share was measured, and no macOS
  before 13.4 was at hand to start the packaged app on.
- **An edit of 1,000 nodes**, `integration/edit/cpu` on the Mac, base `12240be1b`, in ms: delete all 6.48,
  duplicate all 14.2, undo the delete 0.72. 70 % of the duplicate was the cycle walk of each wire. With a
  fragment's nodes bound before what feeds them: 6.51, 5.29 and 0.73, all under a frame of 8 ms, so one
  intent for all nodes was not built.
- **A drizzle of a frame registered with SIP**, `drizzle/accumulate/frame` on the Mac, base `12240be1b`,
  in ms, before and after a band scans the columns its outline spans and not whole rows. The base
  at 90° was timed for one kernel:

  | Kernel | as registered | turned 10° | turned 90° |
  |---|---|---|---|
  | Point, 0.8 | 409, 364 | 3,577, 392 | 11,983, 350 |
  | Turbo, 0.8 | 503, 453 | 3,911, 484 | not run, 415 |
  | Square, 0.8 | 830, 805 | 4,376, 918 | not run, 636 |
  | Square, 1 | 955, 911 | 4,464, 1,020 | not run, 697 |
  | Gaussian, 0.8 | 1,454, 1,528 | 4,408, 1,330 | not run, 998 |
  | Lanczos, 1 | 1,278, 1,271 | 4,552, 1,122 | not run, 816 |
- **Parking a light's mosaic and not its demosaiced frame**, to demosaic it again in the warp, on the Mac:
  the spilled RGGB stack takes 12.1 s against 11.2 s, 8 % more, so it was not built. Part of a set stays in
  memory, so fewer bytes are saved, and the second demosaic held in the warp leaves fewer frames there. For
  X-Trans the second demosaic takes 209 to 572 ms and the bytes it saves about 130 ms.
