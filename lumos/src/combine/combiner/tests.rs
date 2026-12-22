use common::{CancelToken, USize2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::combine::combiner::Combiner;
use crate::combine::error::StackError;
use crate::combine::measured_set::MeasuredSet;
use crate::combine::normalization::Normalization;
use crate::combine::rejection::Rejection;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::small_n::{Fallback, SmallN};
use crate::combine::stack_config::weighting::Weighting;
use crate::combine::stack_frame::StackFrame;
use crate::combine::stack_frame::internals::with_noise;
use crate::combine::stored_set::StoredSet;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::linear_image::LinearImage;
use crate::internals;
use crate::math::statistics::median_variance::median_variance_factor;
use crate::progress::progress_callback::ProgressCallback;
use crate::progress::progress_monitor::ProgressMonitor;

/// A measured set of one-row mono frames, each quantized with its `source_sigmas` step.
fn make_cfa_stack_set(
    frame_pixels: Vec<Vec<f32>>,
    source_sigmas: &[f32],
    normalization: Normalization,
) -> MeasuredSet {
    assert_eq!(frame_pixels.len(), source_sigmas.len());
    let images: Vec<CfaImage> = frame_pixels
        .into_iter()
        .zip(source_sigmas)
        .map(|(pixels, &sigma)| {
            let mut image =
                internals::cfa::make_cfa(USize2::new(pixels.len(), 1), pixels, CfaType::Mono);
            image.metadata.derived.set_quantization_sigma(Some(sigma));
            image
        })
        .collect();
    MeasuredSet::from_images(images, normalization)
}

/// A master states the largest step of its inputs once normalization scaled it, whatever the
/// reduction and its survivors: every figure is one of the inputs' σ times its gain, so exact.
/// - Multiplicative normalization of flat frames at 0.4 and 0.2 gives frame 1 a gain of 2: its σ
///   0.02 becomes 0.04, over frame 0's 0.01.
/// - A median of three frames of σ 0.01 states 0.01.
/// - A winsorized clip of σ 0.01 and 0.02 states 0.02.
/// - A σ-clip that rejects the 100 among eight frames of σ 0.01 still states 0.01.
#[test]
fn a_master_states_the_largest_step_of_its_inputs() {
    let stated = |pixels: Vec<Vec<f32>>, sigmas: &[f32], config: StackConfig| {
        let measured = make_cfa_stack_set(pixels, sigmas, config.normalization);
        let product = Combiner::checked(config)
            .unwrap()
            .reduce(&measured)
            .expect("this set is never cancelled");
        product.image.metadata.derived.quantization_sigma()
    };
    let mean = |rejection| Combine::RejectedMean {
        rejection,
        small_n: None,
    };
    let normalized = stated(
        vec![vec![0.4; 2], vec![0.2; 2]],
        &[0.01, 0.02],
        StackConfig {
            combine: Combine::Mean,
            weighting: Weighting::Equal,
            normalization: Normalization::Multiplicative,
            ..StackConfig::light()
        },
    );
    assert_eq!(normalized, Some(0.04));
    let equal = |combine| StackConfig {
        combine,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let median = stated(
        vec![vec![0.3; 2], vec![0.4; 2], vec![0.5; 2]],
        &[0.01; 3],
        equal(Combine::Median),
    );
    assert_eq!(median, Some(0.01));
    let winsorized = stated(
        vec![vec![0.3; 2], vec![0.5; 2]],
        &[0.01, 0.02],
        equal(Combine::winsorized(2.5)),
    );
    assert_eq!(winsorized, Some(0.02));
    let rejected = stated(
        (0..8)
            .map(|frame| vec![[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 100.0][frame], 1.0])
            .collect(),
        &[0.01; 8],
        equal(mean(Rejection::sigma_clip(2.0))),
    );
    assert_eq!(rejected, Some(0.01));
}

/// The chunk walk abandons the output between chunks, so a cancelled run still assembles a
/// product holding zeros wherever it stopped, which is reported as an error, with and without a
/// quantization step on the frames. The token is set once the set is measured, and the same set
/// combined before that.
#[test]
fn cancelled_combine_reports_cancellation_from_either_exit() {
    let desc = PlanarDesc::new((2, 1), ChannelLayout::Mono);
    let combiner = Combiner::checked(StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    })
    .unwrap();
    for step in [None, Some(0.01)] {
        let frames = [1.0, 3.0]
            .map(|level| {
                let mut image = LinearImage::from_interleaved(desc, vec![level; 2]);
                image.metadata.derived.set_quantization_sigma(step);
                StackFrame::from(image)
            })
            .to_vec();
        let cancel = CancelToken::new();
        let monitor = ProgressMonitor::new(ProgressCallback::default(), cancel.clone());
        let set = StoredSet::of_images(frames, monitor).unwrap();
        let measured = MeasuredSet::new(set, Normalization::None).unwrap();
        let product = combiner.reduce(&measured).unwrap();
        assert_eq!(product.image.channel(0).pixels(), &[2.0; 2]);
        assert_eq!(product.image.metadata.derived.quantization_sigma(), step);

        cancel.cancel();
        assert!(matches!(
            combiner.reduce(&measured).unwrap_err(),
            StackError::Cancelled
        ));
    }
}

#[test]
fn median_quality_uses_equal_weights_and_has_no_variance() {
    let desc = PlanarDesc::new((8, 1), ChannelLayout::Mono);
    let mk = |base: f32, spread: f32| -> Vec<f32> {
        (0..8).map(|i| base + i as f32 * spread / 7.0).collect()
    };
    let frames = || -> Vec<StackFrame> {
        [mk(100.0, 1.0), mk(100.0, 20.0), mk(100.0, 2.0)]
            .into_iter()
            .map(|pixels| with_noise(LinearImage::from_interleaved(desc, pixels).into(), 1.0))
            .collect()
    };
    let stack = |config: &StackConfig| combine(frames(), config).unwrap();

    let explicit = stack(&StackConfig {
        combine: Combine::Median,
        weighting: Weighting::Noise,
        normalization: Normalization::None,
        ..StackConfig::light()
    });
    assert!(explicit.inverse_variance.is_none());
    // The middle frame is the median at every pixel, sample for sample.
    assert_eq!(explicit.image.channel(0).pixels(), mk(100.0, 2.0));
    assert_eq!(
        explicit
            .coverage
            .as_ref()
            .unwrap()
            .to_plane(0, explicit.image.desc().size())
            .pixels(),
        &[1.0; 8]
    );
    assert_eq!(
        explicit.weight.as_ref().unwrap().map.channel(0).pixels(),
        &[3.0; 8],
        "median quality must count unit-confidence contributors"
    );

    for (name, config) in [
        (
            "default",
            StackConfig {
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
        ),
        (
            "sigma",
            StackConfig {
                combine: Combine::sigma_clip(2.5),
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
        ),
        (
            "linear fit",
            StackConfig {
                combine: Combine::linear_fit(3.0),
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
        ),
        (
            "GESD",
            StackConfig {
                combine: Combine::gesd(),
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
        ),
        ("flat", StackConfig::flat()),
        ("light", StackConfig::light()),
    ] {
        // Three frames reach every pixel, below each floor: every pixel combines by its median, the
        // middle frame's where nothing normalizes. Its inverse variance is the median's of three
        // samples of unit variance, 3 / f(3) = 3 / 1.346 = 2.2288, where nothing normalizes, and
        // its weight is the frames' Σw: 1 each under equal weights, noise weights under the light
        // preset's normalization.
        let downgraded = stack(&config);
        let inverse_variance = downgraded
            .inverse_variance
            .as_ref()
            .unwrap()
            .channel(0)
            .pixels();
        if config.normalization == Normalization::None {
            assert_eq!(
                downgraded.image.channel(0).pixels(),
                mk(100.0, 2.0),
                "{name}"
            );
            let median = (9.0 / (median_variance_factor(3) * 3.0)) as f32;
            assert_eq!(inverse_variance, &[median; 8], "{name}");
        }
        assert!(
            inverse_variance
                .iter()
                .all(|&value| value.is_finite() && value > 0.0),
            "{name} measures a median fallback's variance"
        );
        let weight = match config.weighting {
            Weighting::Equal => Some(3.0),
            Weighting::Noise => None,
        };
        if let Some(weight) = weight {
            assert_eq!(
                downgraded.weight.as_ref().unwrap().map.channel(0).pixels(),
                &[weight; 8],
                "{name} median fallback must count its contributors' weights"
            );
        }
        assert_eq!(
            downgraded.report.combine.small_n_fallback_pixels, 8,
            "{name}"
        );
    }

    let linear_fallback = stack(&StackConfig {
        combine: Combine::RejectedMean {
            rejection: Rejection::sigma_clip(2.5),
            small_n: Some(SmallN {
                min_frames: 4,
                fallback: Fallback::Mean,
            }),
        },
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    });
    assert_eq!(
        linear_fallback
            .inverse_variance
            .unwrap()
            .channel(0)
            .pixels(),
        &[3.0; 8]
    );
}
