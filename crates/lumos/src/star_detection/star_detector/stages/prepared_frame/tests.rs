use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RowOrder, SourceProvenance,
};
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::internals::cfa::{XTRANS_PATTERN, make_cfa};
use crate::internals::images::mono_image;
use crate::internals::synthetic::star_profiles::{StarProfile, SyntheticStar};
use crate::math::fwhm;
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
use crate::star_detection::centroid::clipped_centre::ClippedCentre;
use crate::star_detection::star_detector::stages::detect::DetectionInput;
use crate::star_detection::star_detector::stages::prepared_frame::*;
use common::Rng;
use common::USize2;
use glam::{USizeVec2, Vec2};

fn prepare(image: &LinearImage, pool: &DetectionResources) -> Pooled<Buffer2<f32>> {
    let mut plane = pool.acquire_f32();
    combine_channels(image, &mut plane);
    plane
}

/// A 16-pixel channel with median `center` and MAD exactly `mad` (8 pixels at each of
/// `center ∓ mad`).
fn channel_with_mad(center: f32, mad: f32) -> Vec<f32> {
    let mut v = vec![center - mad; 8];
    v.extend(vec![center + mad; 8]);
    v
}

#[test]
fn prepare_uniform() {
    let dim = PlanarDesc::new((64, 64), ChannelLayout::Mono);
    let data = vec![0.5f32; 64 * 64];
    let image = LinearImage::from_interleaved(dim, data);

    let pool = DetectionResources::new(USize2::new(64, 64));
    let result = prepare(&image, &pool);

    assert_eq!(result.width(), 64);
    assert_eq!(result.height(), 64);
    for &v in result.pixels() {
        assert!((v - 0.5).abs() < 1e-6);
    }
}

#[test]
fn prepare_with_star() {
    let width = 64;
    let height = 64;
    let mut data = vec![0.1f32; width * height];
    data[32 * width + 32] = 0.9;

    let dim = PlanarDesc::new((width, height), ChannelLayout::Mono);
    let image = LinearImage::from_interleaved(dim, data);

    let pool = DetectionResources::new(USize2::new(width, height));
    let result = prepare(&image, &pool);

    // A mono plane passes through unchanged.
    assert!((result[(32, 32)] - 0.9).abs() < 1e-6);
}

/// The measurement plane is never filtered; the detection plane takes the 3×3 median only when
/// the frame was interpolated. An isolated spike of 7/8 on a sky of 1/8 is what the median erases
/// (8 of its 9 neighbours sit at the sky): the sky comes out exactly, the spike's residual is 3/4
/// on the measurement plane, and on the detection plane 0 after the median, 3/4 without it.
#[test]
fn the_median_filter_follows_interpolation() {
    #[derive(Debug)]
    struct Case {
        demosaic: Option<DemosaicProvenance>,
        detected: f32,
    }

    let size = USize2::new(8, 8);
    let mut data = vec![0.125f32; size.pixel_count()];
    data[4 * size.width + 4] = 0.875;

    let cases = [
        // Interpolated: the artifacts the filter exists for are present.
        Case {
            demosaic: Some(DemosaicProvenance::LumosRcd),
            detected: 0.0,
        },
        // libraw's own processing interpolates too.
        Case {
            demosaic: Some(DemosaicProvenance::LibRaw),
            detected: 0.0,
        },
        // A monochrome sensor's plane is measured, not interpolated.
        Case {
            demosaic: Some(DemosaicProvenance::None),
            detected: 0.75,
        },
        // No provenance at all: nothing claims an interpolation, so nothing is suppressed.
        Case {
            demosaic: None,
            detected: 0.75,
        },
    ];

    let config = StarDetectionConfig::default();
    for case in cases {
        let mut image =
            LinearImage::from_interleaved(PlanarDesc::new(size, ChannelLayout::Mono), data.clone());
        image
            .metadata
            .derived
            .set_provenance(case.demosaic.map(|demosaic| ImageProvenance {
                source: SourceProvenance::CameraRaw,
                color: ColorProvenance::SensorRgb,
                clipped: true,
                demosaic,
                row_order: Some(RowOrder::TopDown),
            }));

        let mut pool = DetectionResources::new(size);
        let frame = PreparedFrame::new(&image, &config, &mut pool);
        assert_eq!(frame.measure[(4, 4)], 0.75, "{case:?}");
        assert_eq!(frame.measure[(0, 0)], 0.0, "{case:?}");
        let plane = frame.detection_plane(None, &config, &mut pool);
        assert_eq!(plane.values[(4, 4)], case.detected, "{case:?}");
        assert_eq!(plane.values[(0, 0)], 0.0, "{case:?}");
    }
}

/// Weights are `f/σ²` normalized: of channels measured at every pixel, `f` = 1, equal σ give a
/// third each; σ 1/64, 1/64 and 1/16 give relative weights 1, 1 and 1/16, so 16/33, 16/33 and 1/33.
/// A tiny σ does not overflow, since only the ratios enter. A channel of no noise (`None`) weighs
/// nothing: red alone of σ 0.25 beside two of one value takes it all; three such channels share
/// alike. Of a Bayer mosaic, whose colors hold a quarter, a half and a quarter of the photosites,
/// equal σ weigh by those, and σ 0.02, 0.01 and 0.02 as ¼·¼, ½ and ¼·¼: 0.1, 0.8 and 0.1; where
/// nothing tells the channels apart they split by the shares too.
#[test]
fn detection_weights_are_inverse_variances() {
    let whole = [1.0; 3];
    let all = |sigmas: [f32; 3]| inverse_variance_weights(sigmas.map(Some), whole);
    assert_eq!(all([0.25; 3]), [1.0 / 3.0; 3]);
    assert_eq!(
        all([1.0 / 64.0, 1.0 / 64.0, 1.0 / 16.0]),
        [16.0 / 33.0, 16.0 / 33.0, 1.0 / 33.0]
    );
    assert_eq!(all([1e-30, 1e-30, 4e-30]), all([1.0, 1.0, 4.0]));
    assert_eq!(
        inverse_variance_weights([Some(0.25), None, None], whole),
        [1.0, 0.0, 0.0]
    );
    assert_eq!(
        inverse_variance_weights([Some(1.0 / 64.0), Some(1.0 / 16.0), None], whole),
        [16.0 / 17.0, 1.0 / 17.0, 0.0]
    );
    assert_eq!(inverse_variance_weights([None; 3], whole), [1.0 / 3.0; 3]);

    let bayer = [0.25, 0.5, 0.25];
    for flat in [[Some(0.01); 3], [None; 3]] {
        assert_eq!(inverse_variance_weights(flat, bayer), bayer);
    }
    let quiet_green = inverse_variance_weights([Some(0.02), Some(0.01), Some(0.02)], bayer);
    for (weight, expected) in quiet_green.into_iter().zip([0.1, 0.8, 0.1]) {
        assert!((weight - expected).abs() <= f32::EPSILON, "{quiet_green:?}");
    }
}

/// A demosaiced frame's channel noise is its mosaic's, floored at the quantization σ, and a color
/// of no measured noise is dead: σ 0.25, 0.5 and 0.0625 with a step of 0.125 read 0.25, 0.5 and
/// 0.125; a color of σ 0 reads none.
#[test]
fn a_demosaiced_frames_channel_noise_is_its_mosaics() {
    let mut image =
        LinearImage::from_interleaved(PlanarDesc::new((4, 4), ChannelLayout::Rgb), vec![0.5; 48]);
    let stated = |sigma: [f32; 3]| MosaicNoise {
        bg: sigma.map(BgSplit::of_sigma),
        sky: [0.5; 3],
        quantization_sigma: Some(0.125),
        photosite_shares: [0.25, 0.5, 0.25],
    };
    image
        .metadata
        .derived
        .set_mosaic_noise(Some(stated([0.25, 0.5, 0.0625])));
    assert_eq!(channel_noise(&image), [Some(0.25), Some(0.5), Some(0.125)]);
    image
        .metadata
        .derived
        .set_mosaic_noise(Some(stated([0.25, 0.0, 0.5])));
    assert_eq!(channel_noise(&image), [Some(0.25), None, Some(0.5)]);
}

/// A channel of one value but for one pixel measures no noise and weighs nothing: blue 0 with a
/// pixel of 1, beside red and green of one sky and the same noise, which take a half each. Its
/// noise of 0 would weigh it above both, and leave the plane that pixel alone. With green dead too,
/// of one value, red takes the whole weight.
#[test]
fn a_channel_of_no_noise_weighs_nothing() {
    let size = 256;
    let mut rng = Rng::seeded(7);
    let sky: Vec<f32> = (0..size * size)
        .map(|_| 0.1 + 0.01 * rng.standard_normal() as f32)
        .collect();
    let mut blue = vec![0.0; size * size];
    blue[size * size / 2] = 1.0;
    let dead = vec![0.0; size * size];
    for (green, weights) in [(sky.clone(), [0.5, 0.5, 0.0]), (dead, [1.0, 0.0, 0.0])] {
        let image = LinearImage::from_planar_channels(
            PlanarDesc::new((size, size), ChannelLayout::Rgb),
            vec![sky.clone(), green, blue.clone()],
        );
        let noise = channel_noise(&image);
        assert_eq!(noise[2], None);
        assert_eq!(inverse_variance_weights(noise, [1.0; 3]), weights);
    }
}

/// The weights read the white noise, not the spread: a red channel carrying a strong gradient on
/// top of the same noise as green and blue keeps its weight. Noise σ 0.01 in every channel of a
/// 256 × 256 frame; red adds a ramp across the frame, whose MAD alone is 0.25. The MAD would put
/// red's weight near 0; the estimates differ by their own error, a few percent, so each weight is
/// within 0.03 of a third.
#[test]
fn detection_weights_ignore_signal() {
    let size = 256;
    let mut rng = Rng::seeded(7);
    let mut channel = |ramp: bool| -> Vec<f32> {
        (0..size * size)
            .map(|idx| {
                let gradient = if ramp {
                    (idx % size) as f32 / size as f32
                } else {
                    0.0
                };
                0.5 + gradient + 0.01 * rng.standard_normal() as f32
            })
            .collect()
    };
    let image = LinearImage::from_planar_channels(
        PlanarDesc::new((size, size), ChannelLayout::Rgb),
        vec![channel(true), channel(false), channel(false)],
    );
    let weights = inverse_variance_weights(channel_noise(&image), [1.0; 3]);
    for weight in weights {
        assert!((weight - 1.0 / 3.0).abs() < 0.03, "{weights:?}");
    }
}

#[test]
fn prepare_rgb_equal_noise_is_mean() {
    // Distinct per-channel levels; a 4 × 4 frame is too small for the noise estimate, which reads
    // none in any channel, so the weights are equal and the detection plane is the plain mean.
    let desc = PlanarDesc::new((4, 4), ChannelLayout::Rgb);
    let r = channel_with_mad(0.30, 0.02);
    let g = channel_with_mad(0.50, 0.02);
    let b = channel_with_mad(0.70, 0.02);
    let image = LinearImage::from_planar_channels(desc, vec![r.clone(), g.clone(), b.clone()]);

    let pool = DetectionResources::new(USize2::new(4, 4));
    let out = prepare(&image, &pool);

    for (i, &out_v) in out.pixels().iter().enumerate() {
        let expected = (r[i] + g[i] + b[i]) / 3.0;
        assert!(
            (out_v - expected).abs() < 1e-4,
            "pixel {i}: expected mean {expected}, got {out_v}"
        );
    }
}

#[test]
fn prepare_rgb_red_star_survives() {
    // A star bright only in R must stay prominent: with equal weights its peak lands at 1/3 of its
    // R amplitude, far above Rec.709's 0.21× crush of red.
    let desc = PlanarDesc::new((4, 4), ChannelLayout::Rgb);
    let mut r = channel_with_mad(0.10, 0.01);
    r[5] = 0.90; // bright red star, off the symmetric background
    let g = channel_with_mad(0.10, 0.01);
    let b = channel_with_mad(0.10, 0.01);
    let image = LinearImage::from_planar_channels(desc, vec![r, g, b]);

    let pool = DetectionResources::new(USize2::new(4, 4));
    let out = prepare(&image, &pool);

    // A 4 × 4 frame is too small for the noise estimate, which reads none in any channel, so the
    // weights are equal and the star pixel is the mean (0.90 + 0.09 + 0.09)/3 = 0.36, to the
    // rounding of three products and two sums (4ε).
    assert!(
        (out[5] - 0.36).abs() <= 4.0 * f32::EPSILON * 0.36,
        "red star pixel {}",
        out[5]
    );
}

/// Without decoder flags the test runs per channel at 0.95 of the ceiling: a star clipped in
/// green alone, (0.6, 1.0, 0.6), is saturated though its channels average 0.73; (0.9, 0.9, 0.9) is
/// not. With decoder flags only the flags count: a calibrated pixel a flat lifted to 0.99 is not
/// saturated, and a flagged one at 0.5 is.
#[test]
fn saturation_is_marked_per_channel_or_from_the_decoders_flags() {
    use crate::internals::images::rgb_image;

    let size = USize2::new(2, 1);
    let image = rgb_image(size, [vec![0.6, 0.9], vec![1.0, 0.9], vec![0.6, 0.9]]);
    let resources = DetectionResources::new(size);
    let mut mask = BitBuffer2::new_default(size);
    mark_saturated(&image, &mut mask, &resources);
    assert_eq!([mask.get(0), mask.get(1)], [true, false]);

    let mut flagged = rgb_image(size, [vec![0.99, 0.5], vec![0.99, 0.5], vec![0.99, 0.5]]);
    flagged.metadata.derived.set_saturation_flagged(true);
    flagged.set_flags(PixelFlags::from_fn(size, |idx| {
        if idx == 1 {
            QualityFlags::SATURATED
        } else {
            QualityFlags::default()
        }
    }));
    mark_saturated(&flagged, &mut mask, &resources);
    assert_eq!([mask.get(0), mask.get(1)], [false, true]);
}

/// `pixels` as a frame of `mosaic`, with the photosites at or past `clip` flagged and clipped there,
/// interpolated.
fn demosaiced(size: USize2, mut pixels: Vec<f32>, mosaic: Mosaic, clip: f32) -> LinearImage {
    let flags = PixelFlags::from_fn(size, |idx| {
        if pixels[idx] >= clip {
            QualityFlags::SATURATED
        } else {
            QualityFlags::default()
        }
    });
    for pixel in &mut pixels {
        *pixel = pixel.min(clip);
    }
    let mut cfa = make_cfa(size, pixels, CfaType::Mosaic(mosaic));
    cfa.set_flags(flags);
    let derived = &mut cfa.metadata.derived;
    derived.set_saturation_flagged(true);
    derived.set_provenance(Some(ImageProvenance {
        source: SourceProvenance::CameraRaw,
        color: ColorProvenance::SensorCfa,
        clipped: true,
        demosaic: DemosaicProvenance::None,
        row_order: Some(RowOrder::TopDown),
    }));
    cfa.demosaic_measured(MarkesteijnPasses::One)
}

/// A clipped star is centred on the photosites that clipped, not on the wings the demosaic's flags
/// spread over nor on a neighbour those reach: over 5 × 5 phases of a pixel its centre errs by at
/// most [`ClippedCentre::SIGMA`] an axis, rms, alone and beside a star of 0.3 of the clip 9 px off.
/// Over the flags as the demosaic spread them it errs by 0.15 to 0.51.
#[test]
fn a_clipped_star_of_a_mosaic_is_centred_on_what_clipped() {
    const CLIP: f32 = 0.9;
    let size = USize2::new(96, 96);
    let config = StarDetectionConfig::default();
    let mut resources = DetectionResources::new(size);
    let mut rms = |mosaic: Mosaic, fwhm: f32, clipped_out_to: f64, companion: bool| {
        let profile = StarProfile::gaussian(fwhm::to_sigma(fwhm));
        let amplitude = (f64::from(CLIP) / profile.shape_at(clipped_out_to, 0.0)) as f32;
        let mut error_sq = 0.0;
        for phase in 0..25u8 {
            let truth =
                Vec2::splat(48.0) + Vec2::new(f32::from(phase % 5), f32::from(phase / 5)) * 0.2;
            let mut plane = SyntheticStar::new(truth, amplitude, profile).stamp(size, 0.02);
            if companion {
                SyntheticStar::new(truth + Vec2::new(9.0, 0.0), 0.3 * CLIP, profile)
                    .add_to(&mut plane);
            }
            let mut rng = Rng::seeded(u64::from(phase));
            let pixels = plane
                .pixels()
                .iter()
                .map(|light| light + 0.0005 * rng.standard_normal() as f32)
                .collect();
            let image = demosaiced(size, pixels, mosaic, CLIP);
            let frame = PreparedFrame::new(&image, &config, &mut resources);
            let mut stars = Vec::new();
            frame.measure_stars(
                MeasureRequest {
                    regions: &[Region {
                        peak: truth.round().as_usizevec2(),
                        area: 50,
                    }],
                    config: &config.measurement,
                    min_snr: 0.0,
                    expected_fwhm: Some(fwhm),
                },
                &mut Vec::new(),
                &mut stars,
            );
            assert!(stars[0].saturated);
            error_sq += (stars[0].pos - truth.as_dvec2()).length_squared() / 2.0;
        }
        (error_sq / 25.0).sqrt()
    };
    for mosaic in [
        Mosaic::Bayer(BayerPattern::Rggb),
        Mosaic::XTrans(XTRANS_PATTERN),
    ] {
        for (fwhm, clipped_out_to) in [(3.0, 3.0), (4.0, 2.0)] {
            for companion in [false, true] {
                let rms = rms(mosaic, fwhm, clipped_out_to, companion);
                assert!(
                    rms <= ClippedCentre::SIGMA,
                    "{mosaic:?}, FWHM {fwhm}, companion {companion}: {rms}"
                );
            }
        }
    }
}

/// A demosaiced frame of pure noise as the demosaic correlates it: white noise of σ 0.01 on a sky
/// of 0.1.
fn demosaiced_noise(size: USize2, seed: u64) -> LinearImage {
    let mut rng = Rng::seeded(seed);
    let pixels = (0..size.pixel_count())
        .map(|_| 0.1 + 0.01 * rng.standard_normal() as f32)
        .collect();
    demosaiced(
        size,
        pixels,
        Mosaic::Bayer(BayerPattern::Rggb),
        f32::INFINITY,
    )
}

/// On a demosaiced frame of pure noise, the detection plane at FWHM 4 passes about the fraction of
/// sky its threshold states, because its noise is measured on it: above 2σ the Gaussian tail is
/// 0.02275. Filtered pixels are correlated over some 36 px at FWHM 4, so a 64-px tile holds about
/// 110 independent samples and its σ carries an 11% relative error. A threshold against a σ that
/// errs both ways passes more than it states, by ½·k³·φ(k)·var = 11% at k = 2; the 768 × 768
/// frame's 16 000 independent samples add a standard deviation of 5%. The bound is 25%, the bias
/// and 3 of those. Against the measurement plane's σ, which the filter's white-noise normalization
/// would carry over, the plane reads 1.6 times quieter than it is, and 2σ passes 4 times the
/// stated sky (0.089).
#[test]
fn the_detection_threshold_passes_the_sky_it_states() {
    let size = USize2::new(768, 768);
    let image = demosaiced_noise(size, 11);
    let config = StarDetectionConfig::default();
    let mut pool = DetectionResources::new(size);
    let frame = PreparedFrame::new(&image, &config, &mut pool);
    let plane = frame.detection_plane(Some(4.0), &config, &mut pool);
    let above = |k: f32, noise: &Buffer2<f32>| {
        let count = plane
            .values
            .pixels()
            .iter()
            .zip(noise.pixels())
            .filter(|&(&value, &sigma)| value > k * sigma)
            .count();
        count as f64 / size.pixel_count() as f64
    };
    let two = above(2.0, &plane.noise.noise.plane());
    assert!((two / 0.02275 - 1.0).abs() <= 0.25, "{two}");
    let white = above(2.0, &frame.sky.noise.plane());
    assert!(white > 3.0 * 0.02275, "{white}");
}

/// A 64 × 64 corner with no data, filled with the sky's 0.1, on white noise of σ 0.01: its tile is
/// masked out of the mesh and filled from its neighbours, so the sky's σ there is the frame's,
/// within 10% (five times what a 4096-sample MAD errs by), and not the fill's 0, which would sink
/// the threshold onto the fill. No pixel of the corner joins a candidate: of the 12 288 others a
/// 4σ threshold passes about 0.4, and the bound of 10 lies far below the thousands a collapsed
/// threshold passes.
#[test]
fn pixels_with_no_data_stay_out_of_the_sky_and_the_threshold() {
    use crate::star_detection::star_detector::stages::detect::Candidates;

    let size = USize2::new(128, 128);
    let missing = |idx: usize| idx % size.width < 64 && idx / size.width < 64;
    let mut rng = Rng::seeded(5);
    let pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let noise = 0.01 * rng.standard_normal() as f32;
            if missing(idx) { 0.1 } else { 0.1 + noise }
        })
        .collect();
    let mut image = mono_image(size, pixels);
    image.set_flags(PixelFlags::from_fn(size, |idx| {
        if missing(idx) {
            QualityFlags::NO_DATA
        } else {
            QualityFlags::default()
        }
    }));
    let config = StarDetectionConfig::default();
    let mut pool = DetectionResources::new(size);
    let frame = PreparedFrame::new(&image, &config, &mut pool);
    let sigma = frame.sky.noise.reader().at(USizeVec2::new(32, 32));
    assert!((sigma / 0.01 - 1.0).abs() <= 0.1, "{sigma}");
    let median = frame.sky.median;
    assert!((median / 0.01 - 1.0).abs() <= 0.1, "{median}");
    let plane = frame.detection_plane(Some(4.0), &config, &mut pool);
    let detected = Candidates::detect(
        DetectionInput {
            plane: &plane,
            no_data: frame.no_data.as_deref(),
        },
        &config.extraction,
        &mut pool,
    );
    assert!(detected.pixels_above_threshold <= 10, "{detected:?}");
}

/// What the mix of three channels makes of the noise.
///
/// The gain: a unit of the mean of three channels, each of 98302.5 e⁻ a unit measured at every
/// pixel, holds 3 times that, `1/Σw²` = 3. Of a Bayer mosaic's, whose colors hold a quarter, a half
/// and a quarter of the photosites and weigh by those, it holds `1/Σ(w²/f)` = 1/(¼ + ½ + ¼) = 1 of
/// it.
///
/// The correlation: with every color's σ 0.01, the sum over many pixels scatters as if each had
/// `√(Σ w²σ²/f)` = 0.01, so 1.25 times a plane that reads 0.008, 1 times one that reads more, and 1
/// where no demosaic ran. σ 0.02, 0.01 and 0.02 weigh 0.1, 0.8 and 0.1: the gain is
/// 1/(0.04 + 1.28 + 0.04) = 1/1.36, and `0.04·4e-4 + 1.28·1e-4 + 0.04·4e-4` = 1.6e-4, whose root is
/// 0.0126491.
#[test]
fn the_mix_scales_the_gain_and_the_correlation() {
    let mix = |sigmas: [f32; 3], shares: [f32; 3]| ChannelMix {
        weights: inverse_variance_weights(sigmas.map(Some), shares),
        sigmas: sigmas.map(Some),
        shares,
    };
    let bayer = [0.25, 0.5, 0.25];
    let equal = [0.01f32; 3];
    let electrons = 98_302.5;
    for (mix, plane_sigma, gain, correlation) in [
        (mix(equal, [1.0; 3]), 0.004, 3.0, 1.0),
        (mix(equal, bayer), 0.008, 1.0, 1.25),
        (mix(equal, bayer), 0.011, 1.0, 1.0),
        (mix(equal, bayer), 0.0, 1.0, 1.0),
        (
            mix([0.02, 0.01, 0.02], bayer),
            0.01,
            1.0 / 1.36,
            1.6f64.sqrt(),
        ),
    ] {
        let scale = mix.noise_scale(Some(electrons), plane_sigma);
        let got = scale.electrons_per_unit.unwrap() / electrons;
        assert!((got / gain - 1.0).abs() < 1e-6, "{mix:?}: {got}");
        assert!(
            (scale.correlation - correlation).abs() < 1e-6,
            "{mix:?} at {plane_sigma}: {}",
            scale.correlation
        );
        assert_eq!(mix.noise_scale(None, plane_sigma).electrons_per_unit, None);
    }
}

/// A star's photons are counted by the gain the config sets, else by the frame's own, 1.5 e⁻/ADU
/// over 65535 ADU a unit = 98302.5, else not at all.
#[test]
fn the_gain_is_the_configs_or_the_frames() {
    use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};

    let size = USize2::new(64, 64);
    let mut image = mono_image(size, vec![0.5; size.pixel_count()]);
    let mut config = StarDetectionConfig::default();
    let gain = |image: &LinearImage, config: &StarDetectionConfig| {
        let mut pool = DetectionResources::new(size);
        PreparedFrame::new(image, config, &mut pool).noise_scale
    };
    assert_eq!(gain(&image, &config).electrons_per_unit, None);
    image.metadata.header.egain = Some(1.5);
    image.metadata.derived.set_domain(Some(SampleDomain {
        scale: 65_535.0,
        origin: ScaleOrigin::Declared,
        pedestal: Pedestal::Removed,
        unit: None,
    }));
    assert_eq!(gain(&image, &config).electrons_per_unit, Some(98_302.5));
    config.measurement.electrons_per_unit = Some(1000.0);
    let stated = gain(&image, &config);
    assert_eq!(stated.electrons_per_unit, Some(1000.0));
    assert_eq!(stated.correlation, 1.0);
}

/// On a demosaiced frame a star's σ of position and of flux match their scatter: a grid of 324
/// Gaussians of FWHM 4 and amplitude 0.3 on an RGGB mosaic interpolated by RCD, at one sub-pixel
/// phase, over the sky's noise σ 0.01, alone and with the stars' photons at 1000 e⁻ a unit. Two
/// seeds draw them anew: 648 positions, whose variance over both axes is known to
/// `√(2/1296)` = 3.9%, and as many fluxes, to 5.6%. The bounds are 3 of those. The mosaic states its
/// noise, which stars this dense would raise the measure of by 8%.
#[test]
fn a_demosaiced_stars_sigmas_match_their_scatter() {
    use glam::DVec2;

    use crate::internals::synthetic::star_profiles::{StarProfile, SyntheticStar};
    use crate::math::fwhm;
    use crate::star_detection::deblend::region::Region;

    const SIDE: usize = 18;
    const PITCH: usize = 32;
    let size = USize2::new(SIDE * PITCH, SIDE * PITCH);
    let centres: Vec<DVec2> = (0..SIDE * SIDE)
        .map(|idx| {
            let cell = USizeVec2::new(idx % SIDE, idx / SIDE) * PITCH;
            cell.as_dvec2() + DVec2::new(16.3, 15.6)
        })
        .collect();
    let mut clean = Buffer2::new_filled(size, 0.0f32);
    for centre in &centres {
        let profile = StarProfile::gaussian(fwhm::to_sigma(4.0));
        SyntheticStar::new(centre.as_vec2(), 0.3, profile).add_to(&mut clean);
    }
    let regions: Vec<Region> = centres
        .iter()
        .map(|centre| Region {
            peak: centre.round().as_usizevec2(),
            area: 20,
        })
        .collect();
    for electrons in [None, Some(1000.0f32)] {
        let mut config = StarDetectionConfig::default();
        config.measurement.electrons_per_unit = electrons;
        let (mut offsets, mut fluxes) = (Vec::new(), Vec::new());
        let (mut pos_variance, mut flux_variance) = (0.0, 0.0);
        for seed in 0..2 {
            let mut rng = Rng::seeded(seed);
            let pixels = clean
                .pixels()
                .iter()
                .map(|&signal| {
                    let photons = electrons.map_or(0.0, |electrons| signal / electrons);
                    0.1 + signal + (1e-4 + photons).sqrt() * rng.standard_normal() as f32
                })
                .collect();
            let mosaic = Mosaic::Bayer(BayerPattern::Rggb);
            let mut image = demosaiced(size, pixels, mosaic, f32::INFINITY);
            image.metadata.derived.set_mosaic_noise(Some(MosaicNoise {
                bg: [BgSplit::of_sigma(0.01); 3],
                sky: [0.1; 3],
                quantization_sigma: None,
                photosite_shares: [0.25, 0.5, 0.25],
            }));
            let mut pool = DetectionResources::new(size);
            let frame = PreparedFrame::new(&image, &config, &mut pool);
            let (mut measured, mut stars) = (Vec::new(), Vec::new());
            frame.measure_stars(
                MeasureRequest {
                    regions: &regions,
                    config: &config.measurement,
                    min_snr: 10.0,
                    expected_fwhm: Some(4.0),
                },
                &mut measured,
                &mut stars,
            );
            assert_eq!(stars.len(), centres.len());
            for (star, centre) in stars.iter().zip(&centres) {
                offsets.push(star.pos - centre);
                fluxes.push(f64::from(star.flux));
                pos_variance += star.pos_sigma * star.pos_sigma;
                flux_variance += f64::from(star.flux / star.snr).libm_powi(2);
            }
        }
        let count = fluxes.len() as f64;
        let mean_offset = offsets.iter().sum::<DVec2>() / count;
        let mean_flux = fluxes.iter().sum::<f64>() / count;
        let pos_scatter: f64 = offsets
            .iter()
            .map(|offset| (*offset - mean_offset).length_squared() / 2.0)
            .sum();
        let flux_scatter: f64 = fluxes
            .iter()
            .map(|flux| (flux - mean_flux).libm_powi(2))
            .sum();
        for (what, ratio, bound) in [
            ("position", pos_variance / pos_scatter, 0.118),
            ("flux", flux_variance / flux_scatter, 0.167),
        ] {
            assert!(
                (ratio - 1.0).abs() <= bound,
                "{what}, {electrons:?}: reported/scatter {ratio}"
            );
        }
    }
}

/// A star under the filter's least SNR is not fitted, and every star at or above it is the same
/// whatever that is: a field of Gaussians from under 10σ to 60σ, measured by the Gaussian fit with
/// a least SNR of 0 and of 20.
#[test]
fn only_stars_the_filter_may_keep_are_fitted() {
    use glam::DVec2;

    use crate::internals::synthetic::star_profiles::{StarProfile, SyntheticStar};
    use crate::math::fwhm;
    use crate::star_detection::deblend::region::Region;
    use crate::star_detection::star_detection_config::measurement_config::CentroidMethod;

    let size = USize2::new(384, 384);
    let mut rng = Rng::seeded(9);
    let mut pixels = Buffer2::from_fn(size, |_| 0.1 + 0.01 * rng.standard_normal() as f32);
    let mut regions = Vec::new();
    for idx in 0..100u8 {
        let centre = DVec2::new(
            20.3 + 36.0 * f64::from(idx % 10),
            20.6 + 36.0 * f64::from(idx / 10),
        );
        let profile = StarProfile::gaussian(fwhm::to_sigma(4.0));
        SyntheticStar::new(centre.as_vec2(), 0.04 + 0.002 * f32::from(idx), profile)
            .add_to(&mut pixels);
        regions.push(Region {
            peak: centre.round().as_usizevec2(),
            area: 20,
        });
    }
    let image = mono_image(size, pixels.into_vec());
    let mut config = StarDetectionConfig::default();
    config.measurement.centroid_method = CentroidMethod::GaussianFit;
    let mut pool = DetectionResources::new(size);
    let frame = PreparedFrame::new(&image, &config, &mut pool);
    let measure = |min_snr| {
        let (mut measured, mut stars) = (Vec::new(), Vec::new());
        frame.measure_stars(
            MeasureRequest {
                regions: &regions,
                config: &config.measurement,
                min_snr,
                expected_fwhm: Some(4.0),
            },
            &mut measured,
            &mut stars,
        );
        stars
    };
    let (fitted, gated) = (measure(0.0), measure(20.0));
    assert_eq!(fitted.len(), regions.len());
    assert_eq!(gated.len(), regions.len());
    let (mut unfitted, mut kept) = (0, 0);
    for (fitted, gated) in fitted.iter().zip(&gated) {
        assert_eq!(fitted.snr >= 20.0, gated.snr >= 20.0);
        if gated.snr >= 20.0 {
            assert_eq!((fitted.pos, fitted.fwhm), (gated.pos, gated.fwhm));
            kept += 1;
        } else {
            unfitted += usize::from(fitted.pos_sigma != gated.pos_sigma);
        }
    }
    assert!(kept > 20, "{kept}");
    assert!(unfitted > 20, "{unfitted}");
}

/// The σ of a frame's quantization floors the noise of its unfiltered planes: integers under a
/// noise of half a step have a MAD of 0, which would leave the threshold on the sky. A matched
/// filter averages the steps, so its plane reads its own noise, the same with the σ stated or not.
#[test]
fn a_frames_quantization_floors_its_unfiltered_noise() {
    let size = USize2::new(128, 128);
    let mut rng = Rng::seeded(17);
    let steps: Vec<f32> = (0..size.pixel_count())
        .map(|_| (100.0 + 0.5 * rng.standard_normal() as f32).round())
        .collect();
    let config = StarDetectionConfig::default();
    let medians = |quantization_sigma: Option<f32>| {
        let mut image = mono_image(size, steps.clone());
        image
            .metadata
            .derived
            .set_quantization_sigma(quantization_sigma);
        let mut pool = DetectionResources::new(size);
        let frame = PreparedFrame::new(&image, &config, &mut pool);
        let mut plane = |fwhm| frame.detection_plane(fwhm, &config, &mut pool).noise.median;
        [frame.sky.median, plane(None), plane(Some(3.0))]
    };
    let floor = QUANTIZATION_SIGMA_PER_STEP;
    let [measured, unfiltered, filtered] = medians(None);
    assert_eq!([measured, unfiltered], [0.0; 2]);
    assert!(filtered > 0.0);
    assert_eq!(medians(Some(floor)), [floor, floor, filtered]);
}
