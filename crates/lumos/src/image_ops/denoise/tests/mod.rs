#[cfg(feature = "real-data")]
mod real_data;

use common::Libm;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::linear_image::LinearImage;
use crate::image_ops::denoise;
use crate::image_ops::denoise::{Denoise, Smooths, Threshold};
use crate::internals::assertions::{assert_close, bits};
use crate::internals::images::{mono_image, rgb_image};
use crate::internals::synthetic::metrics::pixel_stats;
use crate::internals::synthetic::patterns;
use crate::internals::synthetic::sky_field::SyntheticSkyNoise;
use crate::math::wavelet;
use common::Rng;
use common::USize2;

fn noisy(size: USize2, bg: f32, noise: SyntheticSkyNoise) -> Vec<f32> {
    let mut px = vec![bg; size.pixel_count()];
    patterns::add_gaussian_noise(&mut px, noise.sigma, noise.seed);
    px
}

#[test]
fn hard_and_soft_rules_hand_computed() {
    // Hard: keep |w| >= t, else 0.
    assert_eq!(denoise::hard(0.3, 0.2), 0.3);
    assert_eq!(denoise::hard(-0.3, 0.2), -0.3);
    assert_eq!(denoise::hard(0.1, 0.2), 0.0);
    assert_eq!(denoise::hard(0.2, 0.2), 0.2); // boundary is kept (>=)
    // Soft: sign(w) * max(|w| - t, 0).
    assert_eq!(denoise::soft(0.3, 0.2), 0.3 - 0.2);
    assert_eq!(denoise::soft(-0.3, 0.2), -(0.3 - 0.2));
    assert_eq!(denoise::soft(0.1, 0.2), 0.0);
}

/// White noise reads as white at the second layer, so ρ is 1, and noise a B3 kernel smoothed reads
/// what that kernel leaves of it there. With `a` and `b` the kernel convolved with the layer's fine
/// and coarse smoothing filters, the layer's variance is `(Σa²)² − 2(Σab)² + (Σb²)²`. The quieter
/// quartile of the sixteen tiles reads it up to 3 % low.
#[test]
fn the_second_layer_reads_its_own_noise() {
    let convolved = |x: &[f64], step: usize| {
        let mut out = vec![0.0; x.len() + 4 * step];
        for (idx, &value) in x.iter().enumerate() {
            for (tap, weight) in [1.0, 4.0, 6.0, 4.0, 1.0].into_iter().enumerate() {
                out[idx + tap * step] += value * weight / 16.0;
            }
        }
        out
    };
    // The layer between `fine` and its smooth at hole spacing `step`.
    let layer_sigma = |fine: &[f64], step: usize| {
        let coarse = convolved(fine, step);
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        // The finer filter sits in the middle of the coarser.
        let cross = dot(fine, &coarse[2 * step..]);
        (dot(fine, fine).libm_powi(2) - 2.0 * cross * cross + dot(&coarse, &coarse).libm_powi(2))
            .sqrt()
    };
    let size = USize2::new(512, 512);
    let noise = SyntheticSkyNoise {
        sigma: 0.01,
        seed: 77,
    };
    let mut smooths = Smooths::new(size, None);
    smooths
        .fine
        .pixels_mut()
        .copy_from_slice(&noisy(size, 0.3, noise));
    for before in [vec![1.0], convolved(&[1.0], 1)] {
        // The smooth of the pass before is this pass's image.
        wavelet::atrous_smooth(&smooths.fine, &mut smooths.smooth, 1);
        let image = smooths.smooth.clone();
        wavelet::atrous_smooth(&smooths.smooth, &mut smooths.coarse, 2);
        smooths.advance();
        let expected = 0.01 * layer_sigma(&convolved(&before, 1), 2);
        assert_close!(
            smooths.layer_sigma(|_| false),
            0.985 * expected,
            0.015 * expected
        );
        // Sines of 32 px over the first 300 columns of 512 leave a quarter of the tiles alone.
        for y in 0..size.height {
            for x in 0..300 {
                let phase = core::f32::consts::TAU / 32.0;
                smooths.fine[(x, y)] += 0.05 * (phase * x as f32).libm_sin();
            }
        }
        let with_structure = smooths.layer_sigma(|_| false);
        assert_close!(with_structure, expected, 0.03 * expected);
        // Named out, the quiet columns leave the structure's.
        let structure = smooths.layer_sigma(|idx| idx % size.width >= 384);
        assert!(f64::from(structure) > 2.0 * expected, "{structure}");
        assert_eq!(smooths.layer_sigma(|_| true), 0.0);
        smooths.fine = image;
    }
    let white = [1.0];
    assert_close!(
        layer_sigma(&convolved(&white, 1), 2),
        wavelet::white_noise_sigma(1),
        1e-12
    );
    // The cap on ρ: the second layer over the first of a photosite spread over 3 pixels each way.
    let ratio = |before: &[f64]| layer_sigma(&convolved(before, 1), 2) / layer_sigma(before, 1);
    let spread = [1.0 / 3.0; 3];
    assert_close!(
        ratio(&spread) / ratio(&white),
        denoise::MAX_CORRELATION,
        0.005
    );
}

#[test]
fn denoise_reduces_white_noise_and_preserves_mean() {
    let size = USize2::new(128, 128);
    let (bg, sigma) = (0.5, 0.05);
    let px = noisy(size, bg, SyntheticSkyNoise { sigma, seed: 12345 });
    let in_std = pixel_stats(&px).std as f32;

    let mut img = mono_image(size, px);
    Denoise::default().apply(&mut img).unwrap();
    let out = img.channel(0).to_vec();

    let out_std = pixel_stats(&out).std as f32;
    // The coarse residual of four scales alone holds 0.030 of white noise, and eight seeds leave
    // 0.053 to 0.073, 0.064 on average, so the bound is five of their deviations above.
    assert!(
        out_std <= 0.1 * in_std,
        "white noise reduced: out_std {out_std} vs in_std {in_std}"
    );
    // What denoising removes is thresholded white noise, zero-mean: over 16 384 pixels its mean is
    // of order σ/√n = 4e-4, and the input's own mean sits that close to the background. 2e-3 is
    // five of those.
    assert_close!(pixel_stats(&out).mean, bg, 2e-3, "DC preserved");
}

#[test]
fn higher_k_smooths_more() {
    let size = USize2::new(96, 96);
    let px = noisy(
        size,
        0.5,
        SyntheticSkyNoise {
            sigma: 0.04,
            seed: 7,
        },
    );
    let mut img2 = mono_image(size, px.clone());
    let mut img5 = mono_image(size, px);
    Denoise {
        k: 2.0,
        ..Default::default()
    }
    .apply(&mut img2)
    .unwrap();
    Denoise {
        k: 5.0,
        ..Default::default()
    }
    .apply(&mut img5)
    .unwrap();
    let s2 = pixel_stats(img2.channel(0)).std as f32;
    let s5 = pixel_stats(img5.channel(0)).std as f32;
    assert!(
        s5 < s2,
        "higher k thresholds more, leaving less noise: s5 {s5} vs s2 {s2}"
    );
}

#[test]
fn strength_zero_is_identity_and_blends_between() {
    let size = USize2::new(64, 64);
    let px = noisy(
        size,
        0.5,
        SyntheticSkyNoise {
            sigma: 0.05,
            seed: 3,
        },
    );

    let mut img0 = mono_image(size, px.clone());
    Denoise {
        strength: 0.0,
        ..Default::default()
    }
    .apply(&mut img0)
    .unwrap();
    assert_eq!(
        img0.channel(0).to_vec(),
        px,
        "strength 0 leaves the image untouched"
    );

    // The removed noise depends on the input alone, so the output is affine in the strength: half
    // strength is the midpoint of none and full, to the rounding of each scale's arithmetic over
    // the default scales, of values ≤ 0.8: 16ε of 0.8.
    let mut half = mono_image(size, px.clone());
    let mut full = mono_image(size, px.clone());
    Denoise {
        strength: 0.5,
        ..Default::default()
    }
    .apply(&mut half)
    .unwrap();
    Denoise {
        strength: 1.0,
        ..Default::default()
    }
    .apply(&mut full)
    .unwrap();
    let bound = 16.0 * f32::EPSILON * 0.8;
    for ((&h, &f), &p) in half
        .channel(0)
        .pixels()
        .iter()
        .zip(full.channel(0).pixels())
        .zip(&px)
    {
        assert!(
            (h - f32::midpoint(p, f)).abs() <= bound,
            "{h} between {p} and {f}"
        );
    }
}

/// Sixty-four stars of 100σ and 3 px FWHM over white noise of σ 0.001. A star's peak keeps its
/// height within 0.3σ on average under the bivariate rule, and within 0.1σ under hard
/// thresholding, which leaves its coefficients whole; soft thresholding takes a threshold off each
/// layer, over 1.5σ in all. The sky between comes out quieter under the bivariate rule than under
/// the hard one.
#[test]
fn stars_keep_their_height_and_the_sky_goes_quiet() {
    const SIGMA: f32 = 0.001;
    let size = USize2::new(256, 256);
    let mut pixels = noisy(
        size,
        0.05,
        SyntheticSkyNoise {
            sigma: SIGMA,
            seed: 21,
        },
    );
    let centre = |idx: usize| (16 + 32 * (idx % 8), 16 + 32 * (idx / 8));
    let peaks: Vec<usize> = (0..64)
        .map(|star| {
            let (x, y) = centre(star);
            y * size.width + x
        })
        .collect();
    for star in 0..64 {
        let (cx, cy) = centre(star);
        for y in cy - 8..=cy + 8 {
            for x in cx - 8..=cx + 8 {
                let (dx, dy) = (x as f32 - cx as f32, y as f32 - cy as f32);
                // A Gaussian of FWHM 3: σ² = 9 / (8 ln 2) = 1.623.
                pixels[y * size.width + x] +=
                    100.0 * SIGMA * (-(dx * dx + dy * dy) / (2.0 * 1.623)).libm_exp();
            }
        }
    }
    let run = |threshold| {
        let mut image = mono_image(size, pixels.clone());
        Denoise {
            threshold,
            ..Denoise::default()
        }
        .apply(&mut image)
        .unwrap();
        let out = image.channel(0).pixels();
        let change = peaks
            .iter()
            .map(|&idx| (out[idx] - pixels[idx]) / SIGMA)
            .sum::<f32>()
            / 64.0;
        // The rows midway between two rows of stars.
        let sky: Vec<f32> = (0..size.width).map(|x| out[32 * size.width + x]).collect();
        (change, pixel_stats(&sky).std as f32 / SIGMA)
    };
    let (hard, hard_sky) = run(Threshold::Hard);
    let (soft, _) = run(Threshold::Soft);
    let (bivariate, bivariate_sky) = run(Threshold::Bivariate);
    assert!(hard.abs() <= 0.1, "{hard}");
    assert!(soft <= -1.5, "{soft}");
    assert!(bivariate.abs() <= 0.3, "{bivariate}");
    assert!(bivariate_sky <= 0.2, "{bivariate_sky}");
    assert!(bivariate_sky < hard_sky, "{bivariate_sky} {hard_sky}");
}

/// Noise averaged over 2 × 2 pixels, as a half-pixel bilinear shift leaves it, holds 2.2 to 2.6
/// times the white figure in the coarser layers. Their threshold follows what the second one reads,
/// so 0.16 of it is left by hard thresholding and 0.13 by the bivariate rule, where thresholds at
/// the white figure leave 0.39 and 0.38.
#[test]
fn correlated_noise_goes_with_the_white() {
    let size = USize2::new(256, 256);
    let white = noisy(
        size,
        0.05,
        SyntheticSkyNoise {
            sigma: 0.001,
            seed: 13,
        },
    );
    let pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let (x, y) = (idx % size.width, idx / size.width);
            let at = |x: usize, y: usize| white[y % size.height * size.width + x % size.width];
            (at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4.0
        })
        .collect();
    for (threshold, bound) in [(Threshold::Hard, 0.17), (Threshold::Bivariate, 0.14)] {
        let mut denoised = mono_image(size, pixels.clone());
        Denoise {
            threshold,
            ..Denoise::default()
        }
        .apply(&mut denoised)
        .unwrap();
        let left = pixel_stats(denoised.channel(0)).std / pixel_stats(&pixels).std;
        assert!(left <= bound, "{threshold:?} leaves {left}");
    }
}

/// A sky of 0.1 with σ 0.001 beside a border no frame reached comes out as quiet at the border as
/// elsewhere. The bounds on the rms about 0.1 of the four columns beside it stand over the most
/// that 24 seeds leave there, 0.32σ, 0.08σ and 0.13σ, as in four columns amid the sky: the hard
/// rule keeps a stray coefficient of 3σ whole, 0.15σ of these 384 pixels. A border smoothed in as
/// data leaves 0.75σ to 2.7σ. What the border holds, 0 or 0.9, moves no bit of the data, and it
/// keeps its own.
#[test]
fn a_border_of_fills_leaves_the_sky_beside_it_alone() {
    const SIGMA: f32 = 0.001;
    let size = USize2::new(160, 96);
    let is_fill = |idx: usize| idx % size.width < 64;
    let fills: Vec<usize> = (0..size.pixel_count())
        .filter(|&idx| is_fill(idx))
        .collect();
    let sky = noisy(
        size,
        0.1,
        SyntheticSkyNoise {
            sigma: SIGMA,
            seed: 31,
        },
    );
    let split = |plane: &[f32]| {
        let at = |fill: bool| -> Vec<f32> {
            (0..size.pixel_count())
                .filter(|&idx| is_fill(idx) == fill)
                .map(|idx| plane[idx])
                .collect()
        };
        (at(true), at(false))
    };
    for (threshold, bound) in [
        (Threshold::Hard, 0.35),
        (Threshold::Soft, 0.1),
        (Threshold::Bivariate, 0.15),
    ] {
        let run = |fill: f32| {
            let pixels = (0..size.pixel_count())
                .map(|idx| if is_fill(idx) { fill } else { sky[idx] })
                .collect();
            let mut image = mono_image(size, pixels);
            image.set_flags(PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &fills));
            Denoise {
                threshold,
                ..Denoise::default()
            }
            .apply(&mut image)
            .unwrap();
            image.channel(0).pixels().to_vec()
        };
        let (black, bright) = (run(0.0), run(0.9));
        let (black_fills, black_data) = split(&black);
        let (bright_fills, bright_data) = split(&bright);
        assert_eq!(bits(&black_fills), vec![0.0f32.to_bits(); fills.len()]);
        assert_eq!(bits(&bright_fills), vec![0.9f32.to_bits(); fills.len()]);
        assert_eq!(bits(&black_data), bits(&bright_data), "{threshold:?}");
        let square: f64 = (0..size.height)
            .flat_map(|y| (64..68).map(move |x| y * size.width + x))
            .map(|idx| (f64::from(black[idx]) - 0.1).libm_powi(2))
            .sum();
        let rms = (square / (4 * size.height) as f64).sqrt() / f64::from(SIGMA);
        assert!(rms <= bound, "{threshold:?}: {rms}");
    }
}

/// An image of one value has no noise to take out.
#[test]
fn a_flat_image_is_left_as_it_is() {
    for threshold in [Threshold::Hard, Threshold::Soft, Threshold::Bivariate] {
        let mut image = mono_image(USize2::new(64, 48), vec![0.3; 64 * 48]);
        Denoise {
            threshold,
            ..Denoise::default()
        }
        .apply(&mut image)
        .unwrap();
        assert!(image.channel(0).pixels().iter().all(|&value| value == 0.3));
    }
}

#[test]
fn denoise_preserves_bright_feature() {
    // A bright 8x8 block on a faintly noisy background: the bivariate rule keeps its large
    // coefficients, so the block stays bright while the flat background is smoothed.
    let size = USize2::new(64, 64);
    let mut px = noisy(
        size,
        0.1,
        SyntheticSkyNoise {
            sigma: 0.02,
            seed: 808,
        },
    );
    for yy in 28..36 {
        for xx in 28..36 {
            px[yy * size.width + xx] = 0.9;
        }
    }
    let mut img = mono_image(size, px);
    Denoise::default().apply(&mut img).unwrap();
    let out = img.channel(0).to_vec();

    let interior: Vec<f32> = (30..34)
        .flat_map(|yy| (30..34).map(move |xx| (yy, xx)))
        .map(|(yy, xx)| out[yy * size.width + xx])
        .collect();
    assert!(
        (pixel_stats(&interior).mean as f32) > 0.8,
        "bright feature preserved: interior mean {}",
        (pixel_stats(&interior).mean as f32)
    );
    // A flat corner far from the block is smoothed below the input noise floor.
    let corner: Vec<f32> = (0..10)
        .flat_map(|yy| (0..10).map(move |xx| (yy, xx)))
        .map(|(yy, xx)| out[yy * size.width + xx])
        .collect();
    assert!(
        (pixel_stats(&corner).std as f32) < 0.02,
        "background corner smoothed: {}",
        (pixel_stats(&corner).std as f32)
    );
}

/// Color is denoised channel by channel through one shared scratch: each channel comes out exactly
/// as that plane alone would.
#[test]
fn denoise_is_per_channel_on_rgb() {
    let size = USize2::new(48, 48);
    let planes = [
        noisy(
            size,
            0.5,
            SyntheticSkyNoise {
                sigma: 0.03,
                seed: 2024,
            },
        ),
        noisy(
            size,
            0.5,
            SyntheticSkyNoise {
                sigma: 0.05,
                seed: 4048,
            },
        ),
        noisy(
            size,
            0.5,
            SyntheticSkyNoise {
                sigma: 0.04,
                seed: 6072,
            },
        ),
    ];
    let mut img = rgb_image(
        size,
        [planes[0].clone(), planes[1].clone(), planes[2].clone()],
    );
    Denoise::default().apply(&mut img).unwrap();
    for (channel, plane) in planes.into_iter().enumerate() {
        let mut alone = mono_image(size, plane);
        Denoise::default().apply(&mut alone).unwrap();
        assert_eq!(img.channel(channel).pixels(), alone.channel(0).pixels());
    }
}

#[test]
fn denoise_handles_images_smaller_than_the_kernel() {
    let mut tiny = mono_image(
        USize2::new(3, 3),
        vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9],
    );
    Denoise::default().apply(&mut tiny).unwrap();
    let mut one = mono_image(USize2::new(1, 1), vec![0.42]);
    Denoise::default().apply(&mut one).unwrap();
    assert_eq!(
        one.channel(0).pixels(),
        &[0.42],
        "1x1 has no detail to remove"
    );
}

/// Structure that fills the frame is not noise. A 0.05 checker of sines with a 32 px period over
/// the whole 128 × 128 frame, and white noise of σ 0.001. The finest scale's threshold is
/// 3 × 0.001 × 0.891, and the coarser ones' 3.31 times the same at their responses of 0.201, 0.086
/// and 0.041, as the sines leave the second scale no quiet tile and its noise reads the most a
/// resampling gives. Together they move a pixel by 0.0059 at most, and the sines stay. A σ read
/// off each scale's coefficients would put the threshold above the sines and take them out, moving
/// pixels by up to 0.05.
#[test]
fn structure_filling_the_frame_survives() {
    let size = USize2::new(128, 128);
    let mut rng = Rng::seeded(31);
    let pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let (x, y) = ((idx % 128) as f32, (idx / 128) as f32);
            let phase = core::f32::consts::TAU / 32.0;
            0.5 + 0.05 * (phase * x).libm_sin() * (phase * y).libm_sin()
                + 0.001 * rng.standard_normal() as f32
        })
        .collect();
    let mut image =
        LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), pixels.clone());
    Denoise {
        scales: 4,
        k: 3.0,
        threshold: Threshold::Hard,
        strength: 1.0,
    }
    .apply(&mut image)
    .unwrap();
    let moved = image
        .channel(0)
        .pixels()
        .iter()
        .zip(&pixels)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(moved < 0.0059, "the denoise moved a pixel by {moved}");
}
