use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::mosaic::Mosaic;
use crate::internals::synthetic::camera::*;
use common::Libm as _;

fn render_one(psf: PsfModel, size: usize, flux: f32) -> Vec<f32> {
    let mut pixels = Buffer2::new_filled((size, size), 0.0f32);
    let c = size as f32 / 2.0;
    psf.render(&mut pixels, Vec2::splat(c), flux);
    pixels.pixels().to_vec()
}

#[test]
fn gaussian_psf_conserves_flux() {
    // A wide canvas captures essentially all of the 4σ-truncated profile.
    let pixels = render_one(PsfModel::gaussian(4.0), 81, 100.0);
    let sum: f32 = pixels.iter().sum();
    assert!((sum - 100.0).abs() < 1.0, "sum {sum}");
}

#[test]
fn moffat_psf_conserves_flux() {
    // β=2.5, rendered to 8α: enclosed fraction 1-(1+64)^-1.5 ≈ 0.998.
    let pixels = render_one(
        PsfModel::Moffat {
            fwhm: 4.0,
            beta: 2.5,
        },
        121,
        100.0,
    );
    let sum: f32 = pixels.iter().sum();
    assert!((sum - 100.0).abs() < 2.0, "sum {sum}");
}

/// The default flat is 1 everywhere, each photosite of a mosaic takes its color's gain, a mono
/// sensor the first, and a vignette reads its centre level at the centre pixel (32, 32) and its
/// edge level at the corner (0, 0), which sits at the corner radius: `1 + (0.5 − 1)·1`, exact in
/// f32. Times the gain 1.25, also exact.
#[test]
fn flat_field_color_gain_and_vignette() {
    let flat = FlatField::default().render(USize2::new(8, 8), &CfaType::Mono);
    assert!(flat.iter().all(|&f| f == 1.0));

    let ff = FlatField {
        vignette: None,
        color_gain: [0.9, 1.0, 1.25],
    };
    assert!(
        ff.render(USize2::new(4, 4), &CfaType::Mono)
            .iter()
            .all(|&f| f == 0.9)
    );
    // RGGB: R G on even rows, G B on odd ones.
    let rggb = ff.render(
        USize2::new(4, 2),
        &CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    );
    assert_eq!(rggb.pixels(), [0.9, 1.0, 0.9, 1.0, 1.0, 1.25, 1.0, 1.25]);

    let vig = FlatField {
        vignette: Some(Vignette {
            center: 1.0,
            edge: 0.5,
            falloff: 2.0,
        }),
        color_gain: [1.0, 1.0, 1.25],
    };
    let map = vig.render(USize2::new(64, 64), &CfaType::Mono);
    assert_eq!((map[32 * 64 + 32], map[0]), (1.0, 0.5));
    // BGGR puts blue at every even row's even column, so at (32, 32) and (0, 0).
    let map = vig.render(
        USize2::new(64, 64),
        &CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr)),
    );
    assert_eq!((map[32 * 64 + 32], map[0]), (1.25, 0.5 * 1.25));
}

#[test]
fn psf_fwhm_accessor() {
    assert_eq!(PsfModel::gaussian(3.5).fwhm(), 3.5);
    assert_eq!(
        PsfModel::Moffat {
            fwhm: 4.0,
            beta: 3.0
        }
        .fwhm(),
        4.0
    );
}

/// A PSF renders as the profile of its width under the peak its flux gives. FWHM 4 is a σ of
/// 4/2.3548200 = 1.6986436, and a flux of 100 a peak of 100/(2πσ²) = 5.5159; an eccentricity of 0.6
/// splits σ into σ/√0.8 and σ·√0.8, whose product and so the peak are the round one's. A Moffat of
/// β 2.5 has α = 4/(2√(2^0.4 − 1)) = 3.5383 and a peak of 100·1.5/(πα²). Seeing of 2 doubles each
/// width, a quarter of the peak, and keeps the shape.
#[test]
fn a_psf_is_the_profile_of_its_width_at_the_peak_of_its_flux() {
    let sigma = 4.0 / 2.354_82_f32;
    let ratio = 0.8_f32.sqrt();
    let gaussian = |scale: f32| StarProfile::Gaussian {
        sigma_x: scale * sigma / ratio,
        sigma_y: scale * sigma * ratio,
        angle: 0.3,
    };
    let peak = 100.0 / (2.0 * PI * sigma * sigma);
    let elongated = PsfModel::Gaussian {
        fwhm: 4.0,
        eccentricity: 0.6,
        angle: 0.3,
    };
    let alpha = 2.0 / (2.0_f32.libm_powf(0.4) - 1.0).sqrt();
    let moffat = |scale: f32| StarProfile::Moffat {
        alpha: scale * alpha,
        beta: 2.5,
    };
    let moffat_peak = 100.0 * 1.5 / (PI * alpha * alpha);
    let wings = PsfModel::Moffat {
        fwhm: 4.0,
        beta: 2.5,
    };
    for (psf, profile, amplitude) in [
        (PsfModel::gaussian(4.0), StarProfile::gaussian(sigma), peak),
        (elongated, gaussian(1.0), peak),
        (elongated.with_seeing(2.0), gaussian(2.0), peak / 4.0),
        (wings, moffat(1.0), moffat_peak),
        (wings.with_seeing(2.0), moffat(2.0), moffat_peak / 4.0),
    ] {
        let size = 121;
        let rendered = render_one(psf, size, 100.0);
        let mut expected = Buffer2::new_filled((size, size), 0.0f32);
        SyntheticStar::new(Vec2::splat(size as f32 / 2.0), amplitude, profile)
            .add_to(&mut expected);
        for (idx, (&got, &want)) in rendered.iter().zip(expected.iter()).enumerate() {
            assert!(
                (got - want).abs() <= 1e-6 * amplitude,
                "{psf:?} at {idx}: {got} vs {want}"
            );
        }
    }
}
