use crate::internals::synthetic::bgs::Vignette;
use crate::internals::synthetic::camera::{BiasField, FlatField, SensorDefects};
use crate::internals::synthetic::metrics::pixel_stats;
use crate::internals::synthetic::observe::*;
use crate::internals::synthetic::scene::{BgField, TrueSource};
use common::USize2;

#[derive(Debug)]
struct Peak {
    x: usize,
    y: usize,
}

fn argmax_xy(pixels: &[f32], width: usize) -> Peak {
    let (i, _) = pixels
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .unwrap();
    Peak {
        x: i % width,
        y: i / width,
    }
}

/// The forward model end to end, as the module doc gives it: 80 stars scattered 16 px inside a
/// 512 × 512 scene, rendered through a realistic camera, give a frame of the scene's size and a
/// truth holding every star on the sensor and inside the margin.
#[test]
fn the_forward_model_renders_a_scene_to_grade_against() {
    use crate::internals::synthetic::camera::Camera;
    use crate::internals::synthetic::scene::{Scatter, StarPlacement};

    let size = USize2::new(512, 512);
    let scene = Scene::scatter(
        size,
        Scatter {
            count: 80,
            flux: (5.0, 200.0),
            placement: StarPlacement::Uniform { margin: 16.0 },
            seed: 42,
        },
        BgField::Uniform { level: 0.05 },
    );
    let frame = render(&scene, &Camera::realistic(3.5), &Observation::reference(1));
    assert_eq!(frame.image.size(), size);
    assert_eq!(frame.truth.sources.len(), 80);
    assert!(frame.truth.sources.iter().all(|source| {
        let at = source.pos;
        (16.0..=496.0).contains(&at.x) && (16.0..=496.0).contains(&at.y)
    }));
}

#[test]
fn ideal_render_equals_clean() {
    // Dim scene so the clean peak stays below saturation (no clamp difference).
    let scene = Scene::single(
        USize2::new(64, 64),
        TrueSource {
            pos: DVec2::new(32.0, 32.0),
            flux: 2.0,
        },
        BgField::Uniform { level: 0.1 },
    );
    let frame = render(&scene, &Camera::ideal(3.0), &Observation::reference(1));
    let img = frame.image.channel(0).pixels();
    let clean = frame.truth.clean.pixels();
    assert!(img.iter().all(|&p| p <= 1.0));
    for (a, b) in img.iter().zip(clean) {
        assert_eq!(a, b, "ideal render must be noiseless");
    }
}

#[test]
fn source_lands_at_transformed_position() {
    let scene = Scene::single(
        USize2::new(64, 64),
        TrueSource {
            pos: DVec2::new(20.0, 20.0),
            flux: 5.0,
        },
        BgField::Uniform { level: 0.0 },
    );
    let obs = Observation {
        transform: Transform::translation(DVec2::new(5.0, -3.0)),
        ..Observation::reference(1)
    };
    let frame = render(&scene, &Camera::ideal(3.0), &obs);
    assert_eq!(frame.truth.sources[0].pos, DVec2::new(25.0, 17.0));
    let Peak { x: px, y: py } = argmax_xy(frame.image.channel(0).pixels(), 64);
    assert_eq!((px, py), (25, 17));
}

#[test]
fn flux_conserved_in_clean() {
    let scene = Scene::single(
        USize2::new(81, 81),
        TrueSource {
            pos: DVec2::new(40.0, 40.0),
            flux: 50.0,
        },
        BgField::Uniform { level: 0.0 },
    );
    let frame = render(&scene, &Camera::ideal(4.0), &Observation::reference(1));
    let sum: f32 = frame.truth.clean.pixels().iter().sum();
    assert!((sum - 50.0).abs() < 1.0, "sum {sum}");
}

#[test]
fn flat_applied_to_clean_truth() {
    // Uniform 0.3 sky under a vignette of 1 at the centre pixel and 0.5 at the corner: clean = bg ×
    // flat.
    let scene = Scene {
        size: USize2::new(64, 64),
        sources: vec![],
        bg: BgField::Uniform { level: 0.3 },
    };
    let camera = Camera {
        flat: FlatField {
            vignette: Some(Vignette {
                center: 1.0,
                edge: 0.5,
                falloff: 2.0,
            }),
            color_gain: [1.0; 3],
        },
        ..Camera::ideal(3.0)
    };
    let frame = render(&scene, &camera, &Observation::reference(1));
    let clean = frame.truth.clean.pixels();
    assert_eq!((clean[32 * 64 + 32], clean[0]), (0.3, 0.15));
}

/// A pixel's variance is its shot noise, 0.2/50 000, the dark current's, 0.05/50 000², and the read
/// noise's, (3/50 000)²: a σ of 0.0020009. Over 16 384 pixels the sample σ scatters by 1/√(2·16
/// 384) of it, 0.55 %, and the mean by 0.0020009/128 = 1.56e-5, about a sky of 0.2 and a dark
/// pedestal of 0.05/50 000 = 1e-6; each is held to five of those.
#[test]
fn noise_has_the_variance_of_its_parts_and_keeps_the_mean() {
    let scene = Scene {
        size: USize2::new(128, 128),
        sources: vec![],
        bg: BgField::Uniform { level: 0.2 },
    };
    let ideal = render(&scene, &Camera::ideal(3.0), &Observation::reference(7));
    let noisy = render(&scene, &Camera::realistic(3.0), &Observation::reference(7));
    let s_ideal = pixel_stats(ideal.image.channel(0).pixels());
    let s_noisy = pixel_stats(noisy.image.channel(0).pixels());
    assert!(s_ideal.std < 1e-6, "ideal std {}", s_ideal.std);
    assert!(
        (s_noisy.std / 0.002_000_9 - 1.0).abs() < 0.028,
        "noisy std {}",
        s_noisy.std
    );
    assert!(
        (s_noisy.mean - 0.200_001).abs() < 7.8e-5,
        "noisy mean {}",
        s_noisy.mean
    );
}

#[test]
fn dither_shifts_peak() {
    let scene = Scene::single(
        USize2::new(64, 64),
        TrueSource {
            pos: DVec2::new(20.0, 32.0),
            flux: 5.0,
        },
        BgField::Uniform { level: 0.0 },
    );
    let frame = |dx: f64| {
        let obs = Observation {
            transform: Transform::translation(DVec2::new(dx, 0.0)),
            exposure_s: 1.0,
            seeing_scale: 1.0,
            seed: 1,
        };
        render(&scene, &Camera::ideal(3.0), &obs)
    };
    let Peak { x: x0, .. } = argmax_xy(frame(0.0).image.channel(0).pixels(), 64);
    let Peak { x: x1, .. } = argmax_xy(frame(8.0).image.channel(0).pixels(), 64);
    assert_eq!(x0, 20);
    assert_eq!(x1, 28);
}

#[test]
fn bias_and_defects_applied() {
    let scene = Scene {
        size: USize2::new(32, 32),
        sources: vec![],
        bg: BgField::Uniform { level: 0.2 },
    };
    let camera = Camera {
        bias: BiasField {
            offset: 0.05,
            bad_cols: vec![],
        },
        defects: SensorDefects {
            hot: vec![(10, 10, 0.5)],
            dead: vec![(5, 5)],
        },
        ..Camera::ideal(3.0)
    };
    let frame = render(&scene, &camera, &Observation::reference(1));
    let px = frame.image.channel(0).pixels();
    // Ordinary pixel = signal + bias; hot pixel adds its excess; a dead pixel has no signal, so it
    // reads the bias alone. The ideal camera's flat is 1, so each sum is these f32 additions.
    assert_eq!(px[0], 0.2 + 0.05);
    assert_eq!(px[10 * 32 + 10], 0.2 + 0.05 + 0.5);
    assert_eq!(px[5 * 32 + 5], 0.05);
}

#[test]
fn saturation_clamps_bright_source() {
    // A flux-20 source at fwhm 3 has a clean peak ~2.0; the well clips it at `saturation`.
    let scene = Scene::single(
        USize2::new(64, 64),
        TrueSource {
            pos: DVec2::new(32.0, 32.0),
            flux: 20.0,
        },
        BgField::Uniform { level: 0.1 },
    );
    let camera = Camera {
        saturation: 0.8,
        ..Camera::ideal(3.0)
    };
    let frame = render(&scene, &camera, &Observation::reference(1));
    let px = frame.image.channel(0).pixels();
    let max = px.iter().copied().fold(0.0f32, f32::max);
    assert!(
        (max - 0.8).abs() < 1e-6,
        "saturation must clamp the peak to 0.8, got {max}"
    );
    assert!(
        px.iter().all(|&p| p <= 0.8 + 1e-6),
        "no pixel may exceed the saturation level"
    );
    // Truth keeps the unclamped clean signal (peak well above the clip).
    let clean_max = frame
        .truth
        .clean
        .pixels()
        .iter()
        .copied()
        .fold(0.0f32, f32::max);
    assert!(
        clean_max > 1.0,
        "clean truth peak {clean_max} should be unclamped"
    );
}

#[test]
fn bad_columns_raise_their_column() {
    let scene = Scene {
        size: USize2::new(32, 32),
        sources: vec![],
        bg: BgField::Uniform { level: 0.1 },
    };
    let camera = Camera {
        bias: BiasField {
            offset: 0.0,
            bad_cols: vec![(7, 0.2)],
        },
        ..Camera::ideal(3.0)
    };
    let frame = render(&scene, &camera, &Observation::reference(1));
    let px = frame.image.channel(0).pixels();
    // Column 7 sits 0.2 above the 0.1 sky; its neighbour stays at sky level.
    for y in 0..32 {
        assert!(
            (px[y * 32 + 7] - 0.3).abs() < 1e-6,
            "bad column y={y}: {}",
            px[y * 32 + 7]
        );
        assert!(
            (px[y * 32 + 6] - 0.1).abs() < 1e-6,
            "neighbour y={y}: {}",
            px[y * 32 + 6]
        );
    }
}

#[test]
fn exposure_scales_dark_cur() {
    // Dark pedestal = dark_rate·exposure/full_well. With read noise off and an empty sky, the
    // mean pixel is that pedestal: 5·1/50 000 = 1e-4 and 5·100/50 000 = 0.01. The mean of 16 384
    // Poisson counts of 5 and 500 scatters by √5/50 000/128 = 3.5e-7 and √500/50 000/128 = 3.5e-6,
    // each held to five of those.
    let scene = Scene {
        size: USize2::new(128, 128),
        sources: vec![],
        bg: BgField::Uniform { level: 0.0 },
    };
    let camera = Camera {
        read_noise_e: 0.0,
        dark_current_e_per_s: 5.0,
        ..Camera::realistic(3.0)
    };
    let short = render(
        &scene,
        &camera,
        &Observation {
            exposure_s: 1.0,
            ..Observation::reference(5)
        },
    );
    let long = render(
        &scene,
        &camera,
        &Observation {
            exposure_s: 100.0,
            ..Observation::reference(5)
        },
    );
    let m_short = pixel_stats(short.image.channel(0).pixels()).mean;
    let m_long = pixel_stats(long.image.channel(0).pixels()).mean;
    assert!((m_long - 0.01).abs() < 1.8e-5, "long: {m_long}");
    assert!((m_short - 1e-4).abs() < 1.8e-6, "short: {m_short}");
}
