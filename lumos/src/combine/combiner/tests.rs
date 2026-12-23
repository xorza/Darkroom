use common::{Buffer2, CancelToken, USize2};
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
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::image::metadata::stack_record::StackRecord;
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
            .expect("this set is never cancelled")
            .product;
        product.image.metadata.derived.quantization_sigma()
    };
    let mean = |rejection| Combine::RejectedMean {
        rejection,
        small_n: None,
        trails: None,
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
        let product = combiner.reduce(&measured).unwrap().product;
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
            "trim",
            StackConfig {
                combine: Combine::trim(10.0),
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
        if config.weighting == Weighting::Equal {
            assert_eq!(
                downgraded.weight.as_ref().unwrap().map.channel(0).pixels(),
                &[3.0; 8],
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
            trails: None,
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

/// `count` mosaic frames of `EGAIN` 0.8 on a scale of 65535, `change` made to each one's header.
fn stated_frames(count: usize, change: impl Fn(usize, &mut ObservationHeader)) -> Vec<CfaImage> {
    (0..count)
        .map(|idx| {
            let mut image = CfaImage::from_plane(
                Buffer2::new((2, 1), vec![0.5, 0.25]),
                CfaType::Mono,
                ImageMetadata::default(),
            );
            image.metadata.header.egain = Some(0.8);
            image.metadata.derived.set_domain(Some(SampleDomain {
                scale: 65_535.0,
                origin: ScaleOrigin::Declared,
                pedestal: Pedestal::Removed,
                unit: None,
            }));
            change(idx, &mut image.metadata.header);
            image
        })
        .collect()
}

fn stacked_header(frames: Vec<CfaImage>, combine: Combine) -> ObservationHeader {
    let config = StackConfig {
        combine,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let set = MeasuredSet::from_images(frames, config.normalization);
    let combined = Combiner::checked(config).unwrap().reduce(&set).unwrap();
    combined.product.image.metadata.header
}

/// The mean of 16 frames of 0.8 electrons an ADU has 12.8 behind each: 16²/(16/52428) electrons a
/// unit over the scale. The master stacked with a 17th frame, at equal weights, holds
/// 4/(1/12.8 + 1/0.8) = 3.0118. A frame that states none
/// leaves none, as does a median, whether asked for or fallen back to, and not a mean fallen
/// back to.
#[test]
fn a_master_states_the_gain_of_all_its_frames() {
    let mean = stacked_header(stated_frames(16, |_, _| {}), Combine::Mean);
    let egain = mean.egain.unwrap();
    // The electrons a unit pass through `f32`.
    assert!(
        (egain - 12.8).abs() < 12.8 * f64::from(f32::EPSILON),
        "{egain}"
    );

    let with_master = stated_frames(2, |idx, header| {
        if idx == 0 {
            *header = mean.clone();
        }
    });
    let restacked = stacked_header(with_master, Combine::Mean);
    let expected = 4.0 / (1.0 / 12.8 + 1.0 / 0.8);
    let egain = restacked.egain.unwrap();
    assert!(
        (egain - expected).abs() < expected * 3.0 * f64::from(f32::EPSILON),
        "{egain}"
    );
    assert_eq!(restacked.stack.unwrap().frame_count, 17);

    let gainless = stated_frames(3, |idx, header| {
        if idx == 1 {
            header.egain = None;
        }
    });
    assert_eq!(stacked_header(gainless, Combine::Mean).egain, None);
    let falling_back = |fallback| Combine::RejectedMean {
        rejection: Rejection::sigma_clip(3.0),
        small_n: Some(SmallN {
            min_frames: 5,
            fallback,
        }),
        trails: None,
    };
    for (combine, stated) in [
        (Combine::Median, false),
        (falling_back(Fallback::Median), false),
        (falling_back(Fallback::Mean), true),
    ] {
        let header = stacked_header(stated_frames(4, |_, _| {}), combine);
        assert_eq!(header.egain.is_some(), stated, "{combine:?}");
    }
}

/// A master's header states the stack: the first frame's date in time, not the reference's, what
/// the frames share, and nothing one frame alone was taken at.
#[test]
fn a_masters_header_is_the_sets() {
    let frames = |filters: [&'static str; 3], airmass: [f64; 3]| {
        stated_frames(3, move |idx, header| {
            header.object = Some(format!("M {idx}"));
            header.date_obs = Some(format!("2026-01-01T00:0{}:00", [5, 0, 3][idx]));
            header.date_local = (idx != 1).then(|| "2026-01-01T01:00:00".to_owned());
            header.exposure_time = Some([60.0, 60.0, 61.0][idx]);
            header.filter = Some(filters[idx].to_owned());
            header.airmass = Some(airmass[idx]);
        })
    };
    let header = stacked_header(frames(["Ha"; 3], [1.5; 3]), Combine::Mean);
    assert_eq!(header.object.as_deref(), Some("M 0"));
    assert_eq!(header.date_obs.as_deref(), Some("2026-01-01T00:00:00"));
    assert_eq!(header.date_local, None);
    assert_eq!(header.filter.as_deref(), Some("Ha"));
    assert_eq!(header.airmass, Some(1.5));
    assert_eq!(
        header.stack,
        Some(StackRecord {
            frame_count: 3,
            total_exposure_s: Some(181.0),
            end_mjd: Some(61_041.0 + 300.0 / 86_400.0 + 60.0 / 86_400.0),
        })
    );
    let mixed = stacked_header(
        frames(["Ha", "Ha", "OIII"], [1.5, 1.4, 1.3]),
        Combine::Median,
    );
    assert_eq!((mixed.filter, mixed.airmass), (None, None));
}
