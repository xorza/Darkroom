use common::{CancelToken, fs};

use crate::image_ops::ml::backend::OnnxModel;
use crate::image_ops::ml::onnx_runtime;
use crate::image_ops::ml::remove_stars::RemoveStars;
use crate::internals::{init_tracing, real_data, visual};

fn max_of(p: &[f32]) -> f32 {
    p.iter().copied().fold(0.0f32, f32::max)
}

/// Prototype: run a `StarNet2` ONNX over the full bundled (stretched) frame and write input /
/// starless / stars PNGs. ~60 s on a 10-core machine. Run with `--features ml,real-data`.
#[test]
fn starnet_removes_stars() {
    init_tracing();
    let weights = fs::read(real_data::dataset_path("StarNet2_weights.onnx")).unwrap();

    let img = real_data::display_master();
    visual::save_linear(&img, "star_removal/input");
    // Captured before `split` consumes `img`.
    let input = img.intensity_plane();

    let mut remove = RemoveStars::new(
        OnnxModel::from_bytes(onnx_runtime::test_internals::shared(), &weights)
            .expect("the StarNet model loads"),
    );
    // The starless-only path must reproduce `split`'s `starless` exactly; `apply` overwrites in
    // place, so it gets its own copy.
    let mut starless_only = img.clone();
    remove
        .apply(&mut starless_only, &CancelToken::never())
        .expect("starless-only star removal succeeds");

    let result = remove
        .split(img, &CancelToken::never())
        .expect("star removal succeeds");
    visual::save_linear(&result.starless, "star_removal/starless");
    visual::save_linear(&result.stars, "star_removal/stars");
    for channel in 0..starless_only.channel_count() {
        assert_eq!(
            starless_only.channel(channel).pixels(),
            result.starless.channel(channel).pixels()
        );
    }

    // The starless image is no brighter than the input, and a non-trivial amount of (positive) star
    // signal was removed.
    let starless = result.starless.intensity_plane();
    let in_max = max_of(input.pixels());
    let sl_max = max_of(starless.pixels());
    let removed: f32 = input
        .pixels()
        .iter()
        .zip(starless.pixels())
        .map(|(&a, &b)| (a - b).max(0.0))
        .sum::<f32>()
        / input.len() as f32;
    eprintln!("in_max {in_max:.3}  starless_max {sl_max:.3}  mean removed {removed:.4}");
    assert!(sl_max <= in_max + 1e-3, "starless not brighter than input");
    assert!(removed > 1e-4, "star signal was removed (mean {removed})");
}
