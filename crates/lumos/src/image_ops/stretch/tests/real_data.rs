//! Real-data stretching: load the bundled stacked light frame, stretch it with each method, and
//! write viewable JPEGs. Gated behind the `real-data` feature (dataset in `test_data/lumos_data/`).

use crate::image_ops::color_calibration::neutralize_bg::NeutralizeBg;
use crate::image_ops::color_calibration::scnr::Scnr;
use crate::image_ops::stretch::{ColorMode, Stretch, StretchMethod};
use crate::internals::init_tracing;
use crate::internals::real_data;
use crate::internals::visual;
use crate::math::statistics;

#[derive(Debug)]
struct Stats {
    min: f32,
    max: f32,
    median: f32,
}

fn stats(pixels: &[f32]) -> Stats {
    let min = pixels.iter().copied().fold(f32::INFINITY, f32::min);
    let max = pixels.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut scratch = pixels.to_vec();
    Stats {
        min,
        max,
        median: statistics::median_mut(&mut scratch),
    }
}

#[test]
fn stretch_stacked_light() {
    init_tracing();

    let mut image = real_data::linear_master();
    assert!(image.width() > 0 && image.height() > 0);

    NeutralizeBg.apply(&mut image).unwrap();

    // A linear stacked frame before any display stretch: the background sits near zero (read noise
    // dips some pixels slightly negative, which is correct calibration) with a stellar tail whose
    // peaks exceed 1. The stretch caps the output back into [0,1].
    let input = stats(image.intensity_plane().pixels());
    eprintln!("input {}x{}: {input:?}", image.width(), image.height());
    assert!(
        input.median.abs() < 0.05,
        "a calibrated linear background sits at zero: {input:?}"
    );
    assert!(
        input.max > 0.5,
        "has a bright stellar tail far above the zero background: {input:?}"
    );

    for (name, config) in [
        ("stf", Stretch::auto_stf()),
        ("asinh", Stretch::auto_asinh()),
        // GHS applied cold to linear data: the background sits at ~0, so the symmetry point is at 0
        // and the strength must be large, a D of 5000 (the b=-1 logarithmic family lifts the faint signal).
        (
            "ghs",
            Stretch {
                method: StretchMethod::Ghs {
                    black_point: 0.0,
                    strength: 8.517_393,
                    local_intensity: -1.0,
                    symmetry_point: 0.0,
                    shadow_protection: 0.0,
                    highlight_protection: 1.0,
                },
                color: ColorMode::ColorPreserving,
            },
        ),
    ] {
        let mut stretched = image.clone();
        config.apply(&mut stretched).unwrap();

        let out = stats(stretched.intensity_plane().pixels());
        eprintln!("{name}: {out:?}");

        assert!(
            out.min >= 0.0 && out.max <= 1.0 + 1e-3,
            "{name} output stays in [0,1]: {out:?}"
        );
        assert!(
            out.median > input.median,
            "{name} lifts the background out of the shadows: {} -> {}",
            input.median,
            out.median
        );
        assert!(
            out.max - out.min > 0.5,
            "{name} spreads contrast across the range: {out:?}"
        );

        Scnr::default().apply(&mut stretched).unwrap();
        visual::save_linear(&stretched, &format!("stretch/stacked_light_{name}"));
    }

    // Two-stage Milky-Way contrast, the realistic GHS workflow. A gentle auto-asinh first lifts
    // the dust into the mid-shadows (background median ~0.2), where a contrast pass centered just
    // above the background (`sp` on the dust) is intuitive, with `lp` keeping the background dark
    // and `hp` protecting the star cores.
    let mut staged = image.clone();
    Stretch::auto_asinh().apply(&mut staged).unwrap();
    Stretch {
        method: StretchMethod::Ghs {
            black_point: 0.0,
            strength: 1.386_294,
            local_intensity: 0.0,
            symmetry_point: 0.3,
            shadow_protection: 0.15,
            highlight_protection: 0.9,
        },
        color: ColorMode::ColorPreserving,
    }
    .apply(&mut staged)
    .unwrap();
    let out = stats(staged.intensity_plane().pixels());
    eprintln!("asinh+ghs: {out:?}");
    assert!(
        out.min >= 0.0 && out.max <= 1.0 + 1e-3,
        "asinh+ghs output stays in [0,1]: {out:?}"
    );
    Scnr::default().apply(&mut staged).unwrap();
    visual::save_linear(&staged, "stretch/stacked_light_asinh_ghs");
}
