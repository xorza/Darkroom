#[cfg(feature = "real-data")]
mod real_data;

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image_ops::extract_bg::*;
use crate::image_ops::stretch::{Stretch, StretchMethod};
use crate::internals::assertions::assert_close;
use crate::internals::images::mono_image;
use crate::internals::images::rgb_image;
use crate::internals::test_rng::TestRng;
use crate::math::statistics;
use glam::USizeVec2;

fn fill(size: USize2, f: impl Fn(usize, usize) -> f32) -> Vec<f32> {
    let mut v = vec![0.0f32; size.pixel_count()];
    for y in 0..size.height {
        for x in 0..size.width {
            v[size.idx_of(USizeVec2::new(x, y))] = f(x, y);
        }
    }
    v
}

fn mono_of(size: USize2, f: impl Fn(usize, usize) -> f32) -> LinearImage {
    mono_image(size, fill(size, f))
}

fn mean(p: &[f32]) -> f64 {
    p.iter().map(|&v| f64::from(v)).sum::<f64>() / p.len() as f64
}

/// Residual energy about the plane's mean; the kept sky level is not residual.
fn energy(p: &[f32]) -> f64 {
    let m = mean(p);
    p.iter().map(|&v| (f64::from(v) - m).libm_powi(2)).sum()
}

#[test]
fn monomials_take_every_term_to_the_degree() {
    let monomial = |x, y| Monomial { x, y };
    assert_eq!(Monomial::up_to(0), [monomial(0, 0)]);
    assert_eq!(
        Monomial::up_to(1),
        [monomial(0, 0), monomial(0, 1), monomial(1, 0)]
    );
    // total 2 adds (0,2),(1,1),(2,0) → 6 terms = (2+1)(2+2)/2.
    assert_eq!(Monomial::up_to(2).len(), 6);
    assert_eq!(Monomial::up_to(4).len(), 15);
}

/// `0.5 + x/1024 + y/2048`: every value, every symmetric pair's sum and the tile sums are exact in
/// f32 and f64, so each tile's sky (the Pearson mode of point-symmetric samples, see `bg_mesh`) is
/// the plane at the tile centre exactly. The least-squares fit reproduces the plane to a few f64
/// ulps, which the cast to f32 rounds back onto the dyadic value: the model equals the image, and
/// its mean the plane's.
fn dyadic_plane(x: usize, y: usize) -> f32 {
    0.5 + x as f32 / 1024.0 + y as f32 / 2048.0
}

fn dyadic_plane_mean(size: USize2) -> f32 {
    0.5 + (size.width - 1) as f32 / 2048.0 + (size.height - 1) as f32 / 4096.0
}

/// An additive gradient leaves exactly its mean level: `p − (m − mean)` with `m = p` is the mean
/// for every pixel, 0.5 + 199/2048 + 159/4096, in each of three channels.
#[test]
fn subtract_removes_linear_gradients_per_channel() {
    let size = USize2::new(200, 160);
    let r = fill(size, dyadic_plane);
    let g = fill(size, |x, y| dyadic_plane(size.width - 1 - x, y));
    let b = fill(size, |x, y| 0.25 + y as f32 / 4096.0 + x as f32 / 8192.0);
    let mut img = rgb_image(size, [r, g, b]);
    ExtractBg {
        degree: 1,
        tile_size: 40,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap();
    let blue_level = 0.25 + 159.0 / 8192.0 + 199.0 / 16384.0;
    for (c, level) in [
        (0, dyadic_plane_mean(size)),
        (1, dyadic_plane_mean(size)),
        (2, blue_level),
    ] {
        assert!(
            img.channel(c).pixels().iter().all(|&v| v == level),
            "channel {c} is flat at {level}"
        );
    }
}

/// Fills flagged `NO_DATA` take no part in the fit nor in the mean, and keep their value: the plane
/// with its first tile column held at 0 and flagged comes out flat at the mean of columns 40 to 199,
/// 0.5 + 239/2048 + 159/4096, exactly by either mode's subtraction and to a division's two
/// roundings. Unflagged, the zeros tilt the model.
#[test]
fn fills_are_left_out_of_the_fit_and_of_the_removal() {
    let size = USize2::new(200, 160);
    let tile = 40;
    let extracted = |mode: BgMode, fill_flagged: bool| {
        let mut img = mono_of(size, |x, y| if x < tile { 0.0 } else { dyadic_plane(x, y) });
        if fill_flagged {
            let fills: Vec<usize> = (0..size.pixel_count())
                .filter(|idx| idx % size.width < tile)
                .collect();
            img.set_flags(PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &fills));
        }
        ExtractBg {
            degree: 1,
            tile_size: tile,
            mode,
            ..Default::default()
        }
        .apply(&mut img)
        .unwrap();
        img
    };
    let level = 0.5 + 239.0 / 2048.0 + 159.0 / 4096.0;
    // The most a data pixel lies off the level, and whether every fill holds its 0.
    let read = |img: &LinearImage| {
        let pixels = img.channel(0).pixels().iter().enumerate();
        let (mut off, mut kept) = (0.0f32, true);
        for (idx, &value) in pixels {
            if idx % size.width < tile {
                kept &= value == 0.0;
            } else {
                off = off.max((value - level).abs());
            }
        }
        (off, kept)
    };
    assert_eq!(read(&extracted(BgMode::Subtract, true)), (0.0, true));
    let (off, kept) = read(&extracted(BgMode::Divide, true));
    assert!(off <= 2.0 * f32::EPSILON * level, "{off}");
    assert!(kept);
    assert!(read(&extracted(BgMode::Subtract, false)).0 > 0.01);
}

/// A flat sky has no gradient to remove: `Subtract` leaves it exactly, lone star pixels included
/// (a tile's MAD over one bright pixel is 0, so its sky is the median, 0.3125).
#[test]
fn subtract_leaves_a_flat_sky_and_its_stars_unchanged() {
    let size = USize2::new(128, 128);
    let stars = [(10, 10), (50, 80), (100, 30), (70, 70), (20, 110)];
    let sky = fill(size, |x, y| {
        if stars.contains(&(x, y)) {
            0.9375
        } else {
            0.3125
        }
    });
    let mut img = mono_image(size, sky.clone());
    ExtractBg {
        degree: 2,
        tile_size: 32,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap();
    assert_eq!(img.channel(0).pixels(), sky.as_slice());
}

/// A multiplicative falloff divides out to its mean level: `p / (m / mean)` with `m = p` rounds
/// twice, half an ulp each, so every pixel is the mean to ε relative.
#[test]
fn divide_corrects_a_planar_falloff() {
    let size = USize2::new(160, 160);
    let mut img = mono_of(size, dyadic_plane);
    ExtractBg {
        degree: 2,
        tile_size: 20,
        mode: BgMode::Divide,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap();
    let level = dyadic_plane_mean(size);
    for &v in img.channel(0).pixels() {
        assert_close!(v, level, f32::EPSILON);
    }
}

/// Divide never amplifies past `1/divide_floor`. On `x/1024 + 1/64` across 160 columns the model
/// over its mean runs from (1/64)/(79.5/1024 + 1/64) ≈ 0.164 up; a floor of ½ caps every column
/// whose ratio falls below it, and a floor of 0.1 none. Where the floor holds, the pixel is
/// divided by it exactly once. The ratio `(x + 16)/95.5` is at least 2.6e-3 from ½ at every
/// column, far past what its rounding could move.
#[test]
fn divide_floor_caps_the_gain() {
    let size = USize2::new(160, 32);
    let falloff = |x: usize, _: usize| x as f32 / 1024.0 + 1.0 / 64.0;
    let run = |divide_floor| {
        let mut img = mono_of(size, falloff);
        ExtractBg {
            degree: 1,
            tile_size: 16,
            mode: BgMode::Divide,
            divide_floor,
            ..Default::default()
        }
        .apply(&mut img)
        .unwrap();
        img.channel(0).pixels().to_vec()
    };
    let (loose, tight) = (run(0.1), run(0.5));
    let mean = f64::from(falloff(0, 0)) + 79.5 / 1024.0;
    let mut floored = 0;
    for x in 0..size.width {
        let p = falloff(x, 0);
        let ratio = f64::from(p) / mean;
        assert!(ratio > 0.1, "no column reaches the loose floor");
        if ratio < 0.5 {
            assert_eq!(tight[x], p / 0.5, "column {x} held at the floor");
            floored += 1;
        } else {
            assert_eq!(tight[x], loose[x], "column {x} above the floor");
        }
    }
    assert!(floored > 0);
}

/// A model with no positive mean has no level to normalize by, so `Divide` refuses it. The model
/// of `−0.25 + x/1024` over columns 0 to 63 averages `−0.25 + 31.5/1024`. Every channel is fitted
/// before any is changed, so the red channel, which divides cleanly, is left as it was.
#[test]
fn divide_refuses_a_sky_with_no_positive_mean_and_changes_nothing() {
    let size = USize2::new(64, 64);
    let negative = fill(size, |x, _| -0.25 + x as f32 / 1024.0);
    let positive = fill(size, |x, _| 0.25 + x as f32 / 1024.0);
    let mut img = rgb_image(size, [positive.clone(), negative.clone(), positive.clone()]);
    let error = ExtractBg {
        degree: 1,
        tile_size: 16,
        mode: BgMode::Divide,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap_err();
    // The tolerance absorbs the least-squares fit's rounding in f64.
    assert!(
        matches!(error, OpError::NonPositiveBg { mean } if (mean - (-0.25 + 31.5 / 1024.0)).abs() < 1e-9),
        "{error:?}"
    );
    assert_eq!(img.channel(0).pixels(), positive.as_slice());
    assert_eq!(img.channel(1).pixels(), negative.as_slice());
}

/// A bright blob over four whole tiles of a 8 × 6 grid would pull the fit toward it. The residual
/// clip rejects those tiles and the refit on the rest is the plane again: the sky comes out flat
/// at its mean and the blob keeps its 0.5, exactly. With no refit passes, or a rejection threshold
/// too wide to reject anything, the blob tilts the model.
#[test]
fn outlier_tiles_are_rejected_from_the_fit() {
    let size = USize2::new(160, 120);
    let blob = |x: usize, y: usize| (40..80).contains(&x) && (40..80).contains(&y);
    let sky = fill(size, |x, y| {
        dyadic_plane(x, y) + if blob(x, y) { 0.5 } else { 0.0 }
    });
    let run = |config: ExtractBg| {
        let mut img = mono_image(size, sky.clone());
        config.apply(&mut img).unwrap();
        img.channel(0).pixels().to_vec()
    };
    let config = ExtractBg {
        degree: 1,
        tile_size: 20,
        ..Default::default()
    };

    let level = dyadic_plane_mean(size);
    let rejected = run(config.clone());
    for y in 0..size.height {
        for x in 0..size.width {
            let expected = if blob(x, y) { level + 0.5 } else { level };
            assert_eq!(
                rejected[size.idx_of(USizeVec2::new(x, y))],
                expected,
                "({x}, {y})"
            );
        }
    }

    let unrefined = run(ExtractBg {
        iterations: 0,
        ..config
    });
    let unrejecting = run(ExtractBg {
        reject_above: 1e6,
        ..config
    });
    assert_ne!(unrefined, rejected);
    assert_eq!(unrejecting, unrefined);
}

/// Each limit keeps the tiles inside it, on its own side. A surface of degree 0 is the mean of the
/// tiles kept, so it tells them apart: eight each of −2, −1, 0, 1 and 2, whose median is 0 and MAD
/// 1 with the two strays or without, so `σ = 1.4826` to its small-sample factor, 1.02; and a stray
/// at 3.4, between 2σ and 2.5σ above, and one at −5, between 3σ and 4σ below.
#[test]
fn each_side_of_the_fit_has_its_own_limit() {
    let samples: Vec<Sample> = (0..40)
        .map(|idx| f64::from(idx % 5) - 2.0)
        .chain([3.4, -5.0])
        .map(|z| Sample { x: 0.0, y: 0.0, z })
        .collect();
    let terms = Monomial::up_to(0);
    let level = |reject_above, reject_below, iterations| {
        let config = ExtractBg {
            reject_above,
            reject_below,
            iterations,
            ..Default::default()
        };
        config.fit_surface(&samples, &terms).unwrap().at(0.0, 0.0)
    };
    for (reject_above, reject_below, iterations, expected) in [
        (2.0, 4.0, 20, -5.0 / 41.0),
        (2.5, 4.0, 20, -1.6 / 42.0),
        (2.0, 3.0, 20, 0.0),
        (2.5, 3.0, 20, 3.4 / 41.0),
        (2.0, 3.0, 0, -1.6 / 42.0),
    ] {
        assert_close!(
            level(reject_above, reject_below, iterations),
            expected,
            1e-14,
            "+{reject_above} −{reject_below}, {iterations} passes"
        );
    }
    let defaults = ExtractBg::default();
    assert_eq!((defaults.reject_above, defaults.reject_below), (2.0, 4.0));
    assert_eq!(defaults.iterations, 20);
}

/// A nebula stays in the image: a quadratic gradient under a Gaussian of 20 pixel σ, its radius a
/// tenth of the width, off the centre. What is removed is the gradient: a surface of its own degree
/// comes within 0.05σ rms of its shape, and one a degree higher, which has terms to spare for the
/// nebula, within 0.12σ. A set of tiles that only shrinks misses the second by 0.155σ, and a
/// symmetric 2.5σ in three such passes the first by 0.30σ.
#[test]
fn a_nebula_is_no_part_of_the_background() {
    const SIGMA: f64 = 0.001;
    let size = USize2::new(900, 600);
    let gradient = |x: usize, y: usize| {
        let (nx, ny) = (norm(x as f64, size.width), norm(y as f64, size.height));
        0.05 + SIGMA * (4.0 * nx - 3.0 * ny + 2.0 * nx * ny + 3.0 * nx * nx - 2.0 * ny * ny)
    };
    let nebula = |x: usize, y: usize| {
        let (dx, dy) = (x as f64 - 300.0, y as f64 - 250.0);
        20.0 * SIGMA * (-(dx * dx + dy * dy) / (2.0 * 90.0 * 90.0)).libm_exp()
    };
    let mut rng = TestRng::new(11);
    let before: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let (x, y) = (idx % size.width, idx / size.width);
            (gradient(x, y) + nebula(x, y)) as f32 + SIGMA as f32 * rng.next_gaussian_f32()
        })
        .collect();
    for (degree, bound) in [(2, 0.05), (3, 0.12)] {
        let mut img = mono_image(size, before.clone());
        ExtractBg {
            tile_size: 40,
            degree,
            ..Default::default()
        }
        .apply(&mut img)
        .unwrap();
        // The removed plane has a mean of 0, so the gradient is compared about its own.
        let error: Vec<f32> = before
            .iter()
            .zip(img.channel(0).pixels())
            .enumerate()
            .map(|(idx, (&before, &after))| {
                let removed = f64::from(before) - f64::from(after);
                ((removed - gradient(idx % size.width, idx / size.width)) / SIGMA) as f32
            })
            .collect();
        let rms = (energy(&error) / error.len() as f64).sqrt();
        assert!(rms <= bound, "degree {degree}: off by {rms} σ");
    }
}

/// The fitted surface is evaluated two ways, `Polynomial::at` (a sum of `powi` monomials) and
/// `Surface::remove` (Horner over row-collapsed coefficients), and `Surface::mean` is a third,
/// from closed-form axis moments. On a non-square frame at every degree they agree: the f64
/// evaluations to 1e-12 of the coefficients' magnitude (a few dozen f64 roundings), the stored
/// model to that plus its f32 rounding, and the mean to the average of `Polynomial::at` over
/// every pixel.
#[test]
fn surface_evaluators_agree() {
    let size = USize2::new(37, 23);
    for degree in 1..=4 {
        let terms = Monomial::up_to(degree);
        let polynomial = Polynomial {
            terms: &terms,
            coeffs: DVector::from_fn(terms.len(), |k, _| {
                0.3 - 0.17 * k as f64 + 0.011 * (k * k) as f64
            }),
        };
        let magnitude: f64 = polynomial.coeffs.iter().map(|c| c.abs()).sum();
        let surface = Surface::new(&polynomial, size);
        let mut model = Buffer2::new_filled(size, 0.0f32);
        surface.remove(&mut model, None, |_, m| m);

        let mut fills = BitBuffer2::new_default(size);
        fills.fill_from_predicate(|idx| idx % 5 == 2);
        let (mut total, mut beside) = (0.0, 0.0);
        for y in 0..size.height {
            for x in 0..size.width {
                let expected =
                    polynomial.at(norm(x as f64, size.width), norm(y as f64, size.height));
                total += expected;
                if !fills.get_at(USizeVec2::new(x, y)) {
                    beside += expected;
                }
                let got = f64::from(model[(x, y)]);
                let bound = 1e-12 * magnitude + f64::from(f32::EPSILON) / 2.0 * expected.abs();
                assert!(
                    (got - expected).abs() <= bound,
                    "degree {degree} at ({x}, {y}): {got} vs {expected}"
                );
            }
        }
        let average = total / size.pixel_count() as f64;
        assert!(
            (surface.mean() - average).abs() <= 1e-12 * magnitude,
            "degree {degree}: mean {} vs {average}",
            surface.mean()
        );
        let average = beside / (size.pixel_count() - fills.count_ones()) as f64;
        assert!((surface.mean_beside(&fills) - average).abs() <= 1e-12 * magnitude);
    }
}

#[test]
fn higher_degree_fits_cubic_better() {
    let size = USize2::new(180, 180);
    let cubic = |x: usize, y: usize| {
        let (nx, ny) = (x as f32 / size.width as f32, y as f32 / size.height as f32);
        0.4 + 0.2 * nx - 0.3 * nx * nx + 0.25 * nx * nx * nx + 0.15 * ny * ny * ny
    };
    let resid_energy = |degree| {
        let mut img = mono_of(size, cubic);
        ExtractBg {
            degree,
            tile_size: 20,
            ..Default::default()
        }
        .apply(&mut img)
        .unwrap();
        energy(img.channel(0).pixels())
    };
    let e1 = resid_energy(1);
    let e3 = resid_energy(3);
    // A degree-3 surface captures the cubic's curvature; degree-1 cannot represent it at all.
    assert!(
        e3 < 0.02 * e1,
        "deg-3 leaves far less residual than deg-1: e3 {e3:.3e} vs e1 {e1:.3e}"
    );
    // deg-3 removes the cubic to a tight residual (only tile-sampling error remains, ~0.2% RMS
    // over a ~0.15-wide range).
    let rms3 = (e3 / size.pixel_count() as f64).sqrt();
    assert!(
        rms3 < 2e-3,
        "deg-3 essentially removes the cubic: residual RMS {rms3:.2e}"
    );
}

#[test]
fn rank_deficient_sample_grid_is_reported_without_mutating_the_image() {
    let mut img = mono_of(USize2::new(8, 64), |x, y| {
        0.2 + 0.01 * x as f32 + 0.001 * y as f32
    });
    let before = img.channel(0).pixels().to_vec();

    let err = ExtractBg {
        degree: 1,
        tile_size: 8,
        iterations: 0,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap_err();

    assert!(
        matches!(
            &err,
            OpError::RankDeficient {
                rank: 2,
                required_rank: 3,
            }
        ),
        "expected the one-column sample grid's rank failure, got {err:?}"
    );
    assert_eq!(
        img.channel(0).pixels(),
        before,
        "a failed fit must not partially rewrite its channel"
    );

    // The same grid's 8 tiles cannot determine a cubic's 10 terms: refused, not lowered to a
    // quadratic, and the image unchanged.
    let err = ExtractBg {
        degree: 3,
        tile_size: 8,
        iterations: 0,
        ..Default::default()
    }
    .apply(&mut img)
    .unwrap_err();
    assert!(
        matches!(
            err,
            OpError::TooFewSamples {
                samples: 8,
                degree: 3
            }
        ),
        "{err:?}"
    );
    assert_eq!(img.channel(0).pixels(), before);
}

/// The standard chain: remove the gradient, then auto-stretch. Each auto stretch must put the
/// background median on its target from a sky subtracted to ≈0, the input that sends a stretch
/// whose target depends on the median onto a degenerate branch.
///
/// 129×129 is an odd count, so the median is one pixel and a monotone curve maps it exactly; 1e-4
/// is the asinh solver's own acceptance, and STF's closed form is tighter. Tiles of 32 give
/// 4 × 4 = 16 samples, enough for the default quadratic's 6 terms.
#[test]
fn auto_stretches_hit_their_target_after_gradient_removal() {
    let size = USize2::new(129, 129);
    let mut rng = TestRng::new(7);
    let sky: Vec<f32> = fill(size, |x, y| {
        let star = if (x % 31, y % 29) == (15, 14) {
            0.6
        } else {
            0.0
        };
        0.08 + 0.0004 * x as f32 + 0.0003 * y as f32 + star
    })
    .into_iter()
    .map(|v| v + 0.002 * rng.next_gaussian_f32())
    .collect();
    for stretch in [Stretch::auto_asinh(), Stretch::auto_stf()] {
        let mut img = mono_image(size, sky.clone());
        ExtractBg {
            tile_size: 32,
            ..Default::default()
        }
        .apply(&mut img)
        .unwrap();
        stretch.apply(&mut img).unwrap();
        let mut px = img.channel(0).pixels().to_vec();
        let median = statistics::median_mut(&mut px);
        let target = StretchMethod::AUTO_TARGET_BG;
        assert!(
            (median - target).abs() < 1e-4,
            "{stretch:?}: background median {median}, want {target}"
        );
    }
}
