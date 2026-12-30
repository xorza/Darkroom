# Lumos against other stackers: measurements

The evidence behind the decisions of `crates/lumos/AGENTS.md`, taken before they were built, so
"before" is a rule lumos has since replaced. "Real lights" are ten X-Trans lights (24 MP, FWHM
2.79–2.90 px) with their masters. The rest is synthetic, with known truth and fixed seeds. σ is one
frame's noise, σ_master is σ/√N.

Not covered: a master another program made from the same frames, a strong gradient, a cooled sensor,
x86, and the proposals together, as each was measured alone.

## Normalization

- **A gain fitted over pixels moves with the seeing.** Equal exposures, reference FWHM 3.0, Moffat β
  3, gain error:

  | frame FWHM | pixel fit, stars only | pixel fit, bright nebula | aperture 1.75 × own FWHM |
  |---|---|---|---|
  | 2.5 | −17 % | −1.8 % | +0.3 % |
  | 3.3 | +10 % | +0.6 % | −0.1 % |
  | 4.2 | +44 % | 0.0 % | −0.2 to −0.6 % |

- On the real lights, whose matched stars agree within 6 %, that fit stated gains of 1.04 to 1.66 and
  turned the master 7 % greener against red and 12 % against blue.
- **An offset alone leaves a gradient in.** A sky gradient that turns 180° through 20 frames, 10 % of
  sky peak to peak: corner noise 1.341 σ_master with an offset, 1.079 with a quadratic.
- **Weights** against the matched-filter bound, half the frames at FWHM 2.5 and half at 5, point /
  extended source: `1/(gσ)²` 0.906 / 1.000; divided by FWHM 0.968 / 0.949.

## Warp

Lanczos3, flux inside 8 px of a pixel-integrated star against the star unwarped, mean over 144
phases:

| FWHM px | sky / peak | no floor | PixInsight's clamp, 0.3 | floor at the nearest 4 × 4 |
|---|---|---|---|---|
| 2.0 | 0 | 0.00 % | +5.7 to +6.2 % | +0.33 % |
| 2.5 | 0 | 0.00 % | +2.9 % | +0.02 % |
| 3.0 | 0 | 0.00 % | +1.5 % | 0.00 % |
| 2.0 | 0.05 to 0.10 | 0.00 % | +0.7 to +0.9 % | +0.33 % |

One flagged pixel within 3 px of a star, FWHM 3, RMS error in % of its peak: 2.9 with the tap
dropped, 0.54 with it filled by a cubic, 11–15 where coverage is below 0.6.

## Rejection

- Efficiency on clean samples, N = 10 / 30 / 100: 2.5σ 93.5 / 92.8 / 92.6 %; 3σ 98.1 / 98.2 / 99.0 %.
- **Structure term**: 20 % of 30 frames at FWHM 4.5 and the rest at 3, aperture flux / central pixel
  +3.1 / +12.4 % without it, +0.03 / +0.1 % with it. A minority of *sharper* frames is not cured: the
  peak stays 16 % low.
- **Saturated samples kept as bounds**: a core that saturates in part of 30 frames reads −6.5 % and
  flagged, against −20.6 % and unflagged with them left out.
- Three darks, one hit of 50σ: rms 28.9 σ_master under the mean's preset, 1.73 for the median.
- 20 frames, 80 % at twice the noise, a 6σ hit in a precise frame: rms 1.57 of the optimum with one σ
  for all, 1.14 with each sample held to its own.

## Drizzle and demosaic

- Star flux after rejection, no outlier present, FWHM 1.5, 12 frames: 2.5σ clip −1.87 %, winsorized
  3σ −1.06 %, a mask by the blotted stack +0.001 %.
- Red star flux with gains of 1, sensor response R/G = 0.5: RCD +22.9 / +9.6 % at FWHM 2 / 3,
  Markesteijn +26.3 / +15.8 %; balanced by the light's own stars, −1.0 %.
- A star that emits in Hα alone, 60 dithered frames, FWHM 2: RCD −33.5 %, Bayer drizzle −0.1 %.
- Clipping moves a pixel by more than 0.1σ only within 5 px (RCD), 6 (Markesteijn, one pass) and 8
  (three).

## Detection

- Real lights: a fixed eccentricity limit matched 314–371 pairs a light, its halves 0.15–0.38 px
  apart. Eccentricity 0.95 and roundness 2: 6919–7095 pairs, 0.033–0.059 px. At eccentricity 0.7 the
  fixed limit kept 2 of 1089 synthetic stars.
- Position RMS, fixed width of 4 px / measured: 0.0158 / 0.0122 px at FWHM 2, 0.0947 / 0.0565 at 11.
- Clipped cores of radius 12 px, 100 stars: the windowed centroid kept 19, median 4.4 px off; the
  plateau's barycentre is 0.004–0.050 px off on every star.

## Registration

Synthetic catalogs, 6000 × 4000 px, about 1000 stars unless said.

- **SIP order 3 fitted straight**, a lens of 40 px at the corner, 300 px re-pointing: corner error
  4.19 px at a reported RMS of 0.27. Orders raised one at a time: 0.066 px. No lens: the same
  registrations as without SIP.
- **Two unrelated skies accepted**, of 200: 7 at 1000 stars, 13 at 2000. The odds test scores chance
  at most 30.3 and true pairs at least 544.
- A target limit 5 / 8 times brighter than the reference's: 65 / 14 % register; 100 / 91 % with equal
  star counts.
- Triangle ratio tolerance 0.003 / 0.005 / 0.01 / 0.02, right registrations of 200: 198 / 188 / 158 /
  86 where 1500 stars share a quarter, 200 / 200 / 193 / 143 where 600 share 0.3.
- Two stray lights in twelve, sharper than the rest, took the whole stack before the reference had to
  prove itself.

## Calibration and noise

- Dark scale on the real lights: 1.2 % low without one ring for both frames, in ten of ten.
- Its stated error against its scatter, heavy-tailed hot pixels: 0.0020 against 0.0070 from the
  residuals' MAD; 0.0079 in the sandwich form.
- Mosaic noise on integer samples: a MAD moves in steps of 1.05 ADU, 0.79 to 1.82 of the truth; a
  3σ-clipped RMS gives 0.99 to 1.013.
- RGGB star cores the cosmic-ray pass flagged at FWHM 2.5 / 3.0: 100 / 34.5 %; with the light beside
  the star, none of the white stars and 8.4 / 0.1 % of the red, 99.9–100 % of the hits kept.

## Mono sensors read as mono (2026-12-23)

56 raw frames of two mono cameras that name no pattern, from astropy's CCD reduction guide
([LFC chip 0](https://doi.org/10.5281/zenodo.3254683),
[Aspen CG16M](https://doi.org/10.5281/zenodo.3245296)): none is taken for a mosaic. LFC reads odd and
even columns up to 0.26 % apart on flats, against a limit of 1 %; CG16M's four medians agree to
0.02 %.
