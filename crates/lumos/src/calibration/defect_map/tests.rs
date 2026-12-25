use common::{Buffer2, USizeRect2};

use crate::calibration::defect_map::sampling::test_internals::color_samples;
use crate::calibration::defect_map::*;
use crate::combine::stack_config::StackConfig;
use crate::combine::stored_set::StoredSet;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_color::CfaColor;
use crate::image::cfa::mosaic::Mosaic;
use crate::internals::cfa::{XTRANS_PATTERN, cfa_from_plane, make_cfa};
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
use common::Rng;
use glam::USizeVec2;

fn median_mad(mut samples: Vec<f32>) -> MedianMad {
    MedianMad::of_mut(&mut samples)
}

#[test]
fn capped_color_sampling_spans_sensor_and_cfa_phases() {
    let cases = [
        (
            1000,
            800,
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        ),
        (
            1001,
            799,
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr)),
        ),
        (1003, 797, CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN))),
        (1009, 397, CfaType::Mono),
    ];

    for (width, height, cfa_type) in cases {
        let period = match &cfa_type {
            CfaType::Mono => 1,
            CfaType::Mosaic(Mosaic::Bayer(_)) => 2,
            CfaType::Mosaic(Mosaic::XTrans(_)) => 6,
        };

        for target_color in 0..cfa_type.color_count() {
            let mut expected_rows = vec![false; height];
            let mut expected_cols = vec![false; width];
            let mut expected_phases = vec![false; period * period];
            let mut population = 0;
            for y in 0..height {
                for x in 0..width {
                    if cfa_type.slot_at(USizeVec2::new(x, y)) == target_color {
                        expected_rows[y] = true;
                        expected_cols[x] = true;
                        expected_phases[(y % period) * period + x % period] = true;
                        population += 1;
                    }
                }
            }

            let idxs =
                sampling::color_sample_idxs(USize2::new(width, height), cfa_type, target_color);
            assert_eq!(
                idxs.len(),
                population.min(MAX_MEDIAN_SAMPLES),
                "{width}x{height} color {target_color} must receive the full per-color cap"
            );
            assert!(
                idxs.windows(2).all(|pair| pair[0] < pair[1]),
                "sample indices must be sorted and unique"
            );

            let mut sampled_rows = vec![false; height];
            let mut sampled_cols = vec![false; width];
            let mut sampled_phases = vec![false; period * period];
            for idx in idxs {
                let x = idx % width;
                let y = idx / width;
                assert_eq!(cfa_type.slot_at(USizeVec2::new(x, y)), target_color);
                sampled_rows[y] = true;
                sampled_cols[x] = true;
                sampled_phases[(y % period) * period + x % period] = true;
            }
            assert_eq!(
                sampled_rows, expected_rows,
                "{width}x{height} color {target_color} must span every applicable row"
            );
            assert_eq!(
                sampled_cols, expected_cols,
                "{width}x{height} color {target_color} must span every applicable column"
            );
            assert_eq!(
                sampled_phases, expected_phases,
                "{width}x{height} color {target_color} must span every CFA phase"
            );
        }
    }
}

#[test]
fn capped_color_sampling_matches_exact_row_and_column_statistics() {
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    for (width, height) in [(800, 800), (1000, 800), (800, 1000)] {
        for row_pattern in [true, false] {
            let data = Buffer2::from_fn((width, height), |at| {
                let coordinate = if row_pattern { at.y } else { at.x };
                (coordinate / 2) as f32
            });
            let exact = median_mad(
                (0..width * height)
                    .filter(|&idx| cfa_type.slot_at(USizeVec2::new(idx % width, idx / width)) == 0)
                    .map(|idx| data[idx])
                    .collect(),
            );
            let sampled = median_mad(color_samples(&data, cfa_type, 0));
            let level_count = if row_pattern { height / 2 } else { width / 2 };
            let pattern_name = if row_pattern { "row" } else { "column" };
            let expected = ((level_count - 1) as f32 * 0.5, level_count as f32 * 0.25);

            assert_eq!(
                (exact.median, exact.mad),
                expected,
                "{width}x{height} {pattern_name} exact statistics must match the hand-computed \
                     uniform-level median and MAD"
            );
            // A capped sampling takes fewer samples, so only the statistics compare.
            assert_eq!(
                (sampled.median, sampled.mad),
                (exact.median, exact.mad),
                "{width}x{height} {pattern_name} stratification must reproduce exact statistics"
            );
        }
    }
}

#[test]
fn cancelled_detection_returns_error() {
    let image = make_cfa(USize2::new(4, 4), vec![0.5; 16], CfaType::Mono);
    let cancel = CancelToken::new();
    cancel.cancel();

    assert!(matches!(
        DefectMap::new(image.size()).detect_hot(
            &image,
            image.cfa_type(),
            SigmaThreshold::new(5.0),
            &cancel
        ),
        Err(CalibrationError::Cancelled)
    ));
    assert!(matches!(
        DefectMap::new(image.size()).detect_cold(&image, &cancel),
        Err(CalibrationError::Cancelled)
    ));
}

#[test]
fn quantization_floor_scales_with_bit_depth_and_master_count() {
    let size = USize2::new(128usize, 64usize);
    let expected = [10 * size.width + 10, 20 * size.width + 80];
    let below_threshold = [30 * size.width + 20, 40 * size.width + 90];

    for bits in [12u32, 14, 16] {
        let quantization_step = 1.0 / ((1u32 << bits) - 1) as f32;
        for frame_count in [1usize, 16, 64] {
            let sigma =
                quantization_step * QUANTIZATION_SIGMA_PER_STEP / (frame_count as f32).sqrt();
            for gain in [0.5f64, 4.0] {
                let mut pixels = vec![0.05f32; size.pixel_count()];
                for &idx in &expected {
                    pixels[idx] += 6.0 * sigma;
                }
                for &idx in &below_threshold {
                    pixels[idx] += 4.0 * sigma;
                }

                let mut dark = make_cfa(size, pixels, CfaType::Mono);
                dark.metadata.derived.set_quantization_sigma(Some(sigma));
                dark.metadata.header.gain = Some(gain);
                let detected = DefectMap::new(dark.size())
                    .detect_hot(
                        &dark,
                        dark.cfa_type(),
                        SigmaThreshold::new(5.0),
                        &CancelToken::never(),
                    )
                    .unwrap()
                    .hot()
                    .idxs
                    .clone();

                assert_eq!(
                    detected, expected,
                    "{bits}-bit, {frame_count}-frame, gain {gain}: exactly the two 6σ pixels \
                         must pass while both 4σ pixels remain below threshold"
                );
            }
        }
    }
}

/// A stacked master states its inputs' step, and hot detection floors its residuals there: eight
/// noiseless frames, each holding the same rounding of every sample, average to that rounding, so
/// the stack is no finer than one of them.
#[test]
fn cfa_stack_propagates_raw_quantization_into_hot_detection() {
    let (width, height, frame_count) = (128usize, 64usize, 8usize);
    let source_sigma = QUANTIZATION_SIGMA_PER_STEP / 4095.0;
    let master_sigma = source_sigma;
    let expected = [10 * width + 10, 20 * width + 80];
    let below_threshold = [30 * width + 20, 40 * width + 90];

    let images: Vec<CfaImage> = (0..frame_count)
        .map(|_| {
            let mut pixels = vec![0.05f32; width * height];
            for &idx in &expected {
                pixels[idx] += 6.0 * master_sigma;
            }
            for &idx in &below_threshold {
                pixels[idx] += 4.0 * master_sigma;
            }
            let mut image = make_cfa(USize2::new(width, height), pixels, CfaType::Mono);
            image
                .metadata
                .derived
                .set_quantization_sigma(Some(source_sigma));
            image
        })
        .collect();
    let config = StackConfig::plain(StackConfig::light().combine);
    let product = config
        .begin(frame_count)
        .unwrap()
        .combine(StoredSet::from_images(images))
        .unwrap()
        .product;
    assert_eq!(
        product.image.metadata.derived.quantization_sigma(),
        Some(master_sigma),
        "a master states its inputs' step"
    );
    let master = product.into_cfa_master();
    let detected = DefectMap::new(master.size())
        .detect_hot(
            &master,
            master.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap()
        .hot()
        .idxs
        .clone();
    assert_eq!(
        detected, expected,
        "the stacked CFA floor must retain both 6σ pixels and reject both 4σ pixels"
    );
}

#[test]
fn correct_clustered_defect_uses_only_good_neighbors() {
    // A defect whose same-color neighbours are mostly other defects must still be repaired from
    // the few good ones: the defect mask excludes the bad neighbours, whose median would leave the
    // pixel ~uncorrected (≈0.95 here).
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let size = USize2::new(16usize, 16usize);
    // Red pixels sit at (even,even). Target (6,6); make 5 of its 8 stride-2 red neighbours hot.
    let hot = [(6, 6), (4, 6), (8, 6), (6, 4), (6, 8), (4, 4)];
    let mut px = vec![0.5f32; size.pixel_count()];
    for &(x, y) in &hot {
        px[size.idx_of(USizeVec2::new(x, y))] = 0.95;
    }
    let dark = make_cfa(size, px, cfa);
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();
    let mut expected: Vec<usize> = hot.iter().map(|&(x, y)| y * size.width + x).collect();
    expected.sort_unstable();
    assert_eq!(
        defect_map.hot().idxs,
        expected,
        "all six 0.95 red pixels are hot"
    );

    let mut light = make_cfa(size, vec![0.5f32; size.pixel_count()], cfa);
    for &(x, y) in &hot {
        light.data_mut()[size.idx_of(USizeVec2::new(x, y))] = 0.95;
    }
    defect_map.correct(&mut light, None);

    // (6,6)'s only good red neighbours (4,8),(8,4),(8,8) are all 0.5 → median 0.5, despite the
    // five hot neighbours that would otherwise dominate.
    assert_eq!(light.data()[6 * size.width + 6], 0.5);
}

#[test]
fn xtrans_hot_pixel_correction_uses_same_color() {
    // X-Trans hot pixels must be repaired from same-color neighbours, not the global mean.
    let cfa = CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN));
    let size = USize2::new(12usize, 12usize);
    // Distinct per-color baselines so a wrong-color repair is detectable.
    let color_val = |c: usize| match c {
        0 => 0.1, // R
        1 => 0.2, // G
        _ => 0.3, // B
    };
    let build = |corrupt: &[(usize, usize)]| {
        let mut px = vec![0.0f32; size.pixel_count()];
        for y in 0..size.height {
            for x in 0..size.width {
                px[size.idx_of(USizeVec2::new(x, y))] =
                    color_val(cfa.slot_at(USizeVec2::new(x, y)));
            }
        }
        for &(x, y) in corrupt {
            px[size.idx_of(USizeVec2::new(x, y))] = 0.9;
        }
        make_cfa(size, px, cfa)
    };

    let r_hot = (2usize, 0usize); // rows[0][2] = 0 → R
    let b_hot = (0usize, 2usize); // rows[2][0] = 2 → B
    assert_eq!(cfa.slot_at(USizeVec2::new(r_hot.0, r_hot.1)), 0);
    assert_eq!(cfa.slot_at(USizeVec2::new(b_hot.0, b_hot.1)), 2);

    let dark = build(&[r_hot, b_hot]);
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();
    // One R and one B, ascending: (0, 2) is index 24, (2, 0) is index 2.
    assert_eq!(defect_map.hot().idxs, [2, 24]);

    let mut light = build(&[r_hot, b_hot]);
    defect_map.correct(&mut light, None);

    let r_val = light.data()[r_hot.1 * size.width + r_hot.0];
    let b_val = light.data()[b_hot.1 * size.width + b_hot.0];
    assert_eq!(
        (r_val, b_val),
        (0.1, 0.3),
        "each repaired from its own color"
    );
}

#[test]
fn cfa_hot_pixel_detection() {
    let mut pixels = vec![100.0; 36];
    pixels[0] = 10000.0; // hot at (0,0)
    pixels[14] = 10000.0; // hot at (2,2)
    pixels[35] = 10000.0; // hot at (5,5)

    let dark = make_cfa(
        USize2::new(6, 6),
        pixels,
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    );
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();

    assert_eq!(defect_map.hot().idxs, [0, 14, 35]);
}

/// A Bayer repair reads its own color: with red, green and blue at 100, 200 and 50, the hot red
/// at (2, 2) comes back as exactly 100 — any green or blue neighbour in its median would move it.
#[test]
fn cfa_hot_pixel_correction_bayer() {
    let pattern = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let size = USize2::new(6, 6);
    let baseline = [100.0f32, 200.0, 50.0];
    let mut pixels: Vec<f32> = (0..size.pixel_count())
        .map(|i| baseline[pattern.slot_at(size.point_of(i))])
        .collect();
    pixels[2 * 6 + 2] = 10000.0;
    let mut image = make_cfa(size, pixels, pattern);
    DefectMap::from_lists(size, hot(vec![2 * 6 + 2]), vec![])
        .unwrap()
        .correct(&mut image, None);
    assert_eq!(image.data()[2 * 6 + 2], 100.0);
}

#[test]
fn cfa_hot_pixel_correction_mono() {
    let pixels = vec![10.0, 20.0, 30.0, 40.0, 1000.0, 50.0, 60.0, 70.0, 80.0];
    let mut image = make_cfa(USize2::new(3, 3), pixels, CfaType::Mono);

    let defect_map = DefectMap::from_lists(USize2::new(3, 3), hot(vec![4]), vec![]).unwrap();

    defect_map.correct(&mut image, None);

    // Median of [10, 20, 30, 40, 50, 60, 70, 80] = 45
    assert_eq!(image.data()[4], 45.0);
}

#[test]
fn cfa_hot_pixel_detection_large() {
    let size = 500;
    let pixel_count = size * size;
    let mut pixels = vec![100.0; pixel_count];

    let hot_poss = [0, 500, 5000, 50000, 100_000, 200_000, 249_999];
    for &idx in &hot_poss {
        pixels[idx] = 10000.0;
    }

    let dark = make_cfa(
        USize2::new(size, size),
        pixels,
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    );
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();

    assert_eq!(defect_map.hot().idxs, hot_poss);
}

#[test]
fn per_channel_detection_bayer() {
    // 8x8 Bayer RGGB image: red (even x, even y) 100, green 200, blue (odd x, odd y) 50. One red
    // pixel is hot at 500, which per-channel stats detect though 500 might not exceed a global
    // threshold dominated by green = 200.
    let pattern = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let mut pixels = vec![0.0f32; 64];
    for y in 0..8 {
        for x in 0..8 {
            let color = pattern.slot_at(USizeVec2::new(x, y));
            pixels[y * 8 + x] = match color {
                0 => 100.0, // R
                1 => 200.0, // G
                2 => 50.0,  // B
                _ => unreachable!(),
            };
        }
    }
    pixels[0] = 500.0; // (0,0) = R

    let dark = make_cfa(USize2::new(8, 8), pixels, pattern);
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(3.0),
            &CancelToken::never(),
        )
        .unwrap();

    // The hot red is the only defect: nothing green or blue is flagged against the red statistics.
    assert_eq!(defect_map.hot().idxs, [0]);
}

#[test]
fn dark_background_reconstructs_affine_mono_signal_through_image_edges() {
    let size = USize2::new(192usize, 128usize);
    let data = Buffer2::from_fn(size, |at| {
        0.02 + 0.0001 * at.x as f32 + 0.0002 * at.y as f32
    });
    let bg = ColorMesh::measure(MaskedPlane::from(&data), &CfaType::Mono, BG_TILE_SIZE, 0.0);

    for y in 0..size.height {
        for x in 0..size.width {
            let expected = 0.02 + 0.0001 * x as f32 + 0.0002 * y as f32;
            let sky = bg.at(0, USizeVec2::new(x, y)).sky;
            assert!(
                (sky - expected).abs() < 2e-7,
                "affine background mismatch at ({x}, {y}): expected {expected}, got {sky}"
            );
        }
    }
}

#[test]
fn hot_detection_rejects_column_noise_gradient_and_amp_glow_but_keeps_clusters() {
    let size = USize2::new(384usize, 256usize);
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let isolated = [(17usize, 23usize), (201, 48), (312, 190)];
    let mut cluster = Vec::new();
    for y in (124..=132).step_by(2) {
        for x in (156..=164).step_by(2) {
            assert_eq!(cfa.slot_at(USizeVec2::new(x, y)), 0);
            cluster.push((x, y));
        }
    }

    let mut pixels = vec![0.0f32; size.pixel_count()];
    for y in 0..size.height {
        for x in 0..size.width {
            let color = cfa.slot_at(USizeVec2::new(x, y));
            let x_unit = x as f32 / (size.width - 1) as f32;
            let y_unit = y as f32 / (size.height - 1) as f32;
            let baseline = [0.01, 0.02, 0.03][color];
            let gradient = [0.012, 0.018, 0.024][color] * x_unit + 0.01 * y_unit;
            let amp_glow = [0.05, 0.07, 0.09][color] * x_unit * x_unit * (0.5 + 0.5 * y_unit);
            let col_noise = ((x * 13) % 11) as f32 * 0.00004 - 0.0002;
            let noise = ((x * 37 + y * 19) % 17) as f32 * 0.00003 - 0.00024;
            pixels[size.idx_of(USizeVec2::new(x, y))] =
                baseline + gradient + amp_glow + col_noise + noise;
        }
    }

    let mut expected: Vec<usize> = isolated
        .iter()
        .chain(&cluster)
        .map(|&(x, y)| size.idx_of(USizeVec2::new(x, y)))
        .collect();
    expected.sort_unstable();
    for &idx in &expected {
        pixels[idx] += 0.08;
    }

    let dark = make_cfa(size, pixels, cfa);
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();

    assert_eq!(
        defect_map.hot().idxs,
        expected,
        "smooth per-color structure must not become defects, while every injected point and \
             same-color cluster member must remain detectable"
    );
}

#[test]
fn cfa_no_defective_pixels() {
    let pixels = vec![100.0; 36];
    let dark = make_cfa(USize2::new(6, 6), pixels, CfaType::Mono);
    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();
    assert_eq!(defect_map.hot().idxs, [0usize; 0]);
    assert_eq!(defect_map.summary(&CfaType::Mono).defective_pixels, 0);
}

/// Regression for the negative-median-dark bug: a master dark centered near zero (with a negative
/// noise tail, as after bias subtraction) must not flag the sub-zero pixels as defects, only the
/// handful of genuinely hot ones (≪1%).
#[test]
fn near_zero_median_dark_flags_only_hot_pixels() {
    let size = USize2::new(64usize, 64usize);
    let mut pixels: Vec<f32> = (0..size.pixel_count())
        .map(|i| if i % 2 == 0 { -0.0003 } else { 0.0002 })
        .collect();
    for &idx in &[100usize, 2000, 4000] {
        pixels[idx] = 0.5;
    }
    let dark = make_cfa(size, pixels, CfaType::Mono);

    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();

    // Exactly the hot pixels, not the ~half-the-frame sub-zero ones: 3 of 4096 pixels, 0.0732%.
    assert_eq!(defect_map.hot().idxs, [100, 2000, 4000]);
    let summary = defect_map.summary(&CfaType::Mono);
    assert_eq!(summary.defective_pixels, 3);
    assert_eq!(summary.percentage(), 100.0 * 3.0 / 4096.0);
}

/// Cold/dead pixels come from the *flat* (illuminated), where a dead pixel is a dark spot.
#[test]
fn cold_pixels_detected_from_flat() {
    let mut pixels = vec![0.4f32; 36];
    pixels[5] = 0.0; // dead pixel at index 5
    let flat = make_cfa(USize2::new(6, 6), pixels, CfaType::Mono);

    let defect_map = DefectMap::new(flat.size())
        .detect_cold(&flat, &CancelToken::never())
        .unwrap();

    // The dead pixel (0.0) reads below half its uniform 0.4 neighbourhood (0.5·0.4 = 0.2); every
    // normal pixel reads its full 0.4. A flat yields no hot pixels.
    assert_eq!(defect_map.cold_idxs(), [5]);
    assert_eq!(
        defect_map.hot().idxs,
        [0usize; 0],
        "a flat yields no hot pixels"
    );
}

/// A clean (uniform) flat must not flag its own pixels as cold: every pixel equals its
/// neighbourhood median, so none falls below half of it.
#[test]
fn uniform_flat_flags_no_cold() {
    let flat = make_cfa(USize2::new(8, 8), vec![0.5f32; 64], CfaType::Mono);
    let defect_map = DefectMap::new(flat.size())
        .detect_cold(&flat, &CancelToken::never())
        .unwrap();
    assert_eq!(defect_map.summary(&CfaType::Mono).defective_pixels, 0);
}

/// Cold detection must survive a vignetted flat. A steep illumination gradient (0.2 → 0.8 across
/// the frame) defeats any *global* cut: `median − 5σ` goes negative (under-detects), while
/// `0.5 × global_median = 0.25` wrongly flags the whole dim edge (0.2 < 0.25). The
/// local-neighbour ratio flags only the genuinely dead pixel.
#[test]
fn cold_detection_survives_vignetting_gradient() {
    let size = USize2::new(16usize, 16usize);
    let mut pixels: Vec<f32> = (0..size.pixel_count())
        .map(|i| 0.2 + 0.6 * (i % size.width) as f32 / (size.width - 1) as f32)
        .collect();
    for y in 6..10 {
        for x in 2..6 {
            pixels[size.idx_of(USizeVec2::new(x, y))] *= 0.65;
        }
    }
    let dead = 8 * size.width + 8; // (8,8), normally ≈0.52; its 8 neighbours median ≈0.52
    pixels[dead] = 0.0;
    let flat = make_cfa(size, pixels, CfaType::Mono);

    let defect_map = DefectMap::new(flat.size())
        .detect_cold(&flat, &CancelToken::never())
        .unwrap();

    assert_eq!(defect_map.cold_idxs(), [dead]);
    assert_eq!(
        defect_map.hot().idxs,
        [0usize; 0],
        "a flat yields no hot pixels"
    );
}

/// `detect_hot` + `detect_cold` combine hot pixels (from the dark) and cold pixels (from the
/// flat) into one map.
#[test]
fn detect_hot_and_cold_combine() {
    let mut dark_px = vec![0.001f32; 36];
    dark_px[0] = 0.5; // hot
    let dark = make_cfa(USize2::new(6, 6), dark_px, CfaType::Mono);

    let mut flat_px = vec![0.4f32; 36];
    flat_px[5] = 0.0; // dead
    let flat = make_cfa(USize2::new(6, 6), flat_px, CfaType::Mono);

    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap()
        .detect_cold(&flat, &CancelToken::never())
        .unwrap();

    assert_eq!(defect_map.hot().idxs, [0]);
    assert_eq!(defect_map.cold_idxs(), [5]);
    assert_eq!(defect_map.summary(&CfaType::Mono).defective_pixels, 2);
}

/// Each hot pixel keeps the residual its detection tested, and the noise its cut was a multiple of.
/// At the corner of a 6 × 6 frame at 0.25 no photosite lies 6 px away, so the ring has none and the
/// mesh's residual stands: 1 − 0.25, less the residuals' median 0, is 0.75; the flat frame's
/// residuals have no MAD, so the noise is the floor, one `f32` step at the frame's magnitude 1, ε.
/// At (16, 16) of a 32 × 32 ramp 0.25 + x/1024, exact in f32, the ring's plane is the ramp itself,
/// 0.25 + 16/1024 = 0.265625 there, so the excess is 0.734375. The frame's one mesh tile holds the
/// ramp's median instead, 0.25 + 15.5/1024 (the median of 32 columns), which would make it
/// 0.734863….
#[test]
fn a_hot_pixel_keeps_the_residual_its_detection_tested() {
    let mut corner = vec![0.25f32; 36];
    corner[0] = 1.0;
    let dark = make_cfa(USize2::new(6, 6), corner, CfaType::Mono);
    let map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();
    assert_eq!(
        map.hot(),
        &HotPixels {
            idxs: vec![0],
            excess: vec![0.75],
            noise: vec![f32::EPSILON],
        }
    );

    let size = USize2::new(32, 32);
    let mut ramp: Vec<f32> = (0..size.pixel_count())
        .map(|i| 0.25 + (i % size.width) as f32 / 1024.0)
        .collect();
    let hot = size.idx_of(USizeVec2::new(16, 16));
    ramp[hot] = 1.0;
    let dark = make_cfa(size, ramp, CfaType::Mono);
    let map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();
    assert_eq!(map.hot().idxs, [hot]);
    assert_eq!(map.hot().excess, [0.734_375]);
    assert!(map.hot().noise[0].is_finite() && map.hot().noise[0] > 0.0);
}

/// X-Trans cold detection: a dead pixel reads below half its same-color neighbourhood and is the
/// only one flagged.
#[test]
fn xtrans_cold_pixel_detected() {
    let pattern = CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN));
    let size = USize2::new(24usize, 24usize);
    let color_val = |c: usize| 0.1 * (c + 1) as f32;
    let mut px: Vec<f32> = (0..size.pixel_count())
        .map(|i| color_val(pattern.slot_at(USizeVec2::new(i % size.width, i / size.width))))
        .collect();
    let dead = 12 * size.width + 12; // interior G pixel: 0.0 < 0.5 · 0.2 neighbourhood median
    assert_eq!(
        pattern.slot_at(USizeVec2::new(12, 12)),
        1,
        "(12,12) is green"
    );
    px[dead] = 0.0;
    let flat = make_cfa(size, px, pattern);

    let defect_map = DefectMap::new(flat.size())
        .detect_cold(&flat, &CancelToken::never())
        .unwrap();

    // One dead neighbour cannot drag a normal pixel's 24-sample median below half of it.
    assert_eq!(defect_map.cold_idxs(), [dead]);
    assert_eq!(
        defect_map.hot().idxs,
        [0usize; 0],
        "detect_cold sets no hot pixels"
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "cannot feed a defect map")]
fn correct_cfa_dimension_mismatch() {
    let pixels = vec![10.0; 9];
    let mut image = make_cfa(USize2::new(3, 3), pixels, CfaType::Mono);

    let defect_map = DefectMap::from_lists(USize2::new(2, 2), hot(vec![]), vec![]).unwrap();

    defect_map.correct(&mut image, None);
}

/// A pixel both hot and dead is one defective pixel: 4 × 4 with hot {1, 2} and cold {2, 3} is
/// three pixels, 18.75% of 16, and one alone is 6.25%. On RGGB, 1 and 3 are greens of row 0 and 2
/// is a red: red has 1 hot, 1 cold and 1 defective of its 4 photosites, 25%; green 1, 1 and 2 of
/// its 8, 25%; blue none of 4. An index past the sensor is refused rather than stored.
#[test]
fn a_pixel_hot_and_dead_counts_once() {
    let size = USize2::new(4, 4);
    let map = DefectMap::from_lists(size, hot(vec![1, 2]), vec![2, 3]).unwrap();
    let summary = map.summary(&CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)));
    let color = |hot, cold, defective, photosites| ColorDefects {
        hot,
        cold,
        defective,
        photosites,
        at_hot_cap: false,
    };
    assert_eq!(
        summary,
        DefectSummary {
            hot_pixels: 2,
            cold_pixels: 2,
            defective_pixels: 3,
            pixels: 16,
            colors: PerColor::Mosaic([color(1, 1, 1, 4), color(1, 1, 2, 8), color(0, 0, 0, 4)]),
        }
    );
    assert_eq!(summary.percentage(), 18.75);
    assert_eq!(summary.colors.of(CfaColor::Green), Some(&color(1, 1, 2, 8)));
    assert_eq!(
        map.summary(&CfaType::Mono).colors,
        PerColor::Mono(color(2, 2, 3, 16))
    );
    assert_eq!(map.summary(&CfaType::Mono).colors.of(CfaColor::Red), None);
    assert_eq!(
        summary.to_string(),
        "3 defective pixels, 18.750% (R 25.000%, G 25.000%, B 0.000%)"
    );
    assert_eq!(
        map.summary(&CfaType::Mono).to_string(),
        "3 defective pixels, 18.750%"
    );
    let one = DefectMap::from_lists(size, hot(vec![1]), vec![]).unwrap();
    assert_eq!(
        one.summary(&CfaType::Mono).to_string(),
        "1 defective pixel, 6.250%"
    );
    assert!(DefectMap::from_lists(size, hot(vec![16]), vec![]).is_none());
    assert!(DefectMap::from_lists(size, hot(vec![]), vec![15]).is_some());
}

/// `LOWER_RESIDUAL_P1_TO_SIGMA` is `1 / Φ⁻¹(0.99)`: the normal CDF at its reciprocal is 0.99, to
/// the f32 rounding of the constant (its relative ε moves the CDF by `φ(2.326)·2.326·ε`, under
/// 1e-7) and `erf`'s own error.
#[test]
fn the_lower_tail_constant_is_the_reciprocal_normal_percentile() {
    use common::Libm;
    let z = 1.0 / f64::from(LOWER_RESIDUAL_P1_TO_SIGMA);
    let cdf = f64::midpoint(1.0, (z / std::f64::consts::SQRT_2).libm_erf());
    assert!((cdf - 0.99).abs() < 1e-7, "{cdf}");
}

/// A dark where 10% of the pixels run hot (an uncooled sensor's warm population) is held to the
/// cap, its brightest kept. Gaussian noise of σ 0.001 on a level of 0.01, and every tenth pixel
/// `0.02 + 0.01·k` hotter for the `k`-th: 20σ and up, each 10σ above the one before. The lower
/// tail sees noise alone, so σ comes out near 0.001 and the 5σ cut near 0.005 above the median:
/// all 410 stand above it, past the 64 a color of 4096 photosites keeps, whose 1% is 40. The 64
/// kept are the last 64, and the summary says the color reached its cap.
#[test]
fn a_dense_warm_population_is_held_to_the_cap() {
    let size = USize2::new(64, 64);
    let mut rng = Rng::seeded(31);
    let pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let hot = if idx % 10 == 0 {
                0.02 + 0.01 * (idx / 10) as f32
            } else {
                0.0
            };
            0.01 + 0.001 * rng.standard_normal() as f32 + hot
        })
        .collect();
    let dark = make_cfa(size, pixels, CfaType::Mono);
    let map = DefectMap::new(size)
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();
    let expected: Vec<usize> = (346..410).map(|k| 10 * k).collect();
    assert_eq!(map.hot().idxs, expected.as_slice());
    let PerColor::Mono(defects) = map.summary(&CfaType::Mono).colors else {
        unreachable!("a mono sensor has one color")
    };
    assert_eq!(defects.hot, 64);
    assert!(defects.at_hot_cap);
}

/// The ring's plane reads a planar dark exactly where a pixel sits, in the interior and in a
/// corner where the ring is one quadrant; a third of the ring hot does not move it; and a frame
/// too small for a ring gives none. The dark is `0.1 + 0.001·x + 0.002·y` on an RGGB mosaic of
/// 40 × 40, every photosite of a color on the one plane, so the fit is the plane to f32 rounding
/// of the samples (each within 2⁻²⁴ of its value) carried through the solve: 1e-6.
#[test]
fn the_ring_plane_reads_the_level_at_the_pixel() {
    use crate::calibration::defect_map::ring_reference::RingReference;
    let size = USize2::new(40, 40);
    let level = |x: usize, y: usize| 0.1 + 0.001 * x as f32 + 0.002 * y as f32;
    let mut pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| level(idx % size.width, idx / size.width))
        .collect();
    let cfa = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let mut ring = RingReference::default();
    for point in [
        USizeVec2::new(20, 20),
        USizeVec2::new(0, 0),
        USizeVec2::new(39, 38),
    ] {
        let plain = make_cfa(size, pixels.clone(), cfa);
        let read = ring.at(RingFrame::of(plain.data()), &cfa, point).unwrap();
        assert!(
            (read - level(point.x, point.y)).abs() < 1e-6,
            "{point:?}: {read}"
        );
    }
    // Every red photosite at Chebyshev distance 6 or 8 to the left of (20, 20) runs 0.5 hot: a
    // third of its ring.
    for y in (12..=28).step_by(2) {
        for x in [12, 14] {
            pixels[y * size.width + x] += 0.5;
        }
    }
    let spotted = make_cfa(size, pixels, cfa);
    let read = ring
        .at(RingFrame::of(spotted.data()), &cfa, USizeVec2::new(20, 20))
        .unwrap();
    assert!((read - level(20, 20)).abs() < 1e-6, "{read}");
    let tiny = make_cfa(USize2::new(6, 6), vec![0.1; 36], CfaType::Mono);
    assert!(
        ring.at(
            RingFrame::of(tiny.data()),
            &CfaType::Mono,
            USizeVec2::new(3, 3)
        )
        .is_none()
    );
}

/// Hot pixels with an excess of 1 and a noise of 0.1 each, for tests about indices alone.
fn hot(idxs: Vec<usize>) -> HotPixels {
    let excess = vec![1.0; idxs.len()];
    let noise = vec![0.1; idxs.len()];
    HotPixels {
        idxs,
        excess,
        noise,
    }
}

/// A defect is not repaired from another repair: the hot red photosite at (4, 4) of a 10 × 10
/// RGGB frame has its four nearest reds, at distance 2, flagged REPAIRED at 1000. Masked, they
/// leave the median the four at 2√2 and the four at 4, every one 100, so the repair is 100; read,
/// they would make four of its eight neighbours 1000.
#[test]
fn a_defect_is_not_repaired_from_a_repair() {
    let pattern = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let size = USize2::new(10, 10);
    let baseline = [100.0f32, 200.0, 50.0];
    let mut pixels: Vec<f32> = (0..size.pixel_count())
        .map(|i| baseline[pattern.slot_at(size.point_of(i))])
        .collect();
    let repaired = [4 * 10 + 2, 4 * 10 + 6, 2 * 10 + 4, 6 * 10 + 4];
    for idx in repaired {
        pixels[idx] = 1000.0;
    }
    pixels[4 * 10 + 4] = 10000.0;
    let mut image = make_cfa(size, pixels, pattern);
    image.add_flags_at(QualityFlags::REPAIRED, &repaired);
    let map = DefectMap::from_lists(size, hot(vec![4 * 10 + 4]), vec![]).unwrap();
    let mut read = image.clone();
    map.correct(&mut read, None);
    assert_ne!(
        read.data()[4 * 10 + 4],
        100.0,
        "premise: the repairs, read, move it"
    );
    let mut unmeasured = image.unmeasured_mask();
    assert!(
        unmeasured.is_some(),
        "premise: a repair alone builds the mask"
    );
    map.correct(&mut image, unmeasured.as_mut());
    assert_eq!(image.data()[4 * 10 + 4], 100.0);
    assert!(
        unmeasured.unwrap().get(4 * 10 + 4),
        "the defect joins the mask"
    );
}

/// A defect whose every neighbour of its color is masked has nothing to be repaired from: it keeps
/// its value, flagged `DEFECT` alone, where one beside a measured neighbour takes it and is flagged
/// `REPAIRED` too. A 3 × 3 mono frame whose eight outer pixels are hot and whose centre is clean:
/// each hot pixel's eight nearest are the other hot ones and the centre at 1, so each takes the
/// centre's 1; with the centre dead too, none is repaired. Every photosite is saturated in the
/// frame: a repair takes that flag with the value it bounded, and an unrepaired defect keeps both.
#[test]
fn a_defect_with_every_neighbour_masked_is_not_repaired() {
    let size = USize2::new(3, 3);
    let outer: Vec<usize> = (0..9).filter(|&idx| idx != 4).collect();
    let pixels = || {
        let mut pixels = vec![9.0; 9];
        pixels[4] = 1.0;
        let mut image = make_cfa(size, pixels, CfaType::Mono);
        image.add_flags_where(QualityFlags::SATURATED, |_| true);
        image
    };
    let defect = QualityFlags::DEFECT.union(QualityFlags::SATURATED).byte();
    let repaired = QualityFlags::DEFECT.union(QualityFlags::REPAIRED).byte();

    let mut image = pixels();
    DefectMap::from_lists(size, hot(outer.clone()), vec![])
        .unwrap()
        .correct(&mut image, None);
    assert_eq!(image.data().pixels(), &[1.0; 9]);
    let mut flags = vec![repaired; 9];
    flags[4] = QualityFlags::SATURATED.byte();
    assert_eq!(image.flags().unwrap().bytes(), flags.as_slice());

    let mut image = pixels();
    DefectMap::from_lists(size, hot(outer), vec![4])
        .unwrap()
        .correct(&mut image, None);
    assert_eq!(image.data().pixels(), pixels().data().pixels());
    assert_eq!(image.flags().unwrap().bytes(), &[defect; 9]);
}

/// A vignetted flat's dead columns and blocks are found whole and nothing else is, on every filter:
/// a pair of dead columns makes most of a photosite's nearest neighbours dead, so a median of them
/// would vouch for it. The flat falls from 0.5 at the centre to 0.2 in the corners with 0.4% of
/// noise, and its dead pixels read 0.01. At 8 columns the ring of the middle one holds 48 dead of
/// 168 photosites, at 14 × 14 that of the centre 75: under half, as its clip needs.
#[test]
fn dead_columns_and_blocks_are_found_whole() {
    let size = USize2::new(192, 192);
    let columns = (1..=8).map(|width| USizeRect2::new((70, 0).into(), (70 + width, 192).into()));
    let blocks = [2, 3, 6, 10, 14]
        .map(|side| USizeRect2::new((101, 37).into(), (101 + side, 37 + side).into()));
    let defects: Vec<USizeRect2> = columns.chain(blocks).collect();
    for cfa in [
        CfaType::Mono,
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
    ] {
        let mut rng = Rng::seeded(12);
        let response = [0.6, 1.0, 0.8];
        let sound = Buffer2::from_fn(size, |at| {
            let [x, y] = [at.x, at.y].map(|coord| (coord as f32 - 95.5) / 95.5);
            let vignette = 0.5 - 0.15 * (x * x + y * y);
            response[cfa.slot_at(at)] * vignette * (1.0 + 0.004 * rng.standard_normal() as f32)
        });
        for &defect in &defects {
            let mut flat = sound.clone();
            let mut dead = Vec::new();
            for y in defect.min.y..defect.max.y {
                for x in defect.min.x..defect.max.x {
                    let idx = y * size.width + x;
                    flat[idx] = 0.01;
                    dead.push(idx);
                }
            }
            let map = DefectMap::new(size)
                .detect_cold(&cfa_from_plane(flat, cfa), &CancelToken::never())
                .unwrap();
            assert_eq!(map.cold_idxs(), dead, "{cfa:?} {defect:?}");
        }
    }
}

/// A vignette with a hard rim, 0.5 inside a circle and 0.001 past it, holds no dead pixel: the mesh
/// cannot follow the rim and calls the dark side of it dead, but outside a convex rim under half a
/// ring lies inside, so the ring's median level is the dark side's.
#[test]
fn a_hard_vignette_is_not_dead() {
    let size = USize2::new(192, 192);
    let flat = Buffer2::from_fn(size, |at| {
        let [x, y] = [at.x, at.y].map(|coord| coord as f32 - 95.5);
        if x * x + y * y < 80.0 * 80.0 {
            0.5
        } else {
            0.001
        }
    });
    let mesh = ColorMesh::measure(MaskedPlane::from(&flat), &CfaType::Mono, BG_TILE_SIZE, 0.0);
    let screened = (0..size.pixel_count())
        .filter(|&idx| flat[idx] < DEAD_PIXEL_FRACTION * mesh.at(0, size.point_of(idx)).sky)
        .count();
    assert!(screened > 0, "premise: the mesh alone would flag the rim");
    let map = DefectMap::new(size)
        .detect_cold(&cfa_from_plane(flat, CfaType::Mono), &CancelToken::never())
        .unwrap();
    assert_eq!(map.cold_idxs(), [0usize; 0]);
}

/// A dark's scale is fitted on the largest excesses, listed in index order, the first kept of those
/// tied at the cut: of [`MAX_SCALE_PIXELS`] + 3, all at 2 but the second and the last at 3 and the
/// third at 1, the third and the last two at 2 are left out. Up to the count, all are taken.
#[test]
fn the_brightest_are_the_largest_excesses() {
    let count = MAX_SCALE_PIXELS + 3;
    let size = USize2::new(count, 1);
    let mut excess = vec![2.0; count];
    excess[1] = 3.0;
    excess[count - 1] = 3.0;
    excess[2] = 1.0;
    let hot = HotPixels {
        idxs: (0..count).collect(),
        excess,
        noise: vec![0.1; count],
    };
    let map = DefectMap::from_lists(size, hot, vec![]).unwrap();
    let expected: Vec<usize> = [0, 1]
        .into_iter()
        .chain(3..count - 3)
        .chain([count - 1])
        .collect();
    assert_eq!(expected.len(), MAX_SCALE_PIXELS);
    assert_eq!(map.brightest_hot(), expected);

    let few = DefectMap::from_lists(size, self::hot(vec![4, 9, 11]), vec![]).unwrap();
    assert_eq!(few.brightest_hot(), [0, 1, 2]);
}
