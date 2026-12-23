use common::Buffer2;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::frame_read::slots::Slots;
use crate::combine::measured_set::MeasuredSet;
use crate::combine::measured_set::frame_weights::FrameWeights;
use crate::combine::measured_set::normalized_stats::NormalizedStats;
use crate::combine::normalization::Normalization;
use crate::combine::rejection::Rejection;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::internals::stack_frame;
use crate::frame::frame_norm::{FrameNorm, GainSource, SlotNorm};
use crate::frame::frame_quality::FrameQuality;
use crate::frame::frame_stats::FrameStats;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::internals::assertions::assert_close;
use crate::math::statistics;
use crate::stack_product::weight_plane::WeightKind;

fn stats(noise: &[f32]) -> FrameStats {
    FrameStats {
        medians: noise.iter().map(|_| 0.5).collect(),
        bg: noise.iter().copied().map(BgSplit::of_sigma).collect(),
        sky: noise.iter().map(|_| 0.5).collect(),
        quantization_sigma: None,
        electrons_per_unit: None,
    }
}

fn norm(gain: f32) -> FrameNorm {
    FrameNorm {
        slots: [SlotNorm::constant(gain, 0.0)].into_iter().collect(),
        source: GainSource::Pixels,
    }
}

/// Noise weights are inverse variances as combined, per slot and not normalized.
/// - Two frames of σ 1/64, the second normalized by gain 2: 4096 and 4096/4 = 1024, exact.
/// - An RGB frame with a bad blue channel, σ 1/64, 1/64, 1/16: 4096 in red and green, 256 in
///   blue only.
#[test]
fn noise_weights_are_inverse_variances_per_slot() {
    let mono = Slots::new(None, 1);
    let weights = FrameWeights::inverse_variance(NormalizedStats {
        stats: &[stats(&[1.0 / 64.0]), stats(&[1.0 / 64.0])],
        norms: Some(&[norm(1.0), norm(2.0)]),
        slots: mono,
    })
    .unwrap();
    assert_eq!(
        (weights.weight(0, 0), weights.weight(1, 0)),
        (4096.0, 1024.0)
    );

    let rgb = Slots::new(None, 3);
    let weights = FrameWeights::inverse_variance(NormalizedStats {
        stats: &[stats(&[1.0 / 64.0, 1.0 / 64.0, 1.0 / 16.0])],
        norms: None,
        slots: rgb,
    })
    .unwrap();
    assert_eq!(
        [0, 1, 2].map(|slot| weights.weight(0, slot)),
        [4096.0, 4096.0, 256.0]
    );
}

/// A frame with no measured noise cannot be noise-weighted.
#[test]
fn a_noiseless_frame_has_no_inverse_variance() {
    let noiseless = FrameWeights::inverse_variance(NormalizedStats {
        stats: &[stats(&[0.25]), stats(&[0.0])],
        norms: None,
        slots: Slots::new(None, 1),
    });
    assert!(matches!(
        noiseless,
        Err(StackError::NoNoiseToWeigh { idx: 1 })
    ));
}

/// Point-source weights divide the noise weight by the frame's FWHM over the reference's, frame 0
/// here: at σ 1/64 on each and FWHM 2, 4 and 1 the weights are 4096, 2048 and 8192, where noise
/// weights are 4096 each and equal ones none. The stack of frames reading 1, 2 and 4 is their mean
/// under 2 : 1 : 4, 20/7, over a weight plane of 14 336 that says what it is. Without the FWHM of a
/// frame, the reference or another, the weighting names it.
#[test]
fn point_source_weights_follow_the_seeing() {
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Mono);
    let mut measured = MeasuredSet::from_images(
        [1.0, 2.0, 4.0]
            .map(|level| LinearImage::from_interleaved(desc, vec![level]))
            .to_vec(),
        Normalization::None,
    );
    for (frame, fwhm) in measured.set.frames_mut().iter_mut().zip([2.0, 4.0, 1.0]) {
        frame.admitted.stats.bg[0] = BgSplit::of_sigma(1.0 / 64.0);
        frame.median_fwhm = Some(fwhm);
    }
    let of = |measured: &MeasuredSet, weighting| {
        measured
            .weights(weighting)
            .map(|weights| weights.map(|weights| [0, 1, 2].map(|frame| weights.weight(frame, 0))))
    };
    assert_eq!(of(&measured, Weighting::Equal).unwrap(), None);
    assert_eq!(of(&measured, Weighting::Noise).unwrap(), Some([4096.0; 3]));
    assert_eq!(
        of(&measured, Weighting::PointSource).unwrap(),
        Some([4096.0, 2048.0, 8192.0])
    );
    let product = Combiner::checked(StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::PointSource,
        normalization: Normalization::None,
        ..StackConfig::light()
    })
    .unwrap()
    .reduce(&measured)
    .unwrap()
    .product;
    assert_close!(
        product.image.channel(0)[0],
        20.0 / 7.0,
        f64::from(f32::EPSILON) * 2.0
    );
    let weight = product.weight.expect("a light stack keeps its weight");
    assert_eq!(weight.kind, WeightKind::PointSource);
    assert_eq!(weight.map.channel(0)[0], 14_336.0);

    for idx in [1, 0] {
        measured.set.frames_mut()[idx].median_fwhm = None;
        let error = of(&measured, Weighting::PointSource).unwrap_err();
        assert!(
            matches!(error, StackError::UnknownFwhm { idx: named } if named == idx),
            "{error:?}"
        );
    }
}

/// Noise weights read a demosaiced frame's mosaic noise, which its own pixels cannot show: one
/// pixel has no noise to measure, and weighting refuses the frames without it. Frame A reads 1
/// with σ 1 in every channel; frame B reads 3 with σ 1, 2 and 1/2. The weights are 1/σ²: red
/// (1 + 3)/2 = 2, green (1 + 3/4)/(1 + 1/4) = 1.4, blue (1 + 12)/(1 + 4) = 2.6. The master was
/// made by the combine and carries no mosaic noise; its report keeps one over the shares.
#[test]
fn noise_weights_read_a_demosaiced_frames_mosaic_noise() {
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Rgb);
    let frame = |value: f32, sigma: Option<[f32; 3]>| {
        let mut image = LinearImage::from_interleaved(desc, vec![value; 3]);
        image
            .metadata
            .derived
            .set_mosaic_noise(sigma.map(|sigma| MosaicNoise {
                bg: sigma.map(BgSplit::of_sigma),
                sky: [value; 3],
                quantization_sigma: None,
                photosite_shares: [0.25, 0.5, 0.25],
            }));
        StackFrame::from(image)
    };
    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let product = combine(
        vec![
            frame(1.0, Some([1.0; 3])),
            frame(3.0, Some([1.0, 2.0, 0.5])),
        ],
        &config,
    )
    .unwrap();
    for (channel, expected) in [2.0f32, 1.4, 2.6].into_iter().enumerate() {
        assert_close!(
            product.image.channel(channel).pixels()[0],
            expected,
            f32::EPSILON * expected,
            "channel {channel}"
        );
    }
    assert_eq!(product.image.metadata.derived.mosaic_noise(), None);
    assert_eq!(
        product.report.combine.aperture_variance_ratio,
        Some([4.0, 2.0, 4.0])
    );
    assert!(matches!(
        combine(vec![frame(1.0, None), frame(3.0, None)], &config),
        Err(StackError::NoNoiseToWeigh { idx: 0 })
    ));
}

/// Noise weighting needs a measured noise: constant frames have none, and the combine names the
/// first such frame rather than falling back to equal weights.
#[test]
fn noise_weighting_refuses_a_frame_with_no_noise() {
    let desc = PlanarDesc::new((16, 1), ChannelLayout::Mono);
    let measured = MeasuredSet::from_images(
        vec![LinearImage::from_interleaved(desc, vec![0.5; 16]); 3],
        Normalization::None,
    );
    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    assert!(matches!(
        Combiner::checked(config).unwrap().reduce(&measured),
        Err(StackError::NoNoiseToWeigh { idx: 0 })
    ));
}

/// Noise weights survive the rejection: pixel 0 holds 100, 90 and 999 across three frames, the
/// first two with noise 1/16 and 4. Sigma clipping at 2σ — median 100, MAD 10, σ = 10 · 1.4826 ·
/// 1.4869, so a band of ±44.1 — drops the 999, and the two left average under weights in the
/// ratio (4·16)² = 4096 : 1: (4096·100 + 90)/4097. The median of the three, 100, is what the
/// small-stack fallback would give, so `SmallN::none()` and a minimum of 2 survivors are what let
/// the clip run. The weights' roundings move the mean by under 1e-9; the result rounds once, half
/// an ulp of 100.
#[test]
fn noise_weights_survive_rejection() {
    let ramp = |start: f32, spacing: f32| -> Vec<f32> {
        (0..16).map(|i| start + i as f32 * spacing).collect()
    };
    let mut hit = ramp(100.0, 1.0 / 32.0);
    hit[0] = 999.0;
    let desc = PlanarDesc::new((16, 1), ChannelLayout::Mono);
    let mut measured = MeasuredSet::from_images(
        [ramp(100.0, 1.0 / 64.0), ramp(90.0, 1.0), hit]
            .into_iter()
            .map(|pixels| LinearImage::from_interleaved(desc, pixels))
            .collect(),
        Normalization::None,
    );
    for (frame, sigma) in measured
        .set
        .frames_mut()
        .iter_mut()
        .zip([1.0 / 16.0, 4.0, 1.0])
    {
        frame.admitted.stats.bg[0] = BgSplit::of_sigma(sigma);
    }
    let config = StackConfig {
        combine: Combine::RejectedMean {
            rejection: Rejection::sigma_clip(2.0),
            small_n: None,
            trails: None,
        },
        weighting: Weighting::Noise,
        min_survivors: 2,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let result = Combiner::checked(config)
        .unwrap()
        .reduce(&measured)
        .expect("this set is never cancelled")
        .product;
    assert_close!(
        result.image.channel(0)[0],
        (4096.0 * 100.0 + 90.0) / 4097.0,
        f64::from(f32::EPSILON) * 100.0 / 2.0
    );
}

/// Three frames covering pixels 2 and 3 alone. Their stated medians 12, 24, 31 and MADs 2, 4, 1
/// make frame 2 the least noisy and the multiplicative gains 31/12, 31/24 and 1. As combined, each
/// frame's σ is its gain times its noise, 1.4826 × MAD here — 31/6, 31/6 and 1 in units of 1.4826 —
/// so the inverse-variance weights stand 36 : 36 : 961, out of 1033. Pixel 2 is
/// (36·(10·31/12 + 20·31/24) + 961·30)/1033 = 30 690/1033, pixel 3 likewise 33 356/1033, and the
/// uncovered pixels are 0. What those pixels hold — zeros, or ±1e20 — changes none of it.
#[test]
fn common_coverage_makes_reference_norms_and_noise_weights_fill_invariant() {
    let desc = PlanarDesc::new((6, 1), ChannelLayout::Mono);
    let coverage = Buffer2::new((6, 1), vec![0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    let make_set = |fill: [f32; 4]| {
        let frames = [
            [fill[0], fill[1], 10.0, 14.0, fill[2], fill[3]],
            [fill[3], fill[2], 20.0, 28.0, fill[1], fill[0]],
            [fill[1], fill[3], 30.0, 32.0, fill[0], fill[2]],
        ]
        .into_iter()
        .zip([(12.0, 2.0), (24.0, 4.0), (31.0, 1.0)])
        .map(|(pixels, (median, mad))| {
            let mut frame = stack_frame(
                LinearImage::from_interleaved(desc, pixels.to_vec()),
                FrameQuality::from_coverage(coverage.clone()),
            );
            frame.admitted.stats = FrameStats {
                medians: [median].into_iter().collect(),
                bg: [statistics::internals::mad_to_sigma(mad)]
                    .into_iter()
                    .map(BgSplit::of_sigma)
                    .collect(),
                sky: [median].into_iter().collect(),
                quantization_sigma: None,
                electrons_per_unit: None,
            };
            frame
        })
        .collect();
        MeasuredSet::from_frames(frames, Normalization::Multiplicative)
    };

    let sets = [
        make_set([0.0, 0.0, 0.0, 0.0]),
        make_set([-1e20, 1e20, -123_456.0, 789_012.0]),
    ];
    for measured in &sets {
        let norms = measured.norms.as_ref().unwrap();
        // Fitted to frame 0 and re-expressed on frame 2: a gain, its inverse and their product round
        // once each.
        for (norm, median) in norms.iter().zip([12.0, 24.0]) {
            let gain = 31.0 / median;
            assert_close!(
                norm.slots[0].gain,
                gain,
                1.5 * f64::from(f32::EPSILON) * gain
            );
        }
        assert_eq!(norms[2].slots[0].gain, 1.0);
        assert!(
            norms
                .iter()
                .all(|norm| norm.slots[0].background.mean() == 0.0)
        );

        // σ, its gain, square, inverse, the sum and the quotient: 7 f32 roundings, 4ε relative.
        let weights = FrameWeights::inverse_variance(measured.normalized()).unwrap();
        let total: f32 = (0..3).map(|frame| weights.weight(frame, 0)).sum();
        for (frame, expected) in [36.0, 36.0, 961.0].into_iter().enumerate() {
            let expected = expected / 1033.0;
            assert_close!(
                weights.weight(frame, 0) / total,
                expected,
                4.0 * f64::from(f32::EPSILON) * expected
            );
        }
    }

    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Noise,
        normalization: Normalization::Multiplicative,
        ..StackConfig::light()
    };
    let first = Combiner::checked(config)
        .unwrap()
        .reduce(&sets[0])
        .expect("this set is never cancelled")
        .product;
    let second = Combiner::checked(config)
        .unwrap()
        .reduce(&sets[1])
        .expect("this set is never cancelled")
        .product;
    assert_eq!(
        first.image.channel(0).pixels(),
        second.image.channel(0).pixels()
    );
    assert_eq!(first.image.channel(0).pixels()[0..2], [0.0, 0.0]);
    // The weights' 4ε, the normalized samples' rounding and the final one: 6ε relative.
    for (pixel, expected) in [(2, 30_690.0 / 1033.0), (3, 33_356.0 / 1033.0)] {
        assert_close!(
            first.image.channel(0).pixels()[pixel],
            expected,
            6.0 * f64::from(f32::EPSILON) * expected
        );
    }
    assert_eq!(first.image.channel(0).pixels()[4..6], [0.0, 0.0]);
    assert_eq!(first.weight.unwrap().kind, WeightKind::InverseVariance);
}
