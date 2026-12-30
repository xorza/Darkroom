# Performance journal

What was measured, what was tried and why it was kept or refused, so no idea is tried twice.

## Hosts and noise floors

- **x86**, a mobile AMD CPU: atomic cases pinned to one core with `taskset`, integration cases on
  every core. A/A within ±1.5 %. Two builds move the shortest kernels, whose code did not change, by
  ±5–20 %, which an A/A of one binary does not show.
- **Mac**, a fanless Apple laptop: no pinning, and it heats through a round, so A/A reaches +40 % on
  the second side. ABBA order, 20 s idle before each run, three rounds for a verdict.
- **RAM**: `cargo bench-all` takes 5 to 9 GiB above idle, so one build at a time; on the Mac it fits
  in 8 GiB with `CARGO_BUILD_JOBS=4`.

## Ideas

Ratios are time after over time before.

### Kept

- **The exact quotient by a full scale without a divide** (`F32x8::div_scale`, AVX2): a reciprocal and
  one fused correction are correctly rounded for every `u8` and `u16`, held by a test on every tier.
  Convert to `f32` 0.63–0.70. Refused in blend, 1.00–1.16: its float pipes are busy and the divider
  runs beside them.
- **NEON's `fmin` for a bound positive in every lane** (`F32x8::min_positive`): contrast `f32` 0.83,
  blend `f32` 0.88–0.95.
- **A blend in place of its destination**: integer blends 0.94–0.96 in cache, a full frame 0.85–1.0.
- **A similarity under SIP in closed form**, the terms partialled out once: the final fit 0.55, a
  registered pair 0.90.
- **A glyph's center derived from its node's place**, nothing stored for a node out of view: the
  editor frame over 1,000 nodes 0.60 → 0.37 ms.
- **The entries of a replaced archive copied as they lie**: a repeated save of 1 GB of bundled FITS
  files 10.8 → 0.41 s.
- **A fragment's nodes bound before what feeds them**, as 70 % of a duplicate was the cycle walk of
  each wire: duplicate 1,000 nodes 14.2 → 5.3 ms.
- **A drizzle's band scans the columns its outline spans**, not whole rows: a frame turned by 10° costs
  what an upright one does, where the point kernel took nine times as long.
- **Plain disjoint sets a strip**, in place of one shared atomic set: labeling 0.56–0.60.

### Refused

- **A pair gather for RGBA `u8` affine taps**, by reasoning: its four gathers a block are already
  cheaper than the 16 loads and 24 shuffles of a load-and-transpose.
- **NEON's `ld3` + `st4` to append a fourth `u8` channel**: 1.01.
- **Naming the affine step's eight samples instead of looping over them**: 0.985–1.010, as the spills
  are not on the critical path.
- **NEON RGBA `f32` affine in pixel layout**: 0.816 in cache and 0.953 at full frame, for a kernel shape
  per Isa, which `crates/simd/AGENTS.md` refuses.
- **An early return of the ringing floor** once one lane lies below it: 1.02–1.04.
- **The scan for an unrepaired photosite run in parallel**: 0.966 of RCD, under the 5 % set for it.
- **A light's mosaic parked and demosaiced again in the warp**: 1.08 for the spilled stack, as part of
  a set stays in memory and the second demosaic leaves fewer frames there.

lumos's convolution, median filter and threshold mask were profiled on x86 with no idea left.

## Baselines, 2026-12-24

On the Mac, at `b3b534f15` or within two days of it, criterion's middle estimate.

| Case | Time |
|---|---|
| `integration/editor_frame/large_graph`, cached / pan | 0.37 / 0.46 ms |
| `integration/edit/cpu`, 1,000 nodes, delete / duplicate / undo | 6.51 / 5.29 / 0.73 ms |
| Pack Resources, 100 files of 50 MiB in the page cache | 4.1 s |
| `integration/detect/typical` | 99.8 ms |
| `detection/labeling/frame`, typical / dense | 0.311 / 0.965 ms |
| `integration/register/pair` | 31.4 ms |
| RCD of a 24 MP mosaic, clean / flagged | 85.7 / 108.2 ms |
| `integration/warp/lanczos3`, mono / RGB / mono flagged / RGB with SIP | 87.5 / 166.5 / 123.9 / 179.5 ms |
| `drizzle/accumulate/frame`, point / square / Gaussian / Lanczos | 364 / 805 / 1,528 / 1,271 ms |

**Ten X-Trans lights stacked with each detection preset**, in a test build, the master's stars found by
one detector for all:

| Preset | Stars a light | Pairs | rms, px | Master's stars | Their FWHM, px | Time, s |
|---|---|---|---|---|---|---|
| Default | 4,833 | 3,842 | 0.3624 | 13,271 | 2.174 | 28.8 |
| Wide field | 4,832 | 3,843 | 0.3633 | 13,532 | 2.178 | 29.3 |
| High resolution | 2,856 | 2,242 | 0.3362 | 13,350 | 2.177 | 33.6 |
| Crowded field | 5,604 | 4,359 | 0.3660 | 13,605 | 2.178 | 36.2 |
| Precise ground | 2,451 | 1,965 | 0.3658 | 12,704 | 2.201 | 40.6 |

**A star's core clipped in the 3 sharpest of 10 frames**, drizzled at scale 2 with the light preset.
Flux against the same frames unclipped, by the FWHM and by how the seeing spreads over the set:

| FWHM | ±5 % | ±15 % | ±25 % |
|---|---|---|---|
| 2 px | −0.12 % | −0.55 % | −2.91 % |
| 3 px | −0.07 % | −0.19 % | +0.30 % |
| 4 px | −0.03 % | −0.15 % | −0.02 % |
| 6 px | −0.03 % | −0.25 % | −0.66 % |
