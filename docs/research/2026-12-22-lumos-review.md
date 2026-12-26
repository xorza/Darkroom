# Lumos against other stackers: measurements

What the review of lumos against other stackers rested on; the decisions it led to are in
`crates/lumos/AGENTS.md`. Every accuracy figure comes from a throwaway copy of the crate,
built with `release-dev`; the shipped code was not changed. "Real lights" are the ten bundled
X-Trans lights (24 MP, FWHM 2.79–2.90 px) with their bundled masters. The rest is synthetic, with
known truth and fixed seeds. σ is one frame's noise, σ_master is σ/√N. Reference sources are the
clones `crates/lumos/scripts/clone-refs.sh` makes in `crates/lumos/.tmp/refs`, named here by project and path.

Nothing here compares a lumos master with one another program made from the same frames. The real
set has steady seeing, no strong gradient and no cooled sensor. x86 was not measured, and the
proposals were measured one at a time, not together.

## The default stack of the real lights

Star flux and FWHM of the master, relative to the first row. All ten lights stacked, around light 0.

| normalization, clamp, clip | flux R / G / B | FWHM px |
|---|---|---|
| `None`, no clamp, 2.5σ | 1.000 / 1.000 / 1.000 | 2.858 |
| **`Global`, clamp 0.3, 2.5σ (default)** | **1.254 / 1.345 / 1.200** | 2.902 |
| `None`, clamp 0.3, 2.5σ | 1.018 / 1.016 / 1.013 | 2.906 |
| `Global`, no clamp, 2.5σ | 1.229 / 1.321 / 1.209 | 2.862 |
| `None`, no clamp, 3σ | 1.005 / 1.003 / 1.003 | 2.863 |
| the same, `Auto` FWHM, eccentricity 0.95, roundness 2 | 1.005 / 1.004 / 1.003 | 2.864 |

A common factor is harmless; the difference between channels is not: 7 % greener against red, 12 %
against blue. The relaxed star filter matches about 7000 stars a light in place of about 350 and
leaves this master as sharp as before.

## Normalization

- The ten lights' matched-star aperture ratios are 0.94–1.01 in every channel. The fitted gains of
  the other nine, relative to one of them, are 1.18–1.45, 1.18–1.66 and 1.04–1.46 (R, G, B). The
  median-ratio seed reads 0.94–1.05; the Deming step after it reads 0.66–1.09 and states 0.3 %.
- Seeing alone, equal exposures, reference FWHM 3.0, Moffat β 3, gain error:

  | frame FWHM | pixel fit, stars only | pixel fit, bright nebula | aperture 1.75 × own FWHM |
  |---|---|---|---|
  | 2.5 | −17 % | −1.8 % | +0.3 % |
  | 3.3 | +10 % | +0.6 % | −0.1 % |
  | 4.2 | +44 % | 0.0 % | −0.2 to −0.6 % |

- On a field with no star the fit returns gains up to +325 % from equal frames.
- A sky gradient that turns 180° through 20 frames, 10 % of sky peak to peak: corner noise 1.341
  σ_master with one offset a frame, 1.079 with a quadratic match; a 5σ trail leaves 1.02 against −0.03.
- I/O of a spilled run of 200 lights of 24 MP: 152 GiB written, 241 GiB read, 89 GiB of it by the
  normalization (derived from the plane layout).
- Weights against the per-frame matched-filter bound, half the frames at FWHM 2.5 and half at 5, point /
  extended source: `1/(gσ)²` 0.906 / 1.000; divided by FWHM 0.968 / 0.949.

## Warp

Lanczos3, flux inside 8 px of a pixel-integrated star against the star unwarped, mean over 144
phases. Two separate tests gave the ranges shown:

| FWHM px | sky / peak | no clamp | clamp 0.3 | floor at the nearest 4 × 4 |
|---|---|---|---|---|
| 2.0 | 0 | 0.00 % | +5.7 to +6.2 % | +0.33 % |
| 2.5 | 0 | 0.00 % | +2.9 % | +0.02 % |
| 3.0 | 0 | 0.00 % | +1.5 % | 0.00 % |
| 2.0 | 0.05 to 0.10 | 0.00 % | +0.7 to +0.9 % | +0.33 % |

- A flat field at a half-pixel phase has a lobe ratio of 0.409, so the clamp acts on 49 % of phases of plain sky.
- One flagged pixel within 3 px of a star, FWHM 3, RMS error in % of its peak: 2.9 with the tap
  dropped, 0.54 with it filled by a cubic; 11–15 where coverage is below 0.6. Leaving out samples
  under 0.9 coverage: 1.2 and 0.14.

## Rejection

- Efficiency on clean samples, N = 10 / 30 / 100: 2.5σ 93.5 / 92.8 / 92.6 %; 3σ 98.1 / 98.2 / 99.0 %.
  The large-N limit is Z·tv: 0.900 and 0.971.
- Aperture flux and central pixel of a star in 30 frames against the mean of the noiseless ones:
  20 % of frames at FWHM 4.5 and the rest at 3, 500 e⁻ peak, +3.1 / +12.4 %; with the structure
  term +0.03 / +0.1 %. Seeing scatter 20 %, 40 000 e⁻: −1.8 / −4.0 %; with it −0.27 / −0.8 %. A
  minority of *sharper* frames is not cured: the peak stays 16 % low.
- A core that saturates in part of 30 frames, seeing scatter 15 %, true level 0.9 of saturation:
  −20.6 % and unflagged today; −6.5 % and flagged with the saturated samples kept as bounds.
- Three darks, one hit of 50σ, bias-or-dark preset: rms 28.9 σ_master, 1.73 for the median.
- 20 frames, 80 % at twice the noise, a 6σ hit in a precise frame: rms 1.57 of the optimum today, 1.14 with
  each sample scaled by its own σ.
- Trail of 20σ peak, FWHM 4 px, N = 10: 0.36 σ_master stays 4 px off its axis; 0.02 with the frame dropped to 3 px past its last rejected pixel.
- Trim 10 %: inverse variance 1.18, dispersion 0.55–0.63 of the true value.
- Linear fit and sigma clip at one threshold: equal to 0.3 points of efficiency and 0.01 of rms in every case.

## Drizzle

- Nine frames of one true gain, `gain − 1`, worst: Bayer ×2 at FWHM 2, 38 %; mono ×2, 3.9 %; the same frames warped, 0.46 %.
- Star flux after rejection against no rejection, no outlier present, FWHM 1.5, 12 frames: 2.5σ clip
  −1.87 %, winsorized 3σ −1.06 %, mask by a blotted master +0.001 %. RMS error in star regions with
  cosmic rays: 2 to 11 times less with the mask.
- A 24 MP Bayer light at scale 2 is stored as 3.31 GiB, 37 times its calibrated mosaic.
- Noise of a large aperture at scale 2, pixfrac 0.8: 2.02 times the sum of the variance plane.

## Demosaic

- Red star flux error with gains of 1, sensor response R/G = 0.5: RCD +22.9 / +9.6 % at FWHM 2 / 3,
  Markesteijn +26.3 / +15.8 %; balanced: −1.3 to −0.4 %. Gains measured from the light's own stars bring +22.2 % to −1.0 %.
- A star that emits in Hα alone, 60 dithered frames, FWHM 2: RCD −33.5 %, Bayer drizzle −0.1 %. Noise per pixel twice as high, over 8 × 8 px +9 %.
- Clipping changes a pixel by more than 0.1σ only within 5 px (RCD), 6 (Markesteijn, one pass), 8 (three); the flag spreads to 10, 11 and 16.
- Aperture variance over the summed plane's: 1/d for a colour sampled at density d: 4, 2, 4 on Bayer; 4.5, 1.8, 4.5 on X-Trans.

## Detection and centroids

- Real lights, default filter: 314–371 pairs matched a light; halves of the pairs give warps 0.15–0.38 px apart. Eccentricity
  0.95 and roundness 2: 6919–7095 pairs, 0.033–0.059 px. The brighter stars' median eccentricity is 0.75.
- Synthetic lights at eccentricity 0.7: 2 of 1089 stars kept, registration refused.
- Position RMS with `Fixed(4)` / `Auto`: 0.0158 / 0.0122 px at FWHM 2, 0.0588 / 0.0404 at 8, 0.0947 / 0.0565 at 11.
- Clipped cores of radius 3.8 px, 100 stars: 11 kept; radius 12: 19 kept, median 4.4 px off. Threshold barycentre: 0.004–0.050 px on every star.
- Real lights, fitted presets: 21 800 candidates fitted for 346 kept.
- Default centroid: 1–10 % above the Cramér-Rao bound up to SNR 50. Its stated σ is 1.8 times too small at SNR 50 without the frame's gain, 1.01 with it.
- SNR of a demosaiced star is stated up to 1.35 times too high.

## Registration

Synthetic catalogs, 6000 × 4000 px, about 1000 stars unless said.

- SIP order 3, lens of 40 px at the corner with a quintic of −20, 300 px re-pointing: corner error 4.19 px at a reported RMS of 0.27. Orders
  raised one at a time with the gate opened again: 0.066 px. Order 4, 100 px lens: 40.2 against 0.081.
- Lens of 40 px, 30 px dither, about 150 stars: plain 0.279 px, order 3 0.269, orders 2 to 4 0.061. No lens: identical results.
- Fields of two unrelated skies accepted, of 200: 7 at 1000 stars, 13 at 2000; `wide_field` 34 at 2000. Score of the proposed test: chance ≤ 30.3, true pairs ≥ 544.
- Target limit 5 / 8 times brighter than the reference's: 65 / 14 % register; 100 / 91 % with equal star counts.
- Pairs that share 8 stars: 79 % register, 98 % with the vote gate at 4.
- Triangle ratio tolerance 0.003 / 0.005 / 0.01 / 0.02, right registrations of 200: 198 / 188 / 158 / 86 for 1500 stars over 6000 px sharing a
  quarter, 200 / 200 / 193 / 143 for 600 over 4000 px sharing 0.3; 200 for nearly all of six denser or fuller fields, position errors to 0.3 px.
- Weight constant 4 and gate χ²₀.₉₉₉: 1.033 → 1.004 of the ideal error at 500 stars, 1.126 → 1.066 at 15.
- Passes a registration at 1e-9 / 1e-4 px: 72 / 30, 49 / 19, 49 / 20.
- Two stray lights in twelve, sharper than the rest: the run returns a stack of the two strays.

## Calibration and noise

- Dead pixels found in a flat: two columns on mono 4 of 1024, four columns on Bayer 16 of 2048, a 6 × 6 block 4 to 28 of 36. Mesh screen with a
  ring check: all, no false one.
- Dark scale on the real lights: 1.2 % lower than one ring for both frames gives, in ten of ten. Synthetic, 20 % hot pixels: 0.961 against 0.994 of a true 1.
- Its stated error against its scatter, heavy-tailed hot pixels: 0.0020 against 0.0070; sandwich form 0.0079.
- Five flats: median 1.43 times the mean's variance, Winsorized 1.02.
- Mosaic noise by MAD on integer samples moves in steps of 1.05 ADU: 0.79 to 1.82 of the truth; a 3σ-clipped RMS 0.99 to 1.013, with half the MAD's variance.
  All ten real lights read one identical σ a colour.
- Cosmic-ray pass, share of RGGB star cores flagged at FWHM 2.5 / 3.0: 100 / 34.5 %; with the star gate 0 / 0 % for white stars, 8.4 / 0.1 % for red ones, 99.9–100 % of hits kept.

## Image ops

- `AutoStf` refuses a sky σ of 1.1e-5 and below at median 0.01.
- Background of degree 2 on 60 fields with three nebulae, shape error median / p90: 1.06 / 2.68σ; every tile judged again at +2σ/−4σ 0.086 / 0.32σ.
- Layer noise of a stack of RCD frames over the white model, scales 0 to 4, red: 0.97, 1.87, 2.45, 2.76, 2.74. Denoise error
  0.511σ today, 0.345σ with a bivariate rule and one measured ratio.
- Sky samples clipped to 0 by the colour-preserving stretch: 8.4–9.1 %, by the channels' own σ 0.8 %.

## Speed

A fanless ten-core laptop, arm64, `release-dev`; one program at a time, three rounds that agree within 5 % unless a range is given.
Times taken while other work ran were thrown away.

- Whole run, 50 calibration frames and ten 24 MP lights: 26.4, 27.8 and 26.9 s, peak memory 8.9 GB (base not
  recorded).

| step | today | changed |
|---|---|---|
| sigma clip, 10 / 30 / 100 / 500 frames, one thread, ns a pixel | 110–128 / 232 / 893 / 5190 | 21 / 62 / 241 / 1619, eight pixels at once |
| cosmic-ray pass, 24 MP, mono typical / dense, ms | 1790 / 2425 | 181 / 385, medians where needed |
| the same, Bayer typical / dense, ms | 1850 / 2705 | 310 / 700 |
| drizzle ×2, pixfrac 0.8, affine / SIP, ns a pixel | 13.3 / 49–54 | 15–18 / 27, corners from the shared lattice |
| dead pixels, 24 MP, mono / Bayer / X-Trans, ms | 234 / 422 / 453 | 36 / 84 / 83, mesh and ring |
| repair of 240 000 defects, ms | 15.9 | 3.2, in parallel |
| windowed centroid, FWHM 2.5 / 4 / 8.5, µs a star | 4.2 / 6.6 / 24.1 | 2.6 / 4.0 / 10.5, overlap shortcut |
| Gaussian fit, FWHM 2.5 / 4 / 8.5, µs a star | 129 / 155 / 443 | 61 / 100 / 218, tolerance 1e-4 |
| registration, 177 / 994 / 4947 stars, ms | 7.9 / 16.1 / 53.7 | 7.0 / 9.9 / 20.8, closed excess and 1e-4 px |
| triangles and votes, 994 stars, ms | 6.9 | 4.0, tolerance 0.005 |

Warp, Lanczos3 with the clamp, 6 MP, ns a pixel times threads, today / phase table with sums and floor:

| rotation | one thread | four threads |
|---|---|---|
| 0.3° | 45.5 / 27.3 | 53.8 / 47.1 |
| 180° | 42.6 / 28.0 | 57.6 / 56.0 |
| 90° | 45.5 / 31.4 | 63.0 / 62.6 |
| 45° | 46.8 / 22.0 | 65.9 / 32.9 |
| 0.3°, scale 1.05 | 47.3 / 34.9 | 66.0 / 70.7 |

In the whole run the prototype's memory grew without bound and no run finished; the cause was not
found. The shipped warp in the same program took 23.6 to 24.5 s and is not affected.

## Mono sensors read as mono

Measured 2026-12-23. 56 raw frames of two mono cameras, from the sample data of astropy's CCD reduction guide
([LFC chip 0](https://doi.org/10.5281/zenodo.3254683), [Aspen CG16M](https://doi.org/10.5281/zenodo.3245296)): 16 biases, 20 darks,
16 flats and 4 sky frames, none naming a pattern. `PhaseLevels` takes none for a mosaic, and no sample is flagged clipped.

- LFC reads odd and even columns apart: 1 to 3 ADU at σ 5 to 10 on biases and darks, 51 to 57 ADU of 21 300 to 22 200, 0.24 to 0.26 %, on flats,
  against limits of half of σ and 1 %. Both opposite pairs differ alike, as the test on opposite positions expects.
- CG16M's four medians agree to 1 ADU on biases, darks and skies, and to 0.02 % on flats.

## A frame's level without a copy

24 MP synthetic frames, `frame_stats` benches, on a laptop: a median read twice through a histogram, a color's columns by a stride,
against a selection in a copy of the plane. Mono 24.7 ms against 31.0, RGGB 39.3 against 56.1, RGGB with a split noise 82.4 against 95.6.
