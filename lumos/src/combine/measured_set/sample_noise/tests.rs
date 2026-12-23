use std::sync::Arc;

use common::Buffer2;
use glam::{DVec2, USizeVec2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::MeasuredSet;
use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::normalized_stats::NormalizedStats;
use crate::combine::measured_set::sample_noise::SampleNoise;
use crate::combine::normalization::Normalization;
use crate::combine::reducer::pixel_samples::NoiseCols;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::pass::SampleBand;
use crate::combine::rejection::rejection_scale::RejectionScale;
use crate::combine::rejection::sigma_bounds::SigmaBounds;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::internals::{stack_frame, with_noise};
use crate::frame::frame_norm::{FrameNorm, GainSource, SlotNorm};
use crate::frame::frame_quality::FrameQuality;
use crate::frame::frame_stats::FrameStats;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flat_gain::FlatGain;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::quality_map::QualityMap;
use crate::internals::assertions::assert_close;
use crate::internals::test_rng::TestRng;
use crate::noise::ccd_noise::CcdNoise;
use crate::registration::resample::warp_config::{InterpolationMethod, WarpConfig};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::stack_product::quality_planes::QualityPlanes;

fn stats(noise: &[f32], quantization_sigma: Option<f32>, electrons: Option<f32>) -> FrameStats {
    FrameStats {
        medians: [0.5].into_iter().collect(),
        bg: noise.iter().copied().map(BgSplit::of_sigma).collect(),
        sky: noise.iter().map(|_| 0.5).collect(),
        spread: None,
        quantization_sigma,
        electrons_per_unit: electrons,
    }
}

fn norms(gains: &[f32], offset: f32) -> FrameNorm {
    FrameNorm {
        slots: gains
            .iter()
            .map(|&gain| SlotNorm::constant(gain, offset))
            .collect(),
        source: GainSource::Pixels,
    }
}

/// The models follow the gain, the offset and the quantization floor, all dyadic so exact.
/// - RGB, frame 0 with gains 2, 1, 1/2 on σ 1/4, 1/2, 1: background 1/4 in every channel; the
///   sky 0.5 maps to 1, 0.5 and 0.25 (offset 0); 8 electrons per unit become 4, 8 and 16.
/// - Frame 1 without a gain: its quantization σ 1/2 raises the 1/4 to 1/2, and it is the first
///   that states none.
/// - An RGGB mosaic takes the color of the pixel, each with its color's norm: gains 2, 2, 1/2
///   and offset 1/8 put σ² 1/16, 1/4, 1 at 1/4, 1 and 1/4, and the sky 1/2 at 9/8, 9/8, 3/8.
#[test]
fn models_follow_the_normalization_and_the_quantization_floor() {
    let frames = [
        stats(&[0.25, 0.5, 1.0], None, Some(8.0)),
        stats(&[0.25, 0.5, 1.0], Some(0.5), None),
    ];
    let slots = Slots::new(None, 3);
    let noise = SampleNoise::new(NormalizedStats {
        stats: &frames,
        norms: Some(&[norms(&[2.0, 1.0, 0.5], 0.0), norms(&[1.0; 3], 0.0)]),
        slots,
    });
    for (slot, (sky, electrons)) in [(1.0, 4.0), (0.5, 8.0), (0.25, 16.0)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(slots.slot(slot, USizeVec2::new(0, 0)), slot);
        assert_eq!(
            noise.model(0, slot),
            CcdNoise {
                bg: BgSplit::unflattened(0.25),
                quantization_variance: 0.0,
                sky,
                electrons_per_unit: Some(electrons)
            }
        );
    }
    assert_eq!(noise.model(1, 0).at(1.0).bg, 0.25);
    assert_eq!(noise.model(1, 2).at(1.0).bg, 1.0);
    assert_eq!(noise.first_without_gain(), Some(1));

    let mosaic_slots = Slots::new(Some(Mosaic::Bayer(BayerPattern::Rggb)), 1);
    let mosaic = SampleNoise::new(NormalizedStats {
        stats: &[stats(&[0.25, 0.5, 1.0], None, Some(8.0))],
        norms: Some(&[norms(&[2.0, 2.0, 0.5], 0.125)]),
        slots: mosaic_slots,
    });
    for (x, y, color, variance, sky) in [
        (0, 0, 0, 0.25, 1.125),
        (1, 0, 1, 1.0, 1.125),
        (0, 1, 1, 1.0, 1.125),
        (1, 1, 2, 0.25, 0.375),
    ] {
        let slot = mosaic_slots.slot(0, USizeVec2::new(x, y));
        assert_eq!(slot, color, "({x}, {y})");
        assert_eq!(mosaic.model(0, slot).at(1.0).bg, variance, "({x}, {y})");
        assert_eq!(mosaic.model(0, slot).sky, sky, "({x}, {y})");
    }
    assert_eq!(mosaic.first_without_gain(), None);
}

/// A column's variance at `x`: background 0.25, sky 1, 1/4 per unit above it.
///
/// Each sample's band is in its own σ: at a centre of 1, at the sky, sample 0's σ is
/// √0.25 = 0.5 and sample 1's √0.75 ≈ 0.866, so a band of 2σ, a reach of 1 for the less noisy,
/// reaches 2 and ≈ 2.732. A value of 2.5 is outside sample 0's band and inside sample 1's, and
/// half a unit of tolerance brings it into the first.
#[test]
fn columns_evaluate_the_model_per_sample() {
    let cols = NoiseCols {
        bg: &[0.25, 0.75],
        sky: &[1.0, 1.0],
        per_unit: &[0.25, 0.0],
    };
    assert_eq!(cols.variance_at(0, 3.0), 0.75);
    assert_eq!(cols.variance_at(0, 0.0), 0.25);
    assert_eq!(cols.variance_at(1, 3.0), 0.75);
    let band = SampleBand {
        centre: 1.0,
        reach: SigmaBounds::symmetric(1.0),
        least_sigma: 0.5,
        tolerance_floor: 0.0,
    };
    let keeps =
        |band: SampleBand, idx: usize, value| band.keeps(cols.variance_at(idx, 1.0).sqrt(), value);
    assert!(keeps(band, 0, 2.0));
    assert!(!keeps(band, 0, 2.5));
    assert!(keeps(band, 1, 2.5));
    assert!(keeps(band, 1, -0.5));
    assert!(!keeps(band, 1, -0.75));
    let tolerant = SampleBand {
        tolerance_floor: 0.5,
        ..band
    };
    assert!(keeps(tolerant, 0, 2.5));
    assert!(!keeps(tolerant, 0, 2.5f32.next_up()));
}

/// Each sample's noise is its frame's model at the gain its flat multiplied it by. Two frames of 10
/// and 14, each its own sky and unit noise where no flat amplified it, were divided by a flat of
/// 0.5, gain 2. Half of their background is read noise, which the flat amplified twice, half sky,
/// amplified once: `1·2·(½·2 + ½)` = 3 each, so the inverse variance is 2²/(3 + 3) = 2/3, against 2
/// with no flat. All read noise gives 2²/(4 + 4) = 1/2, all sky 2²/(2 + 2) = 1. With 0.5
/// electrons per unit, the first frame's photons above its sky at the combined 12 add
/// `(12 − 10)·2/0.5` = 8, the flat's gain on the source term: 2²/(11 + 3) = 2/7.
#[test]
fn each_samples_noise_reads_the_gain_its_flat_applied() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let gain = Arc::new(FlatGain::of_divisor(
        &Buffer2::new((2, 1), vec![0.5; 2]),
        &CfaType::Mono,
        |_| false,
    ));
    let frame = |value: f32, read_share: f32, flat: bool, electrons: Option<f32>| {
        let mut image = LinearImage::from_interleaved(desc, vec![value; 2]);
        if flat {
            image.set_flat_gain(Some(FrameGain::Shared(Arc::clone(&gain))));
        }
        let mut frame = with_noise(image.into(), 1.0);
        frame.admitted.stats.bg[0].read_share = read_share;
        frame.admitted.stats.electrons_per_unit = electrons;
        frame
    };
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    for (read_share, flat, electrons, expected) in [
        (0.5, true, None, 2.0 / 3.0),
        (0.5, false, None, 2.0),
        (1.0, true, None, 0.5),
        (0.0, true, None, 1.0),
        (0.5, true, Some(0.5), 2.0 / 7.0),
    ] {
        let product = combine(
            vec![
                frame(10.0, read_share, flat, electrons),
                frame(14.0, read_share, flat, electrons),
            ],
            &config,
        )
        .unwrap();
        assert_eq!(
            product
                .inverse_variance
                .as_ref()
                .unwrap()
                .channel(0)
                .pixels(),
            &[expected; 2],
            "ρ {read_share}, flat {flat}, electrons {electrons:?}"
        );
    }
}

/// The inverse variance plane takes each frame's CCD model at the combined value. Frames of 10 and
/// 14, each its own sky, with unit background noise and 0.5 electrons per unit, combine to 12: the
/// first frame's model adds (12 − 10)/0.5 = 4 of photon noise above its sky, the second's adds none
/// below its own, so the inverse variance is 2²/(5 + 1) = 2/3. With the second frame's gain unknown
/// the figure is the same here, but the report says the plane lacks a source term.
#[test]
fn the_inverse_variance_plane_carries_the_source_term_above_the_sky() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let frame = |value: f32, electrons: Option<f32>| {
        let mut frame = with_noise(
            LinearImage::from_interleaved(desc, vec![value; 2]).into(),
            1.0,
        );
        frame.admitted.stats.electrons_per_unit = electrons;
        frame
    };
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    let known = combine(
        vec![frame(10.0, Some(0.5)), frame(14.0, Some(0.5))],
        &config,
    )
    .unwrap();
    assert_eq!(known.image.channel(0).pixels(), &[12.0; 2]);
    assert_eq!(
        known.inverse_variance.as_ref().unwrap().channel(0).pixels(),
        &[2.0 / 3.0; 2]
    );
    assert!(!known.report.combine.variance_bg_only);

    let unknown = combine(vec![frame(10.0, Some(0.5)), frame(14.0, None)], &config).unwrap();
    assert_eq!(
        unknown
            .inverse_variance
            .as_ref()
            .unwrap()
            .channel(0)
            .pixels(),
        &[2.0 / 3.0; 2]
    );
    assert!(unknown.report.combine.variance_bg_only);

    // CCD-model rejection holds each sample to its own model, whose photon term needs the gain:
    // a set is refused before the combine, naming frame 1, the first that states none, and with
    // every gain it combines.
    let ccd = StackConfig {
        combine: Combine::RejectedMean {
            rejection: Rejection::SigmaClip(SigmaClipConfig {
                scale: RejectionScale::CcdModel,
                ..SigmaClipConfig::DEFAULT
            }),
            small_n: None,
            trails: None,
        },
        ..config
    };
    let refused = combine(
        vec![frame(10.0, Some(0.5)), frame(14.0, None), frame(12.0, None)],
        &ccd,
    )
    .unwrap_err();
    assert!(
        matches!(refused, StackError::UnknownGain { idx: 1 }),
        "{refused:?}"
    );
    let known = combine(
        vec![
            frame(10.0, Some(0.5)),
            frame(14.0, Some(0.5)),
            frame(12.0, Some(0.5)),
        ],
        &ccd,
    )
    .unwrap();
    assert_eq!(known.image.channel(0).pixels(), &[12.0; 2]);
}

#[test]
fn confidence_scales_a_samples_noise_rather_than_its_weight() {
    // px0: A (q 1, val 10) + B (q .5, val 20) → 30/2 = 15: B's half confidence leaves its weight
    // alone and doubles its sample's variance, 1/q = 2, so the inverse variance is
    // 2²/(1²·1 + 1²·2) = 4/3. At px1 B has no support at all, which is what does exclude a frame:
    // A alone, inverse variance 1, coverage 1/2. Every sum is exact; each figure rounds once.
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let a = LinearImage::from_interleaved(desc, vec![10.0, 10.0]);
    let b = LinearImage::from_interleaved(desc, vec![20.0, 20.0]);
    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    let frames = vec![
        with_noise(
            stack_frame(
                a,
                FrameQuality::Planes {
                    coverage: Buffer2::new((2, 1), vec![1.0, 1.0]),
                    confidence: Buffer2::new((2, 1), vec![1.0, 1.0]),
                },
            ),
            1.0,
        ),
        with_noise(
            stack_frame(
                b,
                FrameQuality::Planes {
                    coverage: Buffer2::new((2, 1), vec![1.0, 0.0]),
                    confidence: Buffer2::new((2, 1), vec![0.5, 0.0]),
                },
            ),
            1.0,
        ),
    ];
    let product = combine(frames, &config).unwrap();
    assert_eq!(product.image.channel(0).pixels(), &[15.0, 10.0]);
    assert_eq!(
        product
            .coverage
            .as_ref()
            .unwrap()
            .to_plane(0, product.image.desc().size())
            .pixels(),
        &[1.0, 0.5]
    );
    assert_eq!(
        product.weight.as_ref().unwrap().map.channel(0).pixels(),
        &[2.0, 1.0]
    );
    assert_eq!(
        product
            .inverse_variance
            .as_ref()
            .unwrap()
            .channel(0)
            .pixels(),
        &[4.0 / 3.0, 1.0]
    );
}

/// A half-pixel bilinear warp averages four source pixels equally, so its confidence `1/Σw²` is 4,
/// and an identity warp's is 1. The two frames share one source and so one noise level `σ²` and one
/// weight `w`. The confidence divides each sample's variance and leaves the weights alone: the
/// product's weight is `2w`, and its inverse variance `(2w)²/(w²·σ² + w²·σ²/4) = 1/(0.3125·σ²)`.
#[test]
fn registered_confidence_divides_the_noise_and_leaves_the_weight() {
    let desc = PlanarDesc::new((64, 48), ChannelLayout::Mono);
    let mut rng = TestRng::new(0x1234_5678);
    let pixels = (0..desc.pixel_count())
        .map(|_| rng.next_f32() - 0.5)
        .collect();
    let source = LinearImage::from_interleaved(desc, pixels);
    let params = WarpConfig::with_method(InterpolationMethod::Bilinear);
    let frames = vec![
        StackFrame::registered(
            &source,
            params.warp(&source, &WarpTransform::from(Transform::identity())),
        ),
        StackFrame::registered(
            &source,
            params.warp(
                &source,
                &WarpTransform::from(Transform::translation(DVec2::splat(0.5))),
            ),
        ),
    ];
    let measured = MeasuredSet::from_frames(frames, Normalization::None);
    let weights = FrameWeights::inverse_variance(measured.normalized()).unwrap();
    let base_weights = [weights.weight(0, 0), weights.weight(1, 0)];
    assert_eq!(base_weights[0], base_weights[1]);

    let pixel = 12 * desc.width() + 12;
    let identity_confidence = measured.set.frames()[0]
        .quality
        .confidence(0)
        .unwrap()
        .chunk(pixel..pixel + 1)[0];
    let half_pixel_confidence = measured.set.frames()[1]
        .quality
        .confidence(0)
        .unwrap()
        .chunk(pixel..pixel + 1)[0];
    assert_eq!(identity_confidence, 1.0);
    assert_eq!(half_pixel_confidence, 4.0);
    let sigma_squared = measured
        .normalized()
        .stats
        .next()
        .unwrap()
        .ccd_noise(0)
        .at(1.0)
        .bg;

    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let product = Combiner::checked(config)
        .unwrap()
        .reduce(&measured)
        .expect("this set is never cancelled");
    assert_eq!(
        product.weight.as_ref().unwrap().map.channel(0)[pixel],
        2.0 * base_weights[0]
    );
    let expected = 1.0 / (0.3125 * sigma_squared);
    assert_close!(
        product.inverse_variance.as_ref().unwrap().channel(0)[pixel],
        expected,
        2.0 * f32::EPSILON * expected
    );
}

/// On frames whose noise is what their model says, the dispersion and the reciprocal of the inverse
/// variance estimate the same figure, `1 / Σwᵢ` for inverse-variance weights. Eight frames of a
/// flat 0.5 with Gaussian noise of σ from 0.01 to 0.03, weighted by `1/σ²`: each pixel's dispersion
/// is that figure times a χ² of 7 degrees of freedom over 7, so the mean of 4096 independent pixels
/// is within `√(2 / (7·4096))` = 0.84% of it at one σ, and 4.2% at five. A model that halves every
/// σ quarters the variance — so quadruples the inverse variance — and leaves the dispersion alone,
/// so the two then differ by 4.
#[test]
fn dispersion_agrees_with_the_variance_where_the_model_holds() {
    const SIDE: usize = 64;
    const SIGMAS: [f32; 8] = [0.01, 0.02, 0.01, 0.03, 0.015, 0.02, 0.025, 0.01];
    let desc = PlanarDesc::new((SIDE, SIDE), ChannelLayout::Mono);
    let mut rng = TestRng::new(17);
    let pixels: Vec<Vec<f32>> = SIGMAS
        .iter()
        .map(|&sigma| {
            (0..SIDE * SIDE)
                .map(|_| 0.5 + sigma * rng.next_gaussian_f32())
                .collect()
        })
        .collect();
    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        quality: QualityPlanes::ALL,
        ..StackConfig::light()
    };
    let inverse_variance: f64 = SIGMAS
        .iter()
        .map(|&sigma| 1.0 / f64::from(sigma * sigma))
        .sum();
    for (model_scale, expected_ratio) in [(1.0f32, 1.0f64), (0.5, 4.0)] {
        let frames: Vec<StackFrame> = pixels
            .iter()
            .zip(SIGMAS)
            .map(|(pixels, sigma)| {
                with_noise(
                    LinearImage::from_interleaved(desc, pixels.clone()).into(),
                    sigma * model_scale,
                )
            })
            .collect();
        let product = combine(frames, &config).unwrap();
        let mean = |plane: &QualityMap| {
            plane
                .channel(0)
                .pixels()
                .iter()
                .map(|&value| f64::from(value))
                .sum::<f64>()
                / (SIDE * SIDE) as f64
        };
        let dispersion = mean(product.dispersion.as_ref().unwrap());
        let model_inverse = mean(product.inverse_variance.as_ref().unwrap());
        assert_close!(dispersion * inverse_variance, 1.0, 0.042, "dispersion");
        assert_close!(
            dispersion * model_inverse,
            expected_ratio,
            0.042 * expected_ratio,
            "model σ × {model_scale}"
        );
    }
}
