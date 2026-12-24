#![expect(
    clippy::cast_sign_loss,
    reason = "test fixtures are small images, with non-negative coordinates and offsets of a few dozen pixels"
)]

use glam::Vec2;

use super::*;
use crate::star_detection::centroid::circular_aperture::CircularAperture;
use std::f32::consts::PI;

/// The windowed centroid against what it must return. A star centred on the start stays put: its
/// light is point-symmetric about the window. A lone pixel `k` columns off moves the centre onto it
/// in one step: at k = 5, within half the stamp radius, 11/2; at k = 6, beyond it, the centroid is
/// refused. No positive light at all, or a stamp off the frame, gives nothing.
#[test]
fn windowed_centroid_limits() {
    let size = USize2::new(64, 64);
    let centre = DVec2::splat(32.0);
    let star = Measured::flat(
        &SyntheticStar::new(centre.as_vec2(), 0.8, StarProfile::gaussian(2.5)).stamp(size, 0.1),
        0.1,
        0.01,
    );
    let grid = MeasureGrid::new(TEST_EXPECTED_FWHM);
    let measure = |residual: &Buffer2<f32>, from: DVec2| {
        WindowedCentroid::measure(
            residual,
            &grid,
            WindowedInputs {
                start: from,
                offset: 0.0,
                noise: StarNoise::white(0.01),
            },
        )
        .map(|centre| centre.pos)
    };
    let centred = measure(&star.residual, centre).unwrap();
    assert!((centred - centre).length() <= 1e-12, "{centred}");
    assert_eq!(
        measure(&star.residual, DVec2::new(3.0, 32.0)),
        None,
        "off the frame"
    );

    let lone = |k: usize| {
        let mut residual = Buffer2::new_filled((64, 64), 0.0f32);
        residual[(32 + k, 32)] = 1.0;
        residual
    };
    assert_eq!(measure(&lone(5), centre), Some(DVec2::new(37.0, 32.0)));
    assert_eq!(
        measure(&lone(6), centre),
        None,
        "moved past half the radius"
    );

    assert_eq!(
        measure(&Buffer2::new_filled((64, 64), 0.0), centre),
        None,
        "no light"
    );
    assert_eq!(
        measure(&Buffer2::new_filled((64, 64), -0.5), centre),
        None,
        "only negative light"
    );
}

#[test]
fn moment_star_of_a_clean_star() {
    let size = USize2::new(64, 64);
    let centre = DVec2::splat(32.0);
    // The aperture is the stamp's inscribed circle, wholly within the stamp: its area is exact.
    let radius = TEST_STAMP_RADIUS as f32;
    let area = PI * radius * radius;
    let reference = |amplitude: f32| {
        let pixels = SyntheticStar::new(centre.as_vec2(), amplitude, StarProfile::gaussian(2.5))
            .stamp(size, 0.1);
        Measured::flat(&pixels, 0.1, 0.01)
            .compute(centre, TEST_STAMP_RADIUS)
            .expect("a star")
    };

    let base = reference(0.8);
    // The Gaussian's integral within the circle, `2πσ²A·(1 − exp(−r²/2σ²))`, which the samples at
    // the pixel centres, each weighed by its area inside, meet to 2.5e-5.
    let flux = 2.0 * PI * 6.25 * 0.8 * (1.0 - (-radius * radius / 12.5).libm_exp());
    assert!(
        (base.flux - flux).abs() <= 2.5e-5 * flux,
        "flux {}",
        base.flux
    );
    assert!(
        (base.snr - base.flux / (0.01 * area.sqrt())).abs() <= 1e-6 * base.snr,
        "SNR {}",
        base.snr
    );
    assert_eq!(base.pos, centre);

    for scale in [0.5f32, 2.0] {
        let scaled = reference(0.8 * scale);
        assert!(
            (scaled.flux / base.flux - scale).abs() <= 1e-6 * scale,
            "flux at ×{scale}: {}",
            scaled.flux
        );
        assert!(
            (scaled.snr / base.snr - scale).abs() <= 1e-6 * scale,
            "SNR at ×{scale}: {}",
            scaled.snr
        );
        assert!(
            (scaled.fwhm - base.fwhm).abs() <= 1e-6 * base.fwhm,
            "FWHM at ×{scale}"
        );
        assert!(
            (scaled.eccentricity - base.eccentricity).abs() <= 3e-4,
            "eccentricity at ×{scale}"
        );
    }
}

/// Doubling the sky noise halves the SNR exactly: the flux is the same, and the noise the SNR
/// reads, the mean of a uniform map over the stamp's outer ring, doubles bit for bit.
#[test]
fn snr_halves_when_the_noise_doubles() {
    let size = USize2::new(64, 64);
    let pixels =
        SyntheticStar::new(Vec2::splat(32.0), 0.8, StarProfile::gaussian(2.5)).stamp(size, 0.1);
    let snr = |noise: f32| {
        Measured::flat(&pixels, 0.1, noise)
            .compute(DVec2::splat(32.0), TEST_STAMP_RADIUS)
            .unwrap()
            .snr
    };
    assert_eq!(snr(0.02), 2.0 * snr(0.04));
}

/// The same star on a sky of 10 measures as on a sky of 0.1, up to the f32 rounding of
/// `v + 10 − 10`: 2⁻²⁰ per pixel, 529 · 1e-6 = 5e-4 of a flux of 15.7.
#[test]
fn a_bright_sky_changes_nothing() {
    let size = USize2::new(64, 64);
    let measure = |sky: f32| {
        let pixels =
            SyntheticStar::new(Vec2::splat(32.0), 0.8, StarProfile::gaussian(2.5)).stamp(size, sky);
        Measured::flat(&pixels, sky, 0.01)
            .compute(DVec2::splat(32.0), TEST_STAMP_RADIUS)
            .unwrap()
    };
    let (dark, bright) = (measure(0.1), measure(10.0));
    assert!(
        (bright.flux - dark.flux).abs() <= 5e-4,
        "{} vs {}",
        bright.flux,
        dark.flux
    );
    assert!((bright.fwhm - dark.fwhm).abs() <= 1e-4 * dark.fwhm);
}

/// The windowed centroid under white noise σₙ reports the σ the noise gives it. The centre is a
/// ratio of windowed sums moved by the Newton gain `F = (σ_w² + σ_s²)/σ_w²` of a Gaussian star, so
/// to first order its error is `F·σₙ·√Σ(w·dx)² / Σ w·I` per axis, with `w` the window and `I` the
/// noiseless star, computed here from the same stamp. The reported σ reads the noisy stamp, whose
/// windowed light and spread err by a few percent at this noise, so it agrees within 10%; the
/// error itself lies within 5 of it.
#[test]
fn the_windowed_centroid_reports_its_propagated_noise() {
    let size = USize2::new(64, 64);
    let centre = DVec2::splat(32.0);
    let clean =
        SyntheticStar::new(centre.as_vec2(), 0.8, StarProfile::gaussian(2.5)).stamp(size, 0.1);
    let noise = 0.05f32;
    let mut noisy = clean.clone();
    patterns::add_gaussian_noise(&mut noisy, noise, 21);

    let grid = MeasureGrid::new(TEST_EXPECTED_FWHM);
    let window2 = grid.window_sigma * grid.window_sigma;
    let gain = (window2 + 6.25) / window2;
    let r = TEST_STAMP_RADIUS as isize;
    let (mut spread, mut light) = (0.0f64, 0.0f64);
    for dy in -r..=r {
        for dx in -r..=r {
            let w = (-((dx * dx + dy * dy) as f64) / (2.0 * window2)).libm_exp();
            let value = f64::from(clean[((32 + dx) as usize, (32 + dy) as usize)] - 0.1);
            spread += (w * dx as f64).libm_powi(2);
            light += w * value;
        }
    }
    let expected = gain * f64::from(noise) * spread.sqrt() / light;

    let measured = WindowedCentroid::measure(
        &Measured::flat(&noisy, 0.1, noise).residual,
        &grid,
        WindowedInputs {
            start: centre,
            offset: 0.0,
            noise: StarNoise::white(f64::from(noise)),
        },
    )
    .unwrap();
    assert!(
        (measured.sigma / expected - 1.0).abs() <= 0.1,
        "{} against {expected}",
        measured.sigma
    );
    let error = (measured.pos - centre).abs();
    assert!(
        error.x <= 5.0 * measured.sigma && error.y <= 5.0 * measured.sigma,
        "{error} against {}",
        measured.sigma
    );
}

/// Two stars far apart, each measured from its own detection, land on their own centres exactly:
/// each is point-symmetric about its peak pixel and the other is outside its stamp.
#[test]
fn measure_star_multiple_stars_independent() {
    let mut pixels = Buffer2::new_filled((128, 128), 0.1f32);
    for (centre, amplitude) in [(Vec2::splat(40.0), 0.8), (Vec2::splat(90.0), 0.6)] {
        SyntheticStar::new(centre, amplitude, StarProfile::gaussian(2.5)).add_to(&mut pixels);
    }
    let measured = Measured::flat(&pixels, 0.1, 0.01);
    let candidates = detect_stars_test(
        &measured.residual,
        &measured.sky,
        &ExtractionConfig::default(),
    );
    let mut poss: Vec<DVec2> = candidates
        .iter()
        .map(|candidate| {
            measured
                .measure(candidate, &MeasurementConfig::default(), TEST_EXPECTED_FWHM)
                .expect("a star")
                .pos
        })
        .collect();
    poss.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert_eq!(poss.len(), 2);
    for (pos, truth) in poss.iter().zip([DVec2::splat(40.0), DVec2::splat(90.0)]) {
        assert!((*pos - truth).length() <= 1e-9, "{pos} vs {truth}");
    }

    // A candidate whose stamp would leave the frame is not measured.
    let edge = Region {
        peak: USizeVec2::new(3, 32),
        area: 18,
    };
    assert!(
        measured
            .measure(&edge, &MeasurementConfig::default(), TEST_EXPECTED_FWHM)
            .is_none()
    );
}

/// A tail on one side breaks the symmetry SROUND measures: a 0.3 companion stretched along x, 4 px
/// right of a round star that alone reads 0 (see `fitting`). The tail lies along x, so it reads
/// negative: photutils' `roundness1` of the same f32 samples' DAOFIND cutout is −0.041 660 31 and
/// its `roundness2` −0.331 491 21, to 1e-6 as in `fitting`.
#[test]
fn a_one_sided_tail_moves_sround() {
    let mut pixels = SyntheticStar::new(Vec2::splat(32.0), 0.8, StarProfile::gaussian(2.5))
        .stamp(USize2::new(64, 64), 0.1);
    SyntheticStar::new(
        Vec2::new(36.0, 32.0),
        0.3,
        StarProfile::Gaussian {
            sigma_x: 2.0,
            sigma_y: 1.0,
            angle: 0.0,
        },
    )
    .add_to(&mut pixels);
    let star = Measured::flat(&pixels, 0.1, 0.01)
        .compute(DVec2::splat(32.0), TEST_STAMP_RADIUS)
        .unwrap();
    assert!(
        (star.roundness.sround + 0.041_660_31).abs() <= 1e-6
            && (star.roundness.ground + 0.331_491_2).abs() <= 1e-6,
        "{:?}",
        star.roundness
    );
}

#[test]
fn moment_star_local_offset_removes_what_the_global_map_left() {
    // Star (sigma 2.5, amplitude 0.8) on an exact 0.1 pedestal, with a global map that
    // under-estimates it at 0.05 (noise 0.01): the residual still carries 0.05 at every pixel.
    // A local offset of 0.05 removes it from every one of the 15² = 225 stamp pixels, so
    // flux_global − flux_local = 0.05 · 225 = 11.25 (f32 sums of 225 terms near 1: within 1e-3).
    // The local noise (0.05, vs the map's 0.01) and the annulus' 900 samples must feed the CCD
    // equation `flux / (noise · √(npix · (1 + npix/900)))`, and the offset must reach the windowed
    // covariance, where the pedestal left in the global run inflates the second moments and so the
    // FWHM.
    let width = 64;
    let height = 64;
    let pos = DVec2::splat(32.0);
    let pixels = SyntheticStar::new(pos.as_vec2(), 0.8, StarProfile::gaussian(2.5))
        .stamp(USize2::new(width, height), 0.1);
    let bg = bg_map::uniform(USize2::new(width, height), 0.05, 0.01);
    let residual = bg.residual_of(&pixels);
    let sky = bg.sky_noise();
    let global_bg = global_bg(&sky, pos);
    let local_bg = StarBg {
        offset: 0.05,
        noise: StarNoise {
            bg_sigma: 0.05,
            ..global_bg.noise
        },
        sky_samples: Some(900),
    };
    let psf_sigma = MeasureGrid::new(TEST_EXPECTED_FWHM).window_sigma;

    let global = moment_star(
        StampAt {
            residual: &residual,
            pos,
            radius: TEST_STAMP_RADIUS,
        },
        psf_sigma,
        global_bg,
    )
    .unwrap();
    let local = moment_star(
        StampAt {
            residual: &residual,
            pos,
            radius: TEST_STAMP_RADIUS,
        },
        psf_sigma,
        local_bg,
    )
    .unwrap();

    // The aperture is the stamp's inscribed circle, of area πr².
    let npix = PI * (TEST_STAMP_RADIUS as f32).libm_powi(2);
    let flux_diff = global.flux - local.flux;
    assert!(
        (flux_diff - 0.05 * npix).abs() < 1e-3,
        "the local offset must remove exactly 0.05 a pixel of the aperture: flux diff {flux_diff}"
    );

    // The sky is a median of 900 samples, whose variance is π/2 times a mean's.
    let expected_snr = local.flux / (0.05 * (npix * (1.0 + 0.5 * PI * npix / 900.0)).sqrt());
    assert!(
        (local.snr - expected_snr).abs() / expected_snr < 1e-6,
        "local noise must feed the SNR: got {}, expected {expected_snr}",
        local.snr
    );

    assert!(
        global.fwhm > local.fwhm,
        "the offset must reach the windowed covariance: the pedestal left in the global run \
         should inflate its FWHM (global {} vs local {})",
        global.fwhm,
        local.fwhm
    );
}

#[test]
fn moment_star_invalid_position_returns_none() {
    let pixels = Buffer2::new_filled((64, 64), 0.5f32);
    let measured = Measured::flat(&pixels, 0.1, 0.01);
    assert!(
        measured
            .compute(DVec2::new(3.0, 32.0), TEST_STAMP_RADIUS)
            .is_none()
    );
    // No net light above the sky: not a star.
    let flat = Measured::flat(&Buffer2::new_filled((64, 64), 0.1f32), 0.1, 0.01);
    assert!(
        flat.compute(DVec2::splat(32.0), TEST_STAMP_RADIUS)
            .is_none()
    );
}

/// Metrics must be measured against a sky annulus centred on the position the fit actually
/// reported. The annulus samples by rounded centre, so when the fit crosses a pixel boundary the
/// estimate taken back at the moments position describes a different ring, which on a sky
/// gradient lands straight in flux and SNR.
#[test]
fn annulus_sky_is_centred_on_the_fitted_position() {
    let size = USize2::new(64, 64);
    // 0.02 of sky per column, so shifting the annulus one pixel moves its sigma-clipped median by
    // ~0.02, several percent of this star's flux once summed over the stamp.
    let sky = |x: usize| 0.1 + 0.02 * x as f32;
    let mut pixels =
        SyntheticStar::new(Vec2::splat(32.0), 1.0, StarProfile::gaussian(2.5)).stamp(size, 0.0);
    let mut sky_plane = Buffer2::new_filled(size, 0.0f32);
    for y in 0..size.height {
        for x in 0..size.width {
            pixels[(x, y)] += sky(x);
            sky_plane[(x, y)] = sky(x);
        }
    }
    let mut residual = pixels.clone();
    for (value, &sky) in residual.pixels_mut().iter_mut().zip(sky_plane.pixels()) {
        *value -= sky;
    }
    let measured = Measured {
        residual,
        sky: bg_map::uniform(size, 0.0, 0.01).sky_noise(),
        saturation: unsaturated(&pixels),
    };
    let config = MeasurementConfig {
        centroid_method: CentroidMethod::GaussianFit,
        local_bg: LocalBgMethod::LocalAnnulus,
        ..Default::default()
    };
    let radius = measure_grid::stamp_radius(4.0);
    // Seeded two pixels off the star, so the fit has to cross a pixel boundary to reach it.
    let region = Region {
        peak: USizeVec2::new(34, 32),
        area: 40,
    };
    let star = measured
        .measure(&region, &config, 4.0)
        .expect("star should measure");

    // Same metrics pass, but with the sky annulus explicitly centred where the fit ended up.
    let sky_at_fit = StampBg::measure(
        MaskedPlane::from(&measured.residual),
        star.pos,
        MeasureGrid::new(4.0).annulus,
    )
    .expect("annulus has samples");
    let expected = moment_star(
        StampAt {
            residual: &measured.residual,
            pos: star.pos,
            radius,
        },
        MeasureGrid::new(4.0).window_sigma,
        StarBg {
            offset: sky_at_fit.offset,
            noise: StarNoise::white(f64::from(sky_at_fit.noise.max(measured.sky.floor))),
            sky_samples: Some(sky_at_fit.samples),
        },
    )
    .expect("reference measurement");

    assert_eq!(
        star.flux, expected.flux,
        "flux came from a sky annulus centred somewhere other than the reported position"
    );
    assert_eq!(star.snr, expected.snr, "snr disagrees for the same reason");
}

/// Sky noise is zero-mean, so it must not add flux. A ±σ checkerboard on a known sky is the exact
/// case: under a one-pixel star of 1 the signed flux over the aperture (the stamp's inscribed
/// circle) is 1 plus the checkerboard's weighed sum `σ·Σw(−1)^(x+y)`, which cancels but for the
/// circle's edge, and its SNR that over `σ·√(πr²)`. Clipping each pixel at zero instead keeps every
/// other positive pixel: some 10 at r = 7, more than the star.
#[test]
fn sky_noise_adds_no_flux_or_snr() {
    const SIGMA: f32 = 0.0625;
    const SKY: f32 = 0.25;
    let size = USize2::new(48, 48);
    let pixels = Buffer2::from_fn(size, |at| {
        if (at.x + at.y) % 2 == 0 {
            SKY + SIGMA
        } else {
            SKY - SIGMA
        }
    });
    let bg = bg_map::uniform(size, SKY, SIGMA);
    let pos = DVec2::splat(24.0);
    let sky = bg.sky_noise();
    let mut residual = bg.residual_of(&pixels);
    residual[(24, 24)] += 1.0;

    for radius in [7, 13, 15] {
        let star = moment_star(
            StampAt {
                residual: &residual,
                pos,
                radius,
            },
            1.0,
            global_bg(&sky, pos),
        )
        .expect("a one-pixel star");
        let aperture = CircularAperture {
            centre: pos,
            radius: radius as f64,
        };
        let reach = radius as i32;
        let checker: f64 = (-reach..=reach)
            .flat_map(|dy| (-reach..=reach).map(move |dx| (dx, dy)))
            .map(|(dx, dy)| {
                let sign = if (dx + dy) % 2 == 0 { 1.0 } else { -1.0 };
                sign * aperture.overlap(24.0 + f64::from(dx), 24.0 + f64::from(dy))
            })
            .sum();
        let flux = 1.0 + f64::from(SIGMA) * checker;
        assert!(
            (f64::from(star.flux) - flux).abs() <= 1e-6,
            "r = {radius}: the signed sum over the aperture, {} vs {flux}",
            star.flux
        );
        let area = std::f64::consts::PI * (radius as f64).libm_powi(2);
        let snr = f64::from(star.flux) / (f64::from(SIGMA) * area.sqrt());
        assert!(
            (f64::from(star.snr) - snr).abs() <= 1e-6 * snr,
            "r = {radius}: {} vs {snr}",
            star.snr
        );
    }
}

#[test]
fn empty_sky_stamps_measure_no_signal() {
    // Pure zero-mean noise, σ = 0.01, the sky already removed. Each stamp's signed flux is a sum
    // of npix independent N(0, σ²) samples, so SNR = flux / (σ·√npix) is N(0, 1): the stamps with
    // no net signal, or a marginal with no height, are not stars, and the rest stay low: over the
    // ≤ 1156 disjoint stamps here, P(any Z > 4.5) < 1156 · 3.4e-6 ≈ 0.004. Clipping each pixel at 0
    // instead adds σ/√(2π) ≈ 0.399σ per pixel, an SNR of 0.399·√npix: 6.0 at r = 7, 10.8 at 13
    // and 12.4 at 15, every stamp a "star".
    let side = 496;
    let size = USize2::new(side, side);
    let sigma = 0.01f32;
    let mut residual = Buffer2::new_filled((side, side), 0.0f32);
    patterns::add_gaussian_noise(residual.pixels_mut(), sigma, 7);
    let sky = bg_map::uniform(size, 0.0, sigma).sky_noise();

    for radius in [7usize, 13, 15] {
        let stride = 2 * radius + 1;
        let centres: Vec<usize> = (radius + 1..side - radius - 1).step_by(stride).collect();
        let mut measured = 0usize;
        for &cy in &centres {
            for &cx in &centres {
                let pos = DVec2::new(cx as f64, cy as f64);
                if let Some(star) = moment_star(
                    StampAt {
                        residual: &residual,
                        pos,
                        radius,
                    },
                    1.0,
                    global_bg(&sky, pos),
                ) {
                    measured += 1;
                    assert!(
                        star.snr < 4.5,
                        "r = {radius}: an empty stamp at {pos} measured SNR {}",
                        star.snr
                    );
                }
            }
        }
        // The bound faces stamps only where some measured.
        assert_ne!(measured, 0, "r = {radius}");
    }
}

/// A pixel with no measurement inside a star's stamp drops the star: its fill would read as light
/// or sky. One beside the stamp leaves the star as it was. Those in the sky annulus are left out of
/// the sky. The star is a Gaussian of σ 2.5 at (32, 32) on a flat sky; the stamp reaches 11 pixels.
#[test]
fn a_pixel_with_no_data_keeps_out_of_the_measurement() {
    let size = USize2::new(80, 80);
    let centre = DVec2::splat(32.0);
    let pixels =
        SyntheticStar::new(centre.as_vec2(), 0.8, StarProfile::gaussian(2.5)).stamp(size, 0.1);
    let star = Measured::flat(&pixels, 0.1, 0.01);
    let region = star.region_at(centre);
    let config = MeasurementConfig {
        local_bg: LocalBgMethod::LocalAnnulus,
        ..MeasurementConfig::default()
    };
    let grid = MeasureGrid::new(TEST_EXPECTED_FWHM);
    assert_eq!(grid.stamp.radius, 11);
    let measure = |residual: &Buffer2<f32>, no_data: &BitBuffer2| {
        MeasurePlanes {
            residual,
            ..star.planes(Some(no_data))
        }
        .measure_star(
            &region,
            MeasureParams {
                config: &config,
                grid: &grid,
                min_snr: 0.0,
            },
            &mut MeasureScratch::new(&star.sky),
        )
    };
    let clean = measure(&star.residual, &BitBuffer2::new_default(size)).unwrap();

    let mut inside = BitBuffer2::new_default(size);
    inside.set_at(USizeVec2::new(43, 32), true);
    assert!(
        measure(&star.residual, &inside).is_none(),
        "11 px out: in the stamp"
    );

    let mut beside = BitBuffer2::new_default(size);
    beside.set_at(USizeVec2::new(44, 32), true);
    let kept = measure(&star.residual, &beside).unwrap();
    assert_eq!((kept.pos, kept.flux), (clean.pos, clean.flux));

    // The annulus pixels of row 32 to the right hold no data: the sky is measured without them,
    // one sample fewer for each, and a fill there changes nothing.
    let annulus = grid.annulus;
    let right = (32 + annulus.inner)..=(32 + annulus.outer);
    let mut masked = BitBuffer2::new_default(size);
    let mut filled = star.residual.clone();
    for x in right.clone() {
        masked.set_at(USizeVec2::new(x, 32), true);
        filled[(x, 32)] = 0.02;
    }
    let all = StampBg::measure(MaskedPlane::from(&star.residual), centre, annulus).unwrap();
    let without = StampBg::measure(
        MaskedPlane {
            pixels: &filled,
            mask: Some(&masked),
        },
        centre,
        annulus,
    )
    .unwrap();
    assert_eq!(without.samples, all.samples - right.count());
    let unfilled = StampBg::measure(
        MaskedPlane {
            pixels: &star.residual,
            mask: Some(&masked),
        },
        centre,
        annulus,
    )
    .unwrap();
    assert_eq!(
        (without.offset, without.noise),
        (unfilled.offset, unfilled.noise)
    );
}

/// A star is saturated where any pixel of its core is, not its peak alone: a clipped core is a
/// plateau. A Gaussian star of FWHM 4 at (32, 32): a saturated pixel beside the peak, at (33, 32),
/// flags it; one five pixels out, past the core's half-width of 2, does not; nor does none.
#[test]
fn a_saturated_pixel_in_the_core_flags_the_star() {
    let size = USize2::new(64, 64);
    let pixels = SyntheticStar::new(
        Vec2::new(32.0, 32.0),
        0.8,
        StarProfile::gaussian(fwhm::to_sigma(4.0)),
    )
    .stamp(size, 0.1);
    let saturated_at = |at: Option<USizeVec2>| {
        let mut measured = Measured::flat(&pixels, 0.1, 0.01);
        if let Some(at) = at {
            measured.saturation.set_at(at, true);
        }
        let region = measured.region_at(DVec2::new(32.0, 32.0));
        measured
            .measure(&region, &MeasurementConfig::default(), 4.0)
            .expect("the star measures")
            .saturated
    };
    assert!(saturated_at(Some(USizeVec2::new(33, 32))));
    assert!(!saturated_at(Some(USizeVec2::new(37, 32))));
    assert!(!saturated_at(None));
}

/// A wide blob beside a clipped star is not saturated for it: its core is that of the expected star,
/// not its own. A star of FWHM 4 at (32, 32) clips out to 5 px, and a knot of σ 3 and height 0.6
/// peaks at (42, 32), 5 px from the clip: at an expected FWHM of 4 its core reaches 2 px, where half
/// the FWHM it measures would reach the clip.
#[test]
fn a_blob_beside_a_clipped_star_is_not_saturated() {
    let size = USize2::new(64, 64);
    let star = StarProfile::gaussian(fwhm::to_sigma(4.0));
    let amplitude = (0.9 / star.shape_at(5.0, 0.0)) as f32;
    let mut pixels = SyntheticStar::new(Vec2::new(32.0, 32.0), amplitude, star).stamp(size, 0.0);
    SyntheticStar::new(Vec2::new(42.0, 32.0), 0.6, StarProfile::gaussian(3.0)).add_to(&mut pixels);
    let clipped: Vec<usize> = (0..size.pixel_count())
        .filter(|&idx| pixels[idx] >= 0.9)
        .collect();
    for value in pixels.pixels_mut() {
        *value = value.min(0.9);
    }
    let mut measured = Measured::flat(&pixels, 0.0, 0.01);
    for idx in clipped {
        measured.saturation.set(idx, true);
    }
    let region = measured.region_at(DVec2::new(42.0, 32.0));
    let knot = measured
        .measure(&region, &MeasurementConfig::default(), 4.0)
        .expect("the knot measures");
    assert!(!knot.saturated);
    let reach = (0.5 * knot.fwhm).ceil() as usize;
    assert!(
        measured.saturation.any_in_square(region.peak, reach),
        "premise: a core of its own width, {}, reaches the clip",
        knot.fwhm
    );
}

/// The aperture moves with the FWHM where the stamp's radius steps: at an expected FWHM of 3.99 the
/// stamp is 7 px and at 4.01 it is 8, where a square stamp's SNR would fall by `√(15²/17²)`, 12%;
/// the circles of 6.98 and 7.02 px hold the star's SNR to within 1%.
#[test]
fn the_snr_is_continuous_in_the_expected_fwhm() {
    assert_eq!(
        (
            measure_grid::stamp_radius(3.99),
            measure_grid::stamp_radius(4.01)
        ),
        (7, 8)
    );
    let pixels = SyntheticStar::new(
        Vec2::new(32.2, 31.7),
        0.8,
        StarProfile::gaussian(fwhm::to_sigma(4.0)),
    )
    .stamp(USize2::new(64, 64), 0.1);
    let measured = Measured::flat(&pixels, 0.1, 0.01);
    let region = measured.region_at(DVec2::new(32.2, 31.7));
    let snr = |expected_fwhm| {
        f64::from(
            measured
                .measure(&region, &MeasurementConfig::default(), expected_fwhm)
                .expect("the star measures")
                .snr,
        )
    };
    let (below, above) = (snr(3.99), snr(4.01));
    assert!((below - above).abs() < 0.01 * below, "{below} vs {above}");
}
