use std::array;

use common::Buffer2;
use imaginarium::PlanarImage;

use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image_ops::ml::backend::*;
use crate::image_ops::ml::onnx_runtime;
use crate::internals::assertions::{assert_close, bits};
use common::USize2;

/// A plane whose every sample names its pixel and channel: `c/4 + (x + y·w)/(4·w·h)`, inside
/// `[c/4, c/4 + 1/4)` so nothing reaches the clamp, and distinct at f32 resolution.
fn ramp(size: USize2, channel: usize) -> Buffer2<f32> {
    let count = size.pixel_count();
    let pixels = (0..count)
        .map(|i| channel as f32 / 4.0 + i as f32 / (4.0 * count as f32))
        .collect();
    Buffer2::new(size, pixels)
}

#[test]
fn a_tile_reads_from_its_own_origin_with_each_channel_in_its_own_model_slot() {
    // 640² so the tile origin is not forced to (0,0) and an off-by-one in the row stride shows.
    let (side, tile) = (640usize, USizeVec2::new(128, 96));
    let planar = LinearImage::from(PlanarImage::new_rgb(array::from_fn::<_, 3, _>(|c| {
        ramp(USize2::new(side, side), c)
    })));
    let mut input = vec![0.0f32; WINDOW * WINDOW * 3];
    fill_tile_input(&planar, tile, &mut input);

    for hh in 0..WINDOW {
        for ww in 0..WINDOW {
            let dst = (hh * WINDOW + ww) * 3;
            let src = (tile.y + hh) * side + tile.x + ww;
            for c in 0..3 {
                assert_eq!(
                    input[dst + c],
                    planar.channel(c).pixels()[src],
                    "channel {c} at model ({ww}, {hh})"
                );
            }
        }
    }
}

#[test]
fn a_mono_master_replicates_into_all_three_model_channels() {
    // The net is RGB-only, so a mono master must arrive as R=G=B, and the clamp keeps a
    // sub-background or star-core sample in the [0,1] domain the model was trained on.
    let side = WINDOW;
    let plane = Buffer2::from_fn((side, side), |at| match (at.x, at.y) {
        (0, 0) => -0.25,
        (1, 0) => 1.5,
        _ => 0.5,
    });
    let planar = LinearImage::from(PlanarImage::new_mono(plane));
    let mut input = vec![0.0f32; WINDOW * WINDOW * 3];
    fill_tile_input(&planar, USizeVec2::new(0, 0), &mut input);

    for (pixel, expected) in [(0usize, 0.0f32), (1, 1.0), (2, 0.5), (side * side - 1, 0.5)] {
        assert_eq!(
            &input[pixel * 3..pixel * 3 + 3],
            &[expected; 3],
            "pixel {pixel}"
        );
    }
}

/// Tile origins step by the stride until a window reaches the edge, and that last one sits flush
/// against it: 640 at 448 is 0 then 640 − 512 = 128; 1500 at 448 is 0, 448, 896, then 988; 960 at
/// 448 lands its second window exactly on the edge. A frame one window wide is one tile.
#[test]
fn tile_starts_step_by_the_stride_and_end_flush() {
    for (dim, stride, starts) in [
        (512usize, 256usize, &[0usize][..]),
        (640, 448, &[0, 128]),
        (1500, 448, &[0, 448, 896, 988]),
        (960, 448, &[0, 448]),
        (700, 256, &[0, 188]),
    ] {
        assert_eq!(tile_starts(dim, stride), starts, "{dim} at {stride}");
    }
}

/// The window is `sin²(π(i + ½)/512) = (1 − cos(2π(i + ½)/512))/2`: 9.412e-6 at the edge, 0.14862 at
/// 64 and 0.99999 at 255. It is the same from either edge, and two tiles half a window apart weigh
/// `sin² + cos² = 1` together, a blend that needs no division but at the frame's border.
#[test]
fn the_window_rises_to_the_middle_and_halves_sum_to_one() {
    let window = hann_window();
    assert_eq!(window.len(), WINDOW);
    for (i, weight, tolerance) in [
        (0usize, 9.412e-6, 1e-9),
        (64, 0.148_623, 1e-6),
        (255, 0.999_990_6, 1e-7),
    ] {
        assert_close!(window[i], weight, tolerance, "{i}");
    }
    for i in 0..WINDOW / 2 {
        assert_close!(window[i], f64::from(window[WINDOW - 1 - i]), 1e-7, "{i}");
        assert_close!(window[i] + window[i + WINDOW / 2], 1.0, 1e-6, "{i}");
        assert!(window[i] < window[i + 1] || i == WINDOW / 2 - 1, "{i}");
    }
}

/// A model that returns its input, run over every tile of a frame two tiles a side, blends back to
/// the input. Each pixel is `Σ v·wₖ / Σ wₖ` over at most four tiles: four products, three sums
/// above and three below the line, and the division round by half an ulp each, 5.5ε of `v`. Mono
/// averages its three equal channels first, two sums and a product more: 8ε bounds both.
#[test]
fn an_identity_model_reproduces_the_input() {
    let size = USize2::new(700, 600);
    let rgb = LinearImage::from(PlanarImage::new_rgb(array::from_fn::<_, 3, _>(|c| {
        ramp(size, c)
    })));
    let mono = LinearImage::from(PlanarImage::new_mono(ramp(size, 1)));
    for image in [rgb, mono] {
        let mut output = image.clone();
        output.metadata.header.exposure_time = Some(30.0);
        run_tiles(
            Planes::InPlace(&mut output),
            STRIDE,
            &CancelToken::never(),
            |input, tile| {
                tile.copy_from_slice(input);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(output.channel_count(), image.channel_count());
        assert_eq!(output.metadata.header.exposure_time, Some(30.0));
        for c in 0..image.channel_count() {
            for (i, (&got, &expected)) in output
                .channel(c)
                .pixels()
                .iter()
                .zip(image.channel(c).pixels())
                .enumerate()
            {
                assert!(
                    (got - expected).abs() <= 8.0 * f32::EPSILON * expected,
                    "channel {c}, pixel {i}: {got} vs {expected}"
                );
            }
        }
    }
}

/// A fill keeps its value through a run, in place and apart, mono and color: a model that answers
/// 0.7 everywhere leaves the one flagged pixel at 0.3 and takes the rest to 0.7, to the blend's 8ε.
#[test]
fn a_fill_keeps_its_value_through_the_model() {
    let size = USize2::new(WINDOW, WINDOW);
    let fill = 7 * WINDOW + 5;
    let plane = || {
        let mut plane = Buffer2::new_filled(size, 0.1f32);
        plane.pixels_mut()[fill] = 0.3;
        plane
    };
    let rgb = PlanarImage::new_rgb(array::from_fn::<_, 3, _>(|_| plane()));
    for samples in [rgb, PlanarImage::new_mono(plane())] {
        let mut image = LinearImage::from(samples);
        image.set_flags(PixelFlags::at_idxs(size, QualityFlags::NO_DATA, &[fill]));
        let mut apart = image.clone();
        let mut in_place = image.clone();
        for planes in [
            Planes::InPlace(&mut in_place),
            Planes::Apart {
                input: &image,
                output: &mut apart,
            },
        ] {
            run_tiles(planes, STRIDE, &CancelToken::never(), |_, output| {
                output.fill(0.7);
                Ok(())
            })
            .unwrap();
        }
        for output in [in_place, apart] {
            for channel in 0..output.channel_count() {
                for (idx, &value) in output.channel(channel).pixels().iter().enumerate() {
                    if idx == fill {
                        assert_eq!(value, 0.3, "channel {channel}");
                    } else {
                        assert!(
                            (value - 0.7).abs() <= 8.0 * f32::EPSILON * 0.7,
                            "channel {channel}, pixel {idx}: {value}"
                        );
                    }
                }
            }
        }
    }
}

/// A frame a pixel short of a tile on either side is refused before the model runs; one of a tile's
/// own size runs it once.
#[test]
fn a_frame_under_a_tile_is_refused() {
    for (size, tiles) in [
        (USize2::new(WINDOW - 1, WINDOW), 0),
        (USize2::new(WINDOW, WINDOW - 1), 0),
        (USize2::new(WINDOW, WINDOW), 1),
    ] {
        let mut image = LinearImage::from(PlanarImage::new_mono(Buffer2::new_filled(size, 0.5f32)));
        let mut runs = 0;
        let result = run_tiles(
            Planes::InPlace(&mut image),
            STRIDE,
            &CancelToken::never(),
            |_, _| {
                runs += 1;
                Ok(())
            },
        );
        let refused = matches!(result, Err(MlError::TooSmall(refused)) if refused == size);
        assert_eq!(refused, tiles == 0, "{size}");
        assert_eq!(runs, tiles, "{size}");
    }
}

/// `y = x · x` over one tile: ONNX IR 8, opset 13, a single `Mul` node.
const SQUARE_MODEL: &[u8] = b"\x08\x08:Q\x0a\x0e\x0a\x01x\x0a\x01x\x12\x01y\x22\x03Mul\x12\x01gZ\x1d\x0a\x01x\x12\x18\x0a\x16\x08\x01\x12\x12\x0a\x02\x08\x01\x0a\x03\x08\x80\x04\x0a\x03\x08\x80\x04\x0a\x02\x08\x03b\x1d\x0a\x01y\x12\x18\x0a\x16\x08\x01\x12\x12\x0a\x02\x08\x01\x0a\x03\x08\x80\x04\x0a\x03\x08\x80\x04\x0a\x02\x08\x03B\x04\x0a\x00\x10\x0d";

/// A model computes in f32, on the CPU: each sample squared is the f32 product to the bit, which
/// CoreML's is not. A second model loads into the runtime the first
/// started, and a second runtime is refused.
#[test]
fn a_model_computes_in_f32_and_a_process_has_one_runtime() {
    let runtime = onnx_runtime::test_internals::shared();
    let input: Vec<f32> = (0..WINDOW * WINDOW * 3)
        .map(|i| i as f32 / (WINDOW * WINDOW * 3) as f32)
        .collect();
    let squares: Vec<f32> = input.iter().map(|v| v * v).collect();
    for _ in 0..2 {
        let mut model = OnnxModel::from_bytes(runtime, SQUARE_MODEL).unwrap();
        let mut output = vec![0.0; input.len()];
        model.infer(&input, &mut output).unwrap();
        assert_eq!(bits(&output), bits(&squares));
    }

    let second = OnnxModel::from_bytes(&OnnxRuntime::default(), SQUARE_MODEL).unwrap_err();
    assert!(matches!(second, MlError::Model(_)), "{second:?}");
}

/// Bytes that hold no model are the model's own error.
#[test]
fn bytes_of_no_model_are_refused() {
    let error =
        OnnxModel::from_bytes(onnx_runtime::test_internals::shared(), b"not a model").unwrap_err();
    assert!(matches!(error, MlError::Model(_)), "{error:?}");
}

/// The whole-frame blend the band replaced: every tile's weighted sums, normalized once all are
/// in.
fn whole_frame_blend(
    image: &LinearImage,
    stride: usize,
    mut infer: impl FnMut(&[f32], &mut [f32]),
) -> Vec<Vec<f32>> {
    let (width, height) = (image.width(), image.height());
    let mut sums = [
        vec![0.0f32; width * height],
        vec![0.0; width * height],
        vec![0.0; width * height],
    ];
    let mut weight = vec![0.0f32; width * height];
    let window = hann_window();
    let mut input = vec![0.0f32; WINDOW * WINDOW * 3];
    let mut output = vec![0.0f32; WINDOW * WINDOW * 3];
    for &ty in &tile_starts(height, stride) {
        for &tx in &tile_starts(width, stride) {
            fill_tile_input(image, USizeVec2::new(tx, ty), &mut input);
            infer(&input, &mut output);
            for hh in 0..WINDOW {
                for ww in 0..WINDOW {
                    let fw = window[ww] * window[hh];
                    let idx = (ty + hh) * width + tx + ww;
                    let s = (hh * WINDOW + ww) * 3;
                    for c in 0..3 {
                        sums[c][idx] += output[s + c] * fw;
                    }
                    weight[idx] += fw;
                }
            }
        }
    }
    if image.is_rgb() {
        sums.iter()
            .map(|sum| {
                sum.iter()
                    .zip(&weight)
                    .map(|(&sum, &wt)| (sum / wt).clamp(0.0, 1.0))
                    .collect()
            })
            .collect()
    } else {
        vec![
            (0..width * height)
                .map(|i| {
                    ((sums[0][i] + sums[1][i] + sums[2][i]) / (3.0 * weight[i])).clamp(0.0, 1.0)
                })
                .collect(),
        ]
    }
}

/// A band of [`WINDOW`] rows blends what the whole frame blended, bit for bit, read in place or
/// written apart. A model that squares its input and adds a tenth of the tile's count makes every
/// overlap matter; 600 × 1100 at 384 runs tile rows at 0, 384 and 588, so a band row is reused and
/// the last tile row is short.
#[test]
fn a_band_blends_what_the_whole_frame_blended() {
    let size = USize2::new(600, 1100);
    let rgb = LinearImage::from(PlanarImage::new_rgb(array::from_fn::<_, 3, _>(|c| {
        ramp(size, c)
    })));
    let mono = LinearImage::from(PlanarImage::new_mono(ramp(size, 1)));
    let model = || {
        let mut count = 0.0f32;
        move |input: &[f32], output: &mut [f32]| {
            count += 1.0;
            for (out, &value) in output.iter_mut().zip(input) {
                *out = value * value + count / 10.0;
            }
        }
    };
    for image in [rgb, mono] {
        let expected = whole_frame_blend(&image, MAX_STRIDE, model());
        let mut in_place = image.clone();
        let mut infer = model();
        run_tiles(
            Planes::InPlace(&mut in_place),
            MAX_STRIDE,
            &CancelToken::never(),
            |input, output| {
                infer(input, output);
                Ok(())
            },
        )
        .unwrap();
        let zeroed = || Buffer2::new_filled(size, 0.0f32);
        let mut apart = if image.is_rgb() {
            LinearImage::from(PlanarImage::new_rgb(array::from_fn::<_, 3, _>(|_| {
                zeroed()
            })))
        } else {
            LinearImage::from(PlanarImage::new_mono(zeroed()))
        };
        let mut infer = model();
        run_tiles(
            Planes::Apart {
                input: &image,
                output: &mut apart,
            },
            MAX_STRIDE,
            &CancelToken::never(),
            |input, output| {
                infer(input, output);
                Ok(())
            },
        )
        .unwrap();
        for (c, expected) in expected.iter().enumerate() {
            assert_eq!(
                bits(in_place.channel(c).pixels()),
                bits(expected),
                "channel {c} in place"
            );
            assert_eq!(
                bits(apart.channel(c).pixels()),
                bits(expected),
                "channel {c} apart"
            );
        }
    }
}

/// A cancel stops the run before the next tile: a token set before the run runs no tile, and one
/// set by the second tile of a 3 × 3 grid (1000² at 256: starts 0, 256 and 488) lets that tile
/// finish and runs no third.
#[test]
fn a_cancel_stops_the_run_before_the_next_tile() {
    for (cancel_at, tiles_run) in [(0usize, 0usize), (2, 2)] {
        let mut image = LinearImage::from(PlanarImage::new_mono(Buffer2::new_filled(
            (1000, 1000),
            0.5f32,
        )));
        let cancel = CancelToken::new();
        if cancel_at == 0 {
            cancel.cancel();
        }
        let mut tiles = 0;
        let error = run_tiles(Planes::InPlace(&mut image), STRIDE, &cancel, |_, _| {
            tiles += 1;
            if tiles == cancel_at {
                cancel.cancel();
            }
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(error, MlError::Cancelled), "{error:?}");
        assert_eq!(tiles, tiles_run, "cancelled at {cancel_at}");
    }
}
