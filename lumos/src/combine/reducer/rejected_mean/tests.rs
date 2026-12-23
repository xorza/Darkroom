use common::{Buffer2, Libm};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::normalization::Normalization;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::trim_config::{TrimBounds, TrimConfig};
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::small_n::SmallN;
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::internals::{stack_frame, with_noise};
use crate::frame::frame_quality::FrameQuality;
use crate::image::linear_image::LinearImage;
use crate::image::quality_map::QualityMap;
use crate::internals::assertions::assert_close;
use crate::internals::test_rng::TestRng;
use crate::math::statistics::median_variance::median_variance_factor;
use crate::stack_product::quality_planes::QualityPlanes;

/// A clipped pixel's dispersion reads the variance of the clipped mean: its survivors scatter as a
/// Gaussian truncated to the band, `σ²·tv`, and choosing them from the data costs `1/tv` more, so
/// the sum of squares is divided by `tv²`, `tv` = 0.9733369 at ±3σ. Six frames at 0, 1, …, 5 lie
/// within ±3 of the MAD σ, 2.645, about 2.5, so nothing is clipped: the uncorrected dispersion is
/// Σ(x − x̄)² / ((n − 1)·n) = 17.5 / 30, and the clip's is that times 1.0555373. A plain mean cuts
/// nothing, and three frames, as many as `min_survivors`, are never clipped: both keep the
/// uncorrected figure, 1/3 for 0, 1, 2.
#[test]
fn a_clipped_pixels_dispersion_reads_the_full_scatter() {
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Mono);
    let dispersion = |count: usize, method: Combine| {
        let frames = (0..count)
            .map(|i| StackFrame::from(LinearImage::from_interleaved(desc, vec![i as f32])))
            .collect();
        let stacked = combine(
            frames,
            &StackConfig {
                combine: method,
                quality: QualityPlanes::ALL,
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
        )
        .unwrap();
        f64::from(stacked.dispersion.unwrap().channel(0)[0])
    };
    let full = 17.5 / 30.0;
    let clip = Combine::RejectedMean {
        rejection: Rejection::sigma_clip(3.0),
        small_n: None,
        trails: None,
    };
    let clipped = dispersion(6, clip);
    let expected = full * 1.055_537_341_125_841;
    assert!((clipped - expected).abs() <= 1e-6 * expected, "{clipped}");
    assert!((dispersion(6, Combine::Mean) - full).abs() <= 1e-6 * full);
    assert!((dispersion(3, clip) - 1.0 / 3.0).abs() <= 1e-6);
}

/// Both planes of a clipped stack state the variance of the clipped mean, which choosing the
/// survivors from the data makes larger than the survivors' own. Ten frames of a flat 0.5 under
/// unit Gaussian noise, which the model states, clipped at ±2.5σ and ±3σ: over 16384 independent
/// pixels the realized variance of the combined value about 0.5 is known to √(2/16384) = 1.1% at
/// one σ. Neither plane's mean, the inverse variance's reciprocal or the dispersion, reads below
/// it by more than three of those, 3.3%, where the survivors' variance as fixed reads 6% and 12.5%
/// low at ±2.5σ. Neither reads above it by more than 6%: the correction is asymptotic, and at ten
/// frames it overstates a little, more as the band narrows.
#[test]
fn a_clipped_stacks_planes_state_the_clipped_means_variance() {
    const SIDE: usize = 128;
    const FRAMES: usize = 10;
    let desc = PlanarDesc::new((SIDE, SIDE), ChannelLayout::Mono);
    let mut rng = TestRng::new(29);
    let pixels: Vec<Vec<f32>> = (0..FRAMES)
        .map(|_| {
            (0..SIDE * SIDE)
                .map(|_| 0.5 + rng.next_gaussian_f32())
                .collect()
        })
        .collect();
    for sigma in [2.5, 3.0] {
        let frames: Vec<StackFrame> = pixels
            .iter()
            .map(|pixels| {
                with_noise(
                    LinearImage::from_interleaved(desc, pixels.clone()).into(),
                    1.0,
                )
            })
            .collect();
        let product = combine(
            frames,
            &StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::sigma_clip(sigma),
                    small_n: None,
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                quality: QualityPlanes::ALL,
                ..StackConfig::light()
            },
        )
        .unwrap();
        let count = (SIDE * SIDE) as f64;
        let realized = product
            .image
            .channel(0)
            .pixels()
            .iter()
            .map(|&value| (f64::from(value) - 0.5).libm_powi(2))
            .sum::<f64>()
            / count;
        let mean = |plane: &[f32], of: fn(f32) -> f64| {
            plane.iter().map(|&value| of(value)).sum::<f64>() / count
        };
        let stated = mean(
            product
                .inverse_variance
                .as_ref()
                .unwrap()
                .channel(0)
                .pixels(),
            |value| 1.0 / f64::from(value),
        );
        let dispersion = mean(
            product.dispersion.as_ref().unwrap().channel(0).pixels(),
            f64::from,
        );
        for (plane, variance) in [("inverse variance", stated), ("dispersion", dispersion)] {
            let ratio = variance / realized;
            assert!(
                (0.967..=1.06).contains(&ratio),
                "{plane} at {sigma}σ states {ratio} of the realized variance"
            );
        }
    }
}

#[test]
fn coverage_keeps_real_values_from_sigma_rejection_at_sparse_edges() {
    // An edge covered by 2/5 frames. Without coverage the 3 zero border-fills dominate SigmaClip
    // (median 0) and reject the real 0.125 values, a dark edge. Coverage excludes the fills, so
    // only the 2 real frames combine: 0.125. A plain mean without coverage maps takes the fills
    // in: 0.25/5.
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Mono);
    let frames: Vec<StackFrame> = [0.125, 0.125, 0.0, 0.0, 0.0]
        .iter()
        .zip([1.0, 1.0, 0.0, 0.0, 0.0])
        .map(|(&v, c)| {
            stack_frame(
                LinearImage::from_interleaved(desc, vec![v]),
                FrameQuality::from_coverage(Buffer2::new((1, 1), vec![c])),
            )
        })
        .collect();
    let config = StackConfig {
        combine: Combine::RejectedMean {
            rejection: Rejection::sigma_clip(2.5),
            small_n: Some(SmallN::median_below(5)),
            trails: None,
        },
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    let edge = combine(frames, &config).unwrap();
    assert_eq!(edge.image.channel(0).pixels(), &[0.125]);

    let uncovered: Vec<StackFrame> = [0.125, 0.125, 0.0, 0.0, 0.0]
        .iter()
        .map(|&v| LinearImage::from_interleaved(desc, vec![v]).into())
        .collect();
    let mean = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    let dark = combine(uncovered, &mean).unwrap();
    assert_eq!(dark.image.channel(0).pixels(), &[0.05]);
}

/// The small-sample fallback is a pixel's, not the stack's: of 20 sigma-clipped frames of 2 × 1,
/// all cover pixel 0 and only frames 0 to 3 pixel 1, so pixel 1 has 4 samples, below the preset's
/// floor of 5, and combines by their median. [1, 2, 10, 4] has the median (2 + 4)/2 = 3, where a
/// clip at 2.5σ keeps all four and averages 17/4. Its inverse variance is the median's of four
/// samples of unit variance, 4 / f(4) = 4 / 1.1928 = 3.3535, its dispersion NaN, as no linear
/// combination's. Pixel 2, which frames 0 and 1 alone reach at 1 and 2, takes their mean, 1.5: a
/// median of two is their mean, whose variance is exact, 1/2, and whose dispersion is
/// (1/4 + 1/4) / (1·2) = 1/4. The report counts both pixels. Pixel 0, at 1 in every frame, is the
/// clipped mean, 1.
#[test]
fn a_pixel_too_few_frames_reached_combines_by_its_median() {
    let desc = PlanarDesc::new((3, 1), ChannelLayout::Mono);
    let edge = [1.0, 2.0, 10.0, 4.0];
    let pair = [1.0, 2.0];
    let frames: Vec<StackFrame> = (0..20)
        .map(|frame| {
            let image = LinearImage::from_interleaved(
                desc,
                vec![
                    1.0,
                    edge.get(frame).copied().unwrap_or(0.0),
                    pair.get(frame).copied().unwrap_or(0.0),
                ],
            );
            let reached = |samples: &[f32]| f32::from(u8::from(frame < samples.len()));
            let coverage = Buffer2::new((3, 1), vec![1.0, reached(&edge), reached(&pair)]);
            let frame = stack_frame(
                image,
                FrameQuality::Planes {
                    confidence: coverage.clone(),
                    coverage,
                },
            );
            with_noise(frame, 1.0)
        })
        .collect();
    let config = StackConfig {
        combine: Combine::sigma_clip(2.5),
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        quality: QualityPlanes::ALL,
        ..StackConfig::light()
    };
    let product = combine(frames, &config).unwrap();
    assert_eq!(product.image.channel(0).pixels(), &[1.0, 3.0, 1.5]);
    let plane = |map: Option<&QualityMap>| map.unwrap().channel(0).pixels().to_vec();
    let inverse_variance = plane(product.inverse_variance.as_ref());
    let dispersion = plane(product.dispersion.as_ref());
    assert_eq!(
        inverse_variance[1],
        (16.0 / (median_variance_factor(4) * 4.0)) as f32
    );
    assert!(dispersion[1].is_nan());
    assert_eq!((inverse_variance[2], dispersion[2]), (2.0, 0.25));
    assert_eq!(product.report.combine.small_n_fallback_pixels, 2);
}

#[test]
fn rejection_emits_channel_shaped_survivor_weight_and_inverse_variance() {
    // Trimming removes each channel's high value, hence a different source frame: R keeps f0/f1, G
    // keeps f1/f2, B keeps f0/f2. The frames' noise of 1, 1/2 and 1/4 weighs them 1, 4 and 16, and
    // each weight is its frame's inverse variance, so a pixel's is Σw: R 5, G 20, B 17, its
    // value (1 + 8)/5 = 9/5, (8 + 48)/20 = 14/5 and (1 + 48)/17 = 49/17. Three frames leave two
    // survivors, so the minimum comes down to 2. The inverse variance is Σw over a Gaussian mean's
    // ratio for one of three trimmed high, 0.7852 (`TrimScratch::variance_ratio`). The dispersion
    // is Σw(x − x̄)² / Σw_kept with the trimmed sample moved to the higher kept one: R's 1, 2 and 2
    // weigh 1, 4 and 16 about 41/21, so (400 + 20)/441 / 5 = 4/21; G's 2, 3 and 3 weigh 4, 16 and 1
    // about 59/21, so (4·289 + 17·16)/441 / 20 = 17/105; B's 1, 3 and 3 weigh 1, 16 and 4 about
    // 61/21, so (1600 + 20·4)/441 / 17 = 80/357.
    let desc = PlanarDesc::new((1, 1), ChannelLayout::Rgb);
    let frame = |pixels: Vec<f32>, sigma: f32| {
        with_noise(LinearImage::from_interleaved(desc, pixels).into(), sigma)
    };
    let frames = vec![
        frame(vec![1.0, 100.0, 1.0], 1.0),
        frame(vec![2.0, 2.0, 100.0], 0.5),
        frame(vec![100.0, 3.0, 3.0], 0.25),
    ];
    let config = StackConfig {
        combine: Combine::RejectedMean {
            rejection: Rejection::Trim(TrimConfig {
                percent: TrimBounds::asymmetric(0.0, 34.0),
            }),
            small_n: None,
            trails: None,
        },
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        min_survivors: 2,
        quality: QualityPlanes::ALL,
    };

    let result = combine(frames, &config).unwrap();

    assert_eq!(result.coverage.as_ref().unwrap()[0], 1.0);
    let expected_values: [f64; 3] = [9.0 / 5.0, 14.0 / 5.0, 49.0 / 17.0];
    let expected_dispersions: [f64; 3] = [4.0 / 21.0, 17.0 / 105.0, 80.0 / 357.0];
    let expected_weights: [f64; 3] = [5.0, 20.0, 17.0];
    let expected_inverse_variances =
        expected_weights.map(|weight| weight / 0.785_228_633_418_371_9);
    let inverse_variance = result.inverse_variance.as_ref().unwrap();
    assert!(matches!(
        result.weight.as_ref().map(|weight| &weight.map),
        Some(QualityMap::PerChannel(_))
    ));
    assert!(matches!(inverse_variance, QualityMap::PerChannel(_)));
    // Each figure is an exact quotient of exact sums, rounded once: within half an ulp, ε relative.
    for channel in 0..3 {
        let close = |actual: f32, expected: f64, what: &str| {
            assert_close!(
                actual,
                expected,
                2.0 * f64::from(f32::EPSILON) * expected,
                "channel {channel} {what}"
            );
        };
        close(
            result.image.channel(channel)[0],
            expected_values[channel],
            "value",
        );
        close(
            result.weight.as_ref().unwrap().map.channel(channel)[0],
            expected_weights[channel],
            "weight",
        );
        close(
            inverse_variance.channel(channel)[0],
            expected_inverse_variances[channel],
            "inverse variance",
        );
        // Five roundings, each within half an ulp: two products, a sum, a product and the
        // quotient. The mean's own rounding moves the sum only to second order, since a weighted
        // sum of squares is least at the weighted mean.
        assert_close!(
            result.dispersion.as_ref().unwrap().channel(channel)[0],
            expected_dispersions[channel],
            4.0 * f64::from(f32::EPSILON) * expected_dispersions[channel],
            "channel {channel} dispersion"
        );
    }
    assert_ne!(
        result.weight.as_ref().unwrap().map.channel(0)[0],
        result.weight.as_ref().unwrap().map.channel(1)[0]
    );
    assert_ne!(
        inverse_variance.channel(1)[0],
        inverse_variance.channel(2)[0]
    );
}
