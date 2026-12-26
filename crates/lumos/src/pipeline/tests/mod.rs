mod drizzled;
mod wider;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::{CancelToken, ErrorChain, MutexExt, Rng, TempDir, fs};
use fits_well::image::{Image as FitsImage, Scaling};
use glam::{DVec2, IVec2};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::cosmic_ray::cosmic_ray_config::{CosmicRayConfig, NoiseEstimation};
use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::error::CalibrationError;
use crate::combine::error::StackError;
use crate::combine::normalization::Normalization;
use crate::combine::rejection::Rejection;
use crate::combine::stack_config::StackConfig;
use crate::combine::stack_config::combine::Combine;
use crate::combine::stack_config::small_n::SmallN;
use crate::combine::stack_config::weighting::Weighting;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::error::InvalidConfigField;
use crate::frame_store::decode_cache::DecodeCache;
use crate::frame_store::error::FrameStoreError;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::cfa::per_color::PerColor;
use crate::image::error::FrameDescMismatch;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::Edit;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::ingest::error::AdmissionError;
use crate::ingest::ingest_config::IngestConfig;
use crate::internals::assertions::bits;
use crate::internals::cfa::{XTRANS_PATTERN, constant_cfa, make_cfa};
use crate::internals::fits::{rewrite_fits, write_fits};
use crate::internals::synthetic::fixtures::star_field;
use crate::io::decoder::linear_decoder::LinearDecoder;
use crate::io::fits::cfa;
use crate::io::fits::fits_load_config::FitsCubeInterpretation;
use crate::io::load_ctx::LoadCtx;
use crate::io::sample_scale::FloatScale;
use crate::pipeline::align_stack_config::AlignStackConfig;
use crate::pipeline::align_stack_result::AlignStackResult;
use crate::pipeline::calibrated_lights::{CalibratedLights, LightGroup};
use crate::pipeline::error::{AlignStackConfigError, AlignStackError};
use crate::pipeline::frame_registration::FrameRegistration;
use crate::pipeline::reference::Reference;
use crate::progress::progress_callback::ProgressCallback;
use crate::progress::progress_monitor::ProgressMonitor;
use crate::progress::stacking_progress::{StackingProgress, StackingStage};
use crate::registration::error::{RegistrationCatalog, RegistrationError};
use crate::registration::resample::warp_config::{InterpolationMethod, WarpConfig};
use crate::registration::transform::{Transform, TransformType};
use crate::registration::transform_model::{ModelChoice, TransformModel};
use crate::registration::warp_transform::WarpTransform;
use crate::stack_product::run_report::CalibrationReport;
use crate::stack_product::weight_plane::WeightKind;
use crate::star_detection::star_detection_config::StarDetectionConfig;
use crate::star_detection::star_detection_config::extraction_config::ExtractionConfig;
use crate::star_detection::star_detector::StarDetector;
use common::USize2;

fn base_field() -> LinearImage {
    star_field(USize2::new(256, 256), 40, 66666).image
}

/// Warp `base` by a pure translation to fake a dithered exposure.
fn shifted(base: &LinearImage, dx: f64, dy: f64) -> LinearImage {
    let t = Transform::translation(DVec2::new(dx, dy));
    WarpConfig::default()
        .warp(base, &WarpTransform::from(t))
        .image
}

#[test]
fn aligns_shifted_frames_into_a_sharp_stack() {
    let base = base_field();
    let frames = vec![
        base.clone(),
        shifted(&base, 8.0, -5.0),
        shifted(&base, -6.0, 7.0),
    ];

    let config = AlignStackConfig {
        reference: Reference::Idx(0),
        ..Default::default()
    };
    let reports = Arc::new(Mutex::new(Vec::new()));
    let progress = ProgressCallback::new({
        let reports = Arc::clone(&reports);
        move |report: StackingProgress| {
            reports
                .lock_unpoisoned()
                .push((report.stage, report.cur, report.total));
        }
    });
    let result = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::new(progress, CancelToken::never()),
        )
        .expect("stack");

    assert_eq!(result.reference(), 0);
    assert_eq!(result.stacked_count(), 3, "all three frames should stack");
    assert!(
        result.dropped().next().is_none(),
        "dropped: {:?}",
        result.dropped().collect::<Vec<_>>()
    );
    // Each light's registration reaches the caller: the reference as itself, each other light with
    // the warp it was resampled through. `shifted` resamples through `p + shift`, so a star moves
    // by `−shift`. A fit of ~30 stars centred to a few thousandths of a pixel lands within 0.05 px.
    assert!(matches!(
        result.lights()[0].registration,
        FrameRegistration::Reference {
            origin: IVec2::ZERO
        }
    ));
    for (frame, shift) in [(1, DVec2::new(8.0, -5.0)), (2, DVec2::new(-6.0, 7.0))] {
        let FrameRegistration::Registered {
            warp,
            inliers,
            rms_error,
        } = &result.lights()[frame].registration
        else {
            panic!("frame {frame}: {:?}", result.lights()[frame].registration);
        };
        assert!(*inliers >= config.registration.matching.min_matches);
        assert!(*rms_error <= config.registration.max_rms_error_px);
        for p in [DVec2::new(20.0, 20.0), DVec2::new(100.0, 140.0)] {
            assert!(
                warp.apply(p).distance(p - shift) <= 0.05,
                "frame {frame} at {p}"
            );
        }
    }

    // The detection funnel reaches the caller: one entry per input frame, in input order.
    assert_eq!(result.lights().len(), 3, "one funnel entry per input frame");
    for (frame, light) in result.lights().iter().enumerate() {
        let diagnostics = &light.detection;
        assert!(
            diagnostics.stars_after_centroid > 0,
            "frame {frame} measured no stars"
        );
        assert!(
            diagnostics.stars_after_centroid
                <= diagnostics.candidates_after_filtering + diagnostics.deblended_components,
            "frame {frame}: centroids cannot exceed candidates plus deblends"
        );
    }
    // The stars gave every light its gain.
    let combined = &result.product.report.combine;
    assert_eq!(
        (combined.pixel_gain_frames, combined.assumed_gain_frames),
        (0, 0)
    );

    // The pipeline's own stages reach the callback.
    let reports = reports.lock_unpoisoned();
    // In arrival order: the parallel stages report through one counter, so each count arrives once
    // and in order.
    let currents = |wanted: StackingStage| {
        reports
            .iter()
            .filter(|(stage, ..)| *stage == wanted)
            .map(|(_, cur, _)| *cur)
            .collect::<Vec<usize>>()
    };
    let totals = |wanted: StackingStage| {
        reports
            .iter()
            .filter(|(stage, ..)| *stage == wanted)
            .map(|(.., total)| *total)
            .collect::<Vec<_>>()
    };

    assert_eq!(currents(StackingStage::Preparing), [1, 2, 3]);
    assert_eq!(totals(StackingStage::Preparing), [3, 3, 3]);
    // Registration counts every frame but the reference, which needs none.
    assert_eq!(currents(StackingStage::Registering), [1, 2]);
    assert_eq!(totals(StackingStage::Registering), [2, 2]);
    // The combine counts chunk-channel pairs, from 1 to its total, with no report before work.
    let combining = currents(StackingStage::Combining);
    let combining_total = totals(StackingStage::Combining)[0];
    assert_eq!(combining, (1..=combining_total).collect::<Vec<_>>());
    assert_eq!(
        currents(StackingStage::Drizzling),
        Vec::<usize>::new(),
        "a statistical combine must not report the drizzle stage"
    );

    // Every frame was warped back to the reference, so its brightest star reappears in place.
    let mut det = StarDetector::new(StarDetectionConfig::default());
    let ref_pos = det.detect(&base).stars[0].pos;
    let stack_stars = det.detect(&result.product.image).stars;
    let nearest = stack_stars
        .iter()
        .map(|s| (s.pos - ref_pos).length())
        .fold(f64::MAX, f64::min);
    assert!(
        nearest < 0.05,
        "reference's brightest star not aligned in the stack: nearest {nearest:.3} px"
    );
}

#[test]
fn drops_unregisterable_frame_and_stacks_the_rest() {
    let base = base_field();
    let desc = base.desc();
    // A flat frame has no stars, so registration fails and it is dropped, not fatal. Two at
    // non-adjacent indices pin `dropped`'s ascending order, which only rayon's order-preserving
    // indexed `collect` produces.
    let blank = || LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
    let frames = vec![
        base.clone(),
        blank(),
        shifted(&base, 5.0, 3.0),
        blank(),
        shifted(&base, -4.0, 6.0),
    ];

    let config = AlignStackConfig {
        reference: Reference::Idx(0),
        // Weighs by star widths, which the lights that stack all have and a blank one does not.
        stack: StackConfig {
            weighting: Weighting::PointSource,
            ..StackConfig::light()
        },
        ..Default::default()
    };
    let result = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .expect("stack");

    assert_eq!(
        result.dropped().collect::<Vec<_>>(),
        vec![1, 3],
        "both blank frames should be dropped, in ascending index order"
    );
    assert_eq!(result.stacked_count(), 3, "reference + two aligned frames");
    assert_eq!(result.product.weight.unwrap().kind, WeightKind::PointSource);
}

#[test]
fn stacked_master_inherits_reference_frame_metadata() {
    // The master's metadata comes from the reference frame, not frame 0, so the RAM and streaming
    // tiers agree: with reference = index 1, frame 0's metadata must NOT win. The exposure is the
    // exception: the master states one only where every frame shares it, and 10, 20 and 30 s do
    // not.
    let base = base_field();
    let mut f0 = shifted(&base, 5.0, 3.0);
    let mut f1 = base.clone(); // the reference (index 1)
    let mut f2 = shifted(&base, -4.0, 6.0);
    f0.metadata.header.exposure_time = Some(10.0);
    f1.metadata.header.exposure_time = Some(20.0);
    f2.metadata.header.exposure_time = Some(30.0);
    f0.metadata.header.camera_white_balance = Some([1.5, 1.0, 2.0, 1.0]);
    f1.metadata.header.camera_white_balance = Some([2.0, 1.0, 1.25, 1.0]);
    f2.metadata.header.camera_white_balance = Some([1.25, 1.0, 1.75, 1.0]);

    let config = AlignStackConfig {
        reference: Reference::Idx(1),
        ..Default::default()
    };
    let result = config
        .align_stack_images(
            vec![f0, f1, f2],
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .expect("stack");

    assert_eq!(result.reference(), 1);
    assert_eq!(result.product.image.metadata.header.exposure_time, None);
    assert_eq!(
        result.product.image.metadata.header.camera_white_balance,
        Some([2.0, 1.0, 1.25, 1.0])
    );
}

#[test]
fn mismatched_frame_sizes_are_rejected_before_registration() {
    // `warp` reprojects into the source frame's own grid, so a frame from another sensor would
    // reach the combine as a differently-sized plane. The guard sits ahead of registration; frame 1
    // is the first mismatch even though frame 2 also differs.
    let base = base_field();
    let odd = LinearImage::from_interleaved(
        PlanarDesc::new((128, 128), ChannelLayout::Mono),
        vec![0.1; 128 * 128],
    );
    let odder = LinearImage::from_interleaved(
        PlanarDesc::new((64, 64), ChannelLayout::Mono),
        vec![0.1; 64 * 64],
    );

    let error = AlignStackConfig::default()
        .align_stack_images(
            vec![base, odd, odder],
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();

    let AlignStackError::Admission(AdmissionError::FrameDesc(FrameDescMismatch {
        idx,
        expected,
        actual,
    })) = error
    else {
        panic!("expected a size mismatch, got {error:?}");
    };
    assert_eq!(idx, 1);
    assert_eq!(expected, PlanarDesc::new((256, 256), ChannelLayout::Mono));
    assert_eq!(actual, PlanarDesc::new((128, 128), ChannelLayout::Mono));
}

#[test]
fn an_invalid_registration_config_is_reported_as_one() {
    // A bad registration config left to each pair would make every frame "fail to register" and
    // surface as `AllFramesDropped`, blaming the data. The run checks it where it is built.
    let base = base_field();
    let frames = vec![
        base.clone(),
        shifted(&base, 5.0, 3.0),
        shifted(&base, -4.0, 6.0),
    ];

    let mut config = AlignStackConfig {
        reference: Reference::Idx(0),
        ..Default::default()
    };
    // Homography needs four points, so a three-match floor can never be satisfied.
    config.registration.model =
        TransformModel::Plain(ModelChoice::Fixed(TransformType::Homography));
    config.registration.matching.min_matches = 3;
    assert!(
        config.registration.validate().is_err(),
        "premise: this registration config must be invalid"
    );

    let error = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            AlignStackError::Config(AlignStackConfigError::Registration(_))
        ),
        "expected the config to be blamed, got {error:?}"
    );
}

#[test]
fn an_invalid_stack_config_is_caught_before_the_frames_are_worked() {
    // The combine validates its own config only after every frame is decoded, detected, registered
    // and warped, so a run whose frames also fail to register would report `AllFramesDropped` and
    // never mention the config. Validating up front blames the config and pays nothing upstream.
    let base = base_field();
    let desc = base.desc();
    let blank = || LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
    let frames = vec![base, blank(), blank()];

    let config = AlignStackConfig {
        reference: Reference::Idx(0),
        stack: StackConfig::plain(Combine::RejectedMean {
            rejection: Rejection::sigma_clip(f32::NAN),
            small_n: Some(SmallN::median_below(5)),
            trails: None,
        }),
        ..Default::default()
    };

    let error = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            AlignStackError::Config(AlignStackConfigError::Stack(invalid))
                if invalid.field == "sigma.low"
        ),
        "expected the stack config to be blamed rather than the frames, got {error:?}"
    );
}

#[test]
fn all_non_reference_frames_dropped_errors() {
    // The reference survives in `frames`, so "nothing aligned" means only the reference remains.
    let base = base_field();
    let desc = base.desc();
    let blank = || LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
    // Reference has stars; both others are blank → both fail to register → nothing aligns.
    let frames = vec![base, blank(), blank()];

    let config = AlignStackConfig {
        reference: Reference::Idx(0),
        ..Default::default()
    };
    let err = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(err, AlignStackError::AllFramesDropped { count: 2, .. }),
        "all non-reference frames dropped → AllFramesDropped {{ count: 2 }}, got {err:?}"
    );
    assert_eq!(
        ErrorChain::new(&err).to_string(),
        "all 2 lights beside the reference were left out: target catalog has 0 stars, and \
         registration needs 8"
    );
}

/// A blank reference fails the run once, as its own error, before any light is registered;
/// blaming each light as dropped would point at the wrong frames.
#[test]
fn a_reference_without_stars_fails_the_run_as_the_reference() {
    let base = base_field();
    let desc = base.desc();
    let blank = LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
    let frames = vec![blank, base.clone(), shifted(&base, 5.0, 3.0)];

    let config = AlignStackConfig {
        reference: Reference::Idx(0),
        ..Default::default()
    };
    let err = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(
            err,
            AlignStackError::Reference {
                idx: 0,
                source: RegistrationError::TooFewStars {
                    catalog: RegistrationCatalog::Reference,
                    found: 0,
                    required: 8
                }
            }
        ),
        "{err:?}"
    );
}

#[test]
fn auto_reference_passes_over_a_frame_without_enough_stars() {
    let base = base_field();
    // Frame 0 is a near-blank with fewer stars than registration needs, so Auto chooses among the
    // other two, whatever its FWHM.
    let desc = base.desc();
    let sparse = LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
    let frames = vec![sparse, base.clone(), shifted(&base, 4.0, -3.0)];

    let result = AlignStackConfig::default()
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .expect("stack");
    assert_ne!(
        result.reference(),
        0,
        "Auto must not anchor on the near-blank frame"
    );
    assert_eq!(
        result.dropped().collect::<Vec<_>>(),
        vec![0],
        "the near-blank frame can't register"
    );
}

/// A sharp frame of another field does not become the stack. The field's three frames are each
/// shifted half a pixel by a bilinear warp, which softens them, and the stray is not, so it is the
/// sharpest: the three are stacked, and the stray is left out.
#[test]
fn a_sharper_stray_is_not_the_reference() {
    let base = base_field();
    let soft = |dx: f64, dy: f64| {
        let bilinear = WarpConfig {
            method: InterpolationMethod::Bilinear,
            ..WarpConfig::default()
        };
        let shift = Transform::translation(DVec2::new(dx, dy));
        bilinear.warp(&base, &WarpTransform::from(shift)).image
    };
    let stray = star_field(USize2::new(256, 256), 40, 4242).image;
    let frames = vec![soft(4.5, -3.5), stray, soft(-2.5, 6.5), soft(5.5, 1.5)];
    let result = AlignStackConfig::default()
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .expect("stack");
    let fwhm = |idx: usize| result.lights()[idx].detection.median_fwhm.unwrap();
    for idx in [0, 2, 3] {
        assert!(fwhm(1) < fwhm(idx), "{} against {}", fwhm(1), fwhm(idx));
    }
    assert_ne!(result.reference(), 1);
    assert_eq!(result.dropped().collect::<Vec<_>>(), vec![1]);
}

/// Three lights that would register, of no stated unit, of `Jy/beam` and of `count/s`: the set is
/// refused by the two that disagree, before any light is registered.
#[test]
fn a_set_of_two_units_is_refused_before_a_warp() {
    let base = base_field();
    let mut frames = vec![
        base.clone(),
        shifted(&base, 4.0, -3.0),
        shifted(&base, -2.0, 5.0),
    ];
    for (frame, unit) in frames
        .iter_mut()
        .zip([None, Some("Jy/beam"), Some("count/s")])
    {
        frame.metadata.derived.set_domain(Some(SampleDomain {
            scale: 1.0,
            origin: ScaleOrigin::Declared,
            pedestal: Pedestal::Removed,
            unit: unit.map(str::to_owned),
        }));
    }
    let registering = Arc::new(Mutex::new(false));
    let progress = ProgressCallback::new({
        let registering = Arc::clone(&registering);
        move |progress| {
            *registering.lock_unpoisoned() |= progress.stage == StackingStage::Registering;
        }
    });
    let error = AlignStackConfig::default()
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::new(progress, CancelToken::never()),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            AlignStackError::Admission(AdmissionError::SampleDomainMismatch {
                idx: 2,
                reference_idx: 1,
                ..
            })
        ),
        "{error:?}"
    );
    assert!(!*registering.lock_unpoisoned());
}

/// A combine error names the input light, not its place among the survivors. Of four lights the
/// third, a near-blank, fails to register, and the fourth, the field shifted and lowered by 0.5,
/// has a negative median that a multiplicative normalization cannot divide by: input 3.
#[test]
fn a_combine_error_names_the_input_light() {
    let base = base_field();
    let desc = base.desc();
    let blank = LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
    let lowered = LinearImage::from_interleaved(
        desc,
        shifted(&base, -3.0, 2.0)
            .channel(0)
            .pixels()
            .iter()
            .map(|value| value - 0.5)
            .collect(),
    );
    let frames = vec![base.clone(), shifted(&base, 4.0, -3.0), blank, lowered];
    let config = AlignStackConfig {
        reference: Reference::Idx(0),
        stack: StackConfig {
            normalization: Normalization::Multiplicative,
            ..StackConfig::light()
        },
        ..AlignStackConfig::default()
    };
    let error = config
        .align_stack_images(
            frames,
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            AlignStackError::Stack(StackError::NonPositiveMedian { idx: 3, .. })
        ),
        "{error:?}"
    );
}

#[test]
fn public_input_errors() {
    let err = AlignStackConfig::default()
        .align_stack_images(
            Vec::new(),
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(matches!(err, AlignStackError::NoFrames));

    let config = AlignStackConfig {
        detection: StarDetectionConfig {
            extraction: ExtractionConfig {
                sigma_threshold: 0.0,
                ..Default::default()
            },
            ..StarDetectionConfig::default()
        },
        ..AlignStackConfig::default()
    };
    let image =
        LinearImage::from_interleaved(PlanarDesc::new((1, 1), ChannelLayout::Mono), vec![0.0]);
    let error = config
        .align_stack_images(
            vec![image],
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    let AlignStackError::Config(AlignStackConfigError::Detection(invalid)) = error else {
        panic!("expected a detection config error, got {error:?}")
    };
    assert_eq!((invalid.field, invalid.value), ("sigma_threshold", 0.0));

    // A light with a non-finite sample is refused as it is taken in, before its stars are found.
    let desc = PlanarDesc::new((4, 4), ChannelLayout::Mono);
    let flat = || LinearImage::from_interleaved(desc, vec![0.1; 16]);
    let run = |lights: Vec<LinearImage>, config: &AlignStackConfig| {
        config
            .align_stack_images(
                lights,
                &IngestConfig::default(),
                ProgressMonitor::unattended(),
            )
            .unwrap_err()
    };
    let mut pixels = vec![0.1; 16];
    pixels[5] = f32::NAN;
    let error = run(
        vec![flat(), LinearImage::from_interleaved(desc, pixels)],
        &AlignStackConfig::default(),
    );
    assert!(
        matches!(
            error,
            AlignStackError::Admission(AdmissionError::NonFiniteImageSample {
                idx: 1,
                channel: 0,
                pixel: 5,
                ..
            })
        ),
        "{error:?}"
    );
}

/// Persist `image` as a single-channel (`CfaType::Mono`) Lumos CFA FITS light, the cheapest input
/// `AlignStackConfig::calibrate_align_stack_paths` accepts: the mono demosaic is a passthrough.
/// `date_obs` is distinct per frame so the master's metadata identifies which frame it came from;
/// the 10 s exposure every frame shares is what the master states. The file names no pattern, as a
/// mono camera's does not.
fn write_mono_cfa_light(dir: &Path, idx: usize, image: &LinearImage) -> PathBuf {
    let path = dir.join(format!("light_{idx}.fits"));
    let mut cfa = make_cfa(
        image.size(),
        image.channel(0).pixels().to_vec(),
        CfaType::Mono,
    );
    cfa.metadata.header.date_obs = Some(format!("2026-01-01T00:00:{idx:02}"));
    cfa.metadata.header.exposure_time = Some(10.0);
    cfa::save(&path, &cfa).expect("write synthetic CFA FITS light");
    rewrite_fits(&path, |_, header, _| {
        header.remove_all("CFATYPE").unwrap();
        true
    });
    path
}

/// The RAW front end checks each light as it decodes: a light whose size differs from the
/// first light's header is refused at its own index, an invalid cosmic-ray config before any light
/// decodes, and parametric cosmic-ray noise on a light whose decoder recorded no ADC step — a float
/// FITS — names that light. So does a calibration that refuses one light: a 10 s dark that still
/// holds its bias, against a 20 s second light. A cosmic-ray pass over X-Trans lights is refused
/// from the first light's header, before any light is decoded: the second path names no file, and
/// the error is still the first light's.
#[test]
fn the_raw_front_end_checks_each_light_at_decode() {
    let scratch = TempDir::new("lumos_decode_checks");
    let flat = |side: usize| {
        LinearImage::from_interleaved(
            PlanarDesc::new((side, side), ChannelLayout::Mono),
            vec![0.1; side * side],
        )
    };
    let paths = [
        write_mono_cfa_light(scratch.path(), 0, &flat(32)),
        write_mono_cfa_light(scratch.path(), 1, &flat(32)),
        write_mono_cfa_light(scratch.path(), 2, &flat(16)),
    ];
    let run = |paths: &[PathBuf], cosmic_ray: Option<&CosmicRayConfig>| {
        AlignStackConfig::default()
            .calibrate_align_stack_paths(
                CalibratedLights {
                    groups: &[LightGroup {
                        paths,
                        masters: &CalibrationMasters::default(),
                    }],
                    cosmic_ray,
                },
                &IngestConfig::default(),
                ProgressMonitor::unattended(),
            )
            .unwrap_err()
    };

    let AlignStackError::Light {
        path,
        against: None,
        source,
    } = run(&paths, None)
    else {
        panic!("expected the third light's file");
    };
    assert_eq!(path, paths[2]);
    let AlignStackError::Admission(AdmissionError::FrameDesc(FrameDescMismatch {
        idx,
        expected,
        actual,
    })) = *source
    else {
        panic!("expected a size mismatch, got {source:?}");
    };
    assert_eq!(
        (idx, expected, actual),
        (
            2,
            PlanarDesc::new((32, 32), ChannelLayout::Mono),
            PlanarDesc::new((16, 16), ChannelLayout::Mono)
        )
    );

    let parametric = CosmicRayConfig {
        noise: NoiseEstimation::Gain {
            electrons_per_adu: 1.5,
        },
        ..Default::default()
    };
    let invalid = CosmicRayConfig {
        max_iterations: 0,
        ..Default::default()
    };
    let AlignStackError::Config(AlignStackConfigError::CosmicRay(invalid)) =
        run(&paths, Some(&invalid))
    else {
        panic!("expected a cosmic-ray config error")
    };
    assert_eq!(invalid.field, "cosmic-ray max_iterations");

    let mut dark = make_cfa(USize2::new(32, 32), vec![0.01; 32 * 32], CfaType::Mono);
    dark.metadata.header.exposure_time = Some(10.0);
    let masters = CalibrationMasters::from_images(
        CalibrationSet {
            dark: Some(dark),
            ..CalibrationSet::default()
        },
        SigmaThreshold::new(5.0),
        &CancelToken::never(),
    )
    .unwrap();
    let mut longer = make_cfa(USize2::new(32, 32), vec![0.1; 32 * 32], CfaType::Mono);
    longer.metadata.header.exposure_time = Some(20.0);
    let longer_path = scratch.path().join("light_longer.fits");
    cfa::save(&longer_path, &longer).unwrap();
    let error = AlignStackConfig::default()
        .calibrate_align_stack_paths(
            CalibratedLights {
                groups: &[LightGroup {
                    paths: &[paths[0].clone(), longer_path.clone()],
                    masters: &masters,
                }],
                cosmic_ray: None,
            },
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .unwrap_err();
    assert!(
        matches!(
            &error,
            AlignStackError::Calibration { path, source }
                if *path == longer_path
                    && matches!(**source, CalibrationError::MasterMismatch { .. })
        ),
        "{error:?}"
    );

    let error = run(&paths[..1], Some(&parametric));
    let AlignStackError::CosmicRay { path, source } = error else {
        panic!("expected the light without an ADC step to be named, got {error:?}");
    };
    assert_eq!(
        (path, source),
        (paths[0].clone(), CosmicRayError::UnknownAdcStep)
    );

    let xtrans = scratch.path().join("xtrans_0.fits");
    let cfa = make_cfa(
        USize2::new(36, 36),
        vec![0.1; 36 * 36],
        CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN)),
    );
    cfa::save(&xtrans, &cfa).expect("write synthetic X-Trans light");
    let error = run(
        &[xtrans.clone(), scratch.path().join("absent.fits")],
        Some(&CosmicRayConfig::default()),
    );
    let AlignStackError::CosmicRay { path, source } = error else {
        panic!("expected the X-Trans light to be refused, got {error:?}");
    };
    assert_eq!((path, source), (xtrans, CosmicRayError::XTransUnsupported));
}

/// Calibrated lights on disk as RGB float FITS cubes, the configuration that reads them, and the
/// decode context it implies.
#[derive(Debug)]
struct LinearLights {
    base: LinearImage,
    paths: Vec<PathBuf>,
    config: AlignStackConfig,
    ingest: IngestConfig,
    ctx: LoadCtx,
}

impl LinearLights {
    /// Three dithered 128 × 128 views of one star field, its channels at 1, 0.8 and 0.6 of it,
    /// written under `scratch`. On 112 × 112 with 30 stars, most found no matching pattern.
    fn write(scratch: &TempDir) -> Self {
        let base = star_field(USize2::new(128, 128), 40, 4242).image;
        let frames = [
            base.clone(),
            shifted(&base, 5.0, -3.0),
            shifted(&base, -4.0, 6.0),
        ];
        let (width, height) = (base.width(), base.height());
        let paths: Vec<PathBuf> = frames
            .iter()
            .enumerate()
            .map(|(idx, frame)| {
                let path = scratch.join(format!("light_{idx}.fits"));
                let planar: Vec<f32> = [1.0f32, 0.8, 0.6]
                    .iter()
                    .flat_map(|&gain| frame.channel(0).pixels().iter().map(move |&v| v * gain))
                    .collect();
                write_fits(
                    &path,
                    FitsImage::new([width, height, 3], planar, Scaling::IDENTITY)
                        .unwrap()
                        .view(),
                    None,
                );
                path
            })
            .collect();
        let mut config = AlignStackConfig::default();
        config.registration.ransac.seed = 0x5EED_0F5E;
        let mut ingest = IngestConfig::default();
        ingest.decode.fits.cube = FitsCubeInterpretation::Rgb;
        ingest.decode.float_scale = FloatScale::Normalized { unit: None };
        let ctx = LoadCtx::new(ingest.decode.clone(), CancelToken::never());
        Self {
            base,
            paths,
            config,
            ingest,
            ctx,
        }
    }
}

/// With `keep_cache` every light of a registered stack is kept on the first run, and reads back bit
/// for bit as its source decodes, metadata and all; the kept lights edited on disk move the next
/// run, which they would not if that run decoded the sources.
#[test]
fn kept_lights_are_read_back_by_the_next_run() {
    let scratch = TempDir::new("lumos_linear_kept");
    let LinearLights {
        base,
        paths,
        config,
        mut ingest,
        ctx,
    } = LinearLights::write(&scratch);
    let width = base.width();
    ingest.keep_cache = true;
    ingest.cache_dir = scratch.join("kept");
    let run = || {
        config
            .align_stack_paths(&paths, &ingest, ProgressMonitor::unattended())
            .unwrap()
    };
    let first = run();
    let decode_cache = DecodeCache::open(&ingest.cache_dir).unwrap();
    for path in &paths {
        let kept_light = decode_cache
            .kept_image::<LinearDecoder>(path, &ctx)
            .expect("the run kept every light");
        let decoded = ctx.linear(path).unwrap();
        for channel in 0..3 {
            assert_eq!(
                bits(kept_light.channel(channel).pixels()),
                bits(decoded.channel(channel).pixels()),
                "{} channel {channel} read back",
                path.display()
            );
        }
        assert_eq!(
            format!("{:?}", kept_light.metadata),
            format!("{:?}", decoded.metadata)
        );
    }
    for path in &paths {
        decode_cache.edit_kept::<LinearDecoder>(path, &ctx, |plane| {
            // A gentle gradient, which no affine norm undoes and no rejection clips.
            for (idx, sample) in plane.iter_mut().enumerate() {
                *sample += 1e-5 * (idx % width) as f32;
            }
        });
    }
    assert_ne!(
        bits(first.product.image.channel(0).pixels()),
        bits(run().product.image.channel(0).pixels()),
        "the edited kept lights are read back"
    );
}

/// A run stopped at the first report of any of its stages, spilled and with a drizzle, is
/// cancelled: no later stage reports, and its cache folder keeps no file.
#[test]
fn a_run_stops_at_the_stage_it_is_cancelled_in() {
    use StackingStage::{Combining, Drizzling, Preparing, Registering};
    const ORDER: [StackingStage; 4] = [Preparing, Registering, Combining, Drizzling];
    let scratch = TempDir::new("lumos_cancelled");
    let lights = LinearLights::write(&scratch);
    for (reference, stopped_in) in [
        (Reference::Auto, Preparing),
        (Reference::Auto, Registering),
        (Reference::Auto, Combining),
        (Reference::Auto, Drizzling),
        (Reference::Idx(0), Preparing),
    ] {
        let name = format!("{reference:?} in {stopped_in:?}");
        let config = AlignStackConfig {
            reference,
            drizzle: Some(DrizzleConfig::default()),
            ..lights.config.clone()
        };
        let ingest = Tier::Spill.ingest(&scratch, &lights.ingest);
        let cancel = CancelToken::new();
        let reported = Arc::new(Mutex::new(Vec::new()));
        let progress = ProgressCallback::new({
            let (cancel, reported) = (cancel.clone(), Arc::clone(&reported));
            move |progress: StackingProgress| {
                reported.lock_unpoisoned().push(progress.stage);
                if progress.stage == stopped_in {
                    cancel.cancel();
                }
            }
        });
        let error = config
            .align_stack_paths(
                &lights.paths,
                &ingest,
                ProgressMonitor::new(progress, cancel),
            )
            .unwrap_err();
        assert!(
            matches!(error, AlignStackError::Cancelled),
            "{name}: {error:?}"
        );
        let place = |stage| ORDER.iter().position(|&known| known == stage).unwrap();
        let last = reported
            .lock_unpoisoned()
            .iter()
            .map(|&stage| place(stage))
            .max();
        assert_eq!(last, Some(place(stopped_in)), "{name}");
        let left = fs::read_dir(&ingest.cache_dir).map_or(0, Iterator::count);
        assert_eq!(left, 0, "{name}");
    }
}

/// A light of its own is the stack, with no star to register by: held, and from a file with it
/// named as the reference, its samples are the master's, bit for bit.
#[test]
fn a_lone_light_needs_no_stars() {
    let scratch = TempDir::new("lumos_lone");
    let mut rng = Rng::seeded(7);
    let desc = PlanarDesc::new((64, 64), ChannelLayout::Mono);
    let noise = (0..64 * 64)
        .map(|_| 0.1 + 0.001 * rng.standard_normal() as f32)
        .collect();
    let light = LinearImage::from_interleaved(desc, noise);
    let config = AlignStackConfig {
        stack: StackConfig::plain(Combine::Mean),
        reference: Reference::Idx(0),
        ..AlignStackConfig::default()
    };
    let ingest = IngestConfig::default();
    let path = write_mono_cfa_light(scratch.path(), 0, &light);
    let found = AlignStackConfig {
        reference: Reference::Auto,
        ..config.clone()
    };
    for result in [
        found.align_stack_images(vec![light.clone()], &ingest, ProgressMonitor::unattended()),
        config.align_stack_paths(&[path], &ingest, ProgressMonitor::unattended()),
    ] {
        let result = result.unwrap();
        assert_eq!((result.stacked_count(), result.reference()), (1, 0));
        assert_eq!(
            bits(result.product.image.channel(0).pixels()),
            bits(light.channel(0).pixels())
        );
    }
}

/// Where a run keeps its frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tier {
    Ram,
    /// On disk, under a memory budget of a byte.
    Spill,
    /// Spilled, with a decode cache that stays.
    Kept,
}

impl Tier {
    /// `ingest` on this tier, under a directory of its own in `scratch`.
    fn ingest(self, scratch: &TempDir, ingest: &IngestConfig) -> IngestConfig {
        IngestConfig {
            memory_override: Some(match self {
                Self::Ram => u64::MAX,
                Self::Spill | Self::Kept => 1,
            }),
            cache_dir: scratch.join(format!("{self:?}")),
            keep_cache: self == Self::Kept,
            ..ingest.clone()
        }
    }
}

/// The lights and the frames a run wrote to its disk.
fn written(result: &AlignStackResult) -> (u64, u64) {
    let memory = &result.product.report.memory;
    (memory.parked_lights, memory.spilled_frames)
}

/// Calibrated lights on disk stack through `AlignStackConfig::align_stack_paths` as they do decoded
/// and held, with the found reference. The spilled two-pass run parks every light and reads back
/// every registered frame.
#[test]
fn calibrated_lights_on_disk_stack_as_held_ones_do_around_the_found_reference() {
    let scratch = TempDir::new("lumos_linear_paths_found");
    let lights = LinearLights::write(&scratch);
    let expected = lights.stack_held();
    lights.assert_files_stack_as(
        &expected,
        &scratch,
        &Reference::Auto,
        &[Tier::Ram, Tier::Spill],
    );
}

/// A spilled run that keeps a decode cache parks each light, the reference among them, in the
/// planes the cache keeps, and writes none for it; and a light the caller holds waits for its
/// registration where the caller put it, though the tier spills.
#[test]
fn a_light_kept_or_held_is_not_written_to_wait() {
    let scratch = TempDir::new("lumos_linear_paths_kept");
    let lights = LinearLights::write(&scratch);
    let expected = lights.stack_held();
    let spilled = lights
        .config
        .align_stack_images(
            lights.held(),
            &Tier::Spill.ingest(&scratch, &lights.ingest),
            ProgressMonitor::unattended(),
        )
        .unwrap();
    assert_eq!(written(&spilled), (0, expected.stacked_count() as u64));
    assert_eq!(spilled.product.report.calibration, None);
    assert_same_stack(&expected, &spilled, "held");
    lights.assert_files_stack_as(&expected, &scratch, &Reference::Auto, &[Tier::Kept]);
}

/// The lights on disk stack as the held ones do with the held run's reference named. The spilled
/// one-pass run parks no light.
#[test]
fn calibrated_lights_on_disk_stack_as_held_ones_do_around_a_named_reference() {
    let scratch = TempDir::new("lumos_linear_paths_named");
    let lights = LinearLights::write(&scratch);
    let expected = lights.stack_held();
    let named = Reference::Idx(expected.reference());
    let tiers = [Tier::Ram, Tier::Spill, Tier::Kept];
    lights.assert_files_stack_as(&expected, &scratch, &named, &tiers);
}

impl LinearLights {
    fn held(&self) -> Vec<LinearImage> {
        self.paths
            .iter()
            .map(|path| self.ctx.linear(path).unwrap())
            .collect()
    }

    /// The resident stack of the lights as the caller holds them, read as RGB, every one
    /// registered.
    fn stack_held(&self) -> AlignStackResult {
        let held = self.held();
        assert_eq!(held[0].channel_count(), 3, "the lights are read as RGB");
        let stacked = self
            .config
            .align_stack_images(held, &self.ingest, ProgressMonitor::unattended())
            .unwrap();
        assert_eq!(stacked.stacked_count(), self.paths.len());
        stacked
    }

    /// `AlignStackConfig::align_stack_paths` around `reference` matches `expected` bit for bit on
    /// each of `tiers`, and writes what the tier and the reference ask it to.
    fn assert_files_stack_as(
        &self,
        expected: &AlignStackResult,
        scratch: &TempDir,
        reference: &Reference,
        tiers: &[Tier],
    ) {
        let registered = expected.stacked_count() as u64;
        for &tier in tiers {
            let config = AlignStackConfig {
                reference: reference.clone(),
                ..self.config.clone()
            };
            let ingest = tier.ingest(scratch, &self.ingest);
            let result = config
                .align_stack_paths(&self.paths, &ingest, ProgressMonitor::unattended())
                .unwrap();
            let expected_writes = match (tier, reference) {
                (Tier::Ram, _) => (0, 0),
                (Tier::Spill, Reference::Auto) => (self.paths.len() as u64, registered),
                (Tier::Spill | Tier::Kept, _) => (0, registered),
            };
            assert_eq!(written(&result), expected_writes, "{tier:?}");
            assert_same_stack(expected, &result, &format!("{tier:?}"));
        }
    }
}

/// Both front ends report the same stages for the same work, so a progress consumer can read the
/// stream without knowing the entry point; the one-pass schedule reports its one pass as the
/// preparing stage alone. This is what `StackingStage::Preparing` is for: the raw path decodes and
/// detects in one pass, the decoded path only detects, and both report that pass once per frame
/// under one name.
#[test]
fn both_front_ends_report_the_same_stages() {
    let scratch = TempDir::new("lumos_stage_parity");
    let base = base_field();
    let frames = [
        base.clone(),
        shifted(&base, 4.0, -3.0),
        shifted(&base, -2.0, 5.0),
    ];

    let stages = |reports: &Mutex<Vec<(StackingStage, usize, usize)>>| {
        let mut seen: Vec<StackingStage> = reports
            .lock_unpoisoned()
            .iter()
            .map(|(stage, ..)| *stage)
            .collect();
        seen.sort_by_key(|stage| format!("{stage:?}"));
        seen.dedup();
        seen
    };
    let recorder = || {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let callback = ProgressCallback::new({
            let reports = Arc::clone(&reports);
            move |progress| {
                reports
                    .lock_unpoisoned()
                    .push((progress.stage, progress.cur, progress.total));
            }
        });
        (reports, callback)
    };

    let mut config = AlignStackConfig::default();
    config.registration.ransac.seed = 0x5EED_0F5E;

    let (raw_reports, raw_progress) = recorder();
    let paths: Vec<PathBuf> = frames
        .iter()
        .enumerate()
        .map(|(idx, frame)| write_mono_cfa_light(scratch.path(), idx, frame))
        .collect();
    config
        .calibrate_align_stack_paths(
            CalibratedLights {
                groups: &[LightGroup {
                    paths: &paths,
                    masters: &CalibrationMasters::default(),
                }],
                cosmic_ray: None,
            },
            &IngestConfig::default(),
            ProgressMonitor::new(raw_progress, CancelToken::never()),
        )
        .expect("raw-path stack");

    let (decoded_reports, decoded_progress) = recorder();
    config
        .align_stack_images(
            frames.to_vec(),
            &IngestConfig::default(),
            ProgressMonitor::new(decoded_progress, CancelToken::never()),
        )
        .expect("decoded-path stack");

    assert_eq!(
        stages(&raw_reports),
        stages(&decoded_reports),
        "the two front ends emitted different stage sets for the same work"
    );
    assert!(
        stages(&raw_reports).contains(&StackingStage::Preparing),
        "neither front end reported the preparing pass"
    );

    // A named reference takes each light through all of it in one pass, reported as that one stage:
    // every light counted once it is parked, the reference among them, and no registration pass.
    let (one_pass_reports, one_pass_progress) = recorder();
    AlignStackConfig {
        reference: Reference::Idx(0),
        ..config
    }
    .calibrate_align_stack_paths(
        CalibratedLights {
            groups: &[LightGroup {
                paths: &paths,
                masters: &CalibrationMasters::default(),
            }],
            cosmic_ray: None,
        },
        &IngestConfig::default(),
        ProgressMonitor::new(one_pass_progress, CancelToken::never()),
    )
    .expect("one-pass stack");
    let mut two_pass = stages(&raw_reports);
    two_pass.retain(|stage| *stage != StackingStage::Registering);
    assert_eq!(stages(&one_pass_reports), two_pass);
    let preparing: Vec<(usize, usize)> = one_pass_reports
        .lock_unpoisoned()
        .iter()
        .filter(|(stage, ..)| *stage == StackingStage::Preparing)
        .map(|&(_, cur, total)| (cur, total))
        .collect();
    assert_eq!(preparing, [(1, 3), (2, 3), (3, 3)]);
}

/// Mono mosaic lights on disk of which two register to nothing, and masters that move no sample.
#[derive(Debug)]
struct MosaicFiles {
    scratch: TempDir,
    paths: Vec<PathBuf>,
    masters: CalibrationMasters,
}

impl MosaicFiles {
    fn write() -> Self {
        let scratch = TempDir::new("lumos_tier_equivalence");
        // Smaller than `base_field`, since the lights are stacked three times.
        let base = star_field(USize2::new(160, 160), 24, 66666).image;

        // Five dithered exposures: five clears `StackConfig`'s default `SmallN::median_below(5)`, so
        // the σ-clipped mean runs and the combine emits a linear-variance plane; without that the
        // comparison would skip one of the four output planes. Two starless frames at non-adjacent
        // indices fail registration on both tiers, so the drop bookkeeping and its ascending order
        // are compared too.
        let desc = base.desc();
        let blank = || LinearImage::from_interleaved(desc, vec![0.1; desc.pixel_count()]);
        let frames = [
            base.clone(),
            shifted(&base, 6.0, -4.0),
            blank(),
            shifted(&base, -5.0, 7.0),
            shifted(&base, 3.0, 9.0),
            blank(),
            shifted(&base, -8.0, -2.0),
        ];
        // Frames 1 and 3 declare a block of pixels null, so both tiers carry a mask from decode to
        // warp: the spill tier has to bring it back from disk for the two stacks to agree.
        let paths = frames
            .into_iter()
            .enumerate()
            .map(|(idx, mut frame)| {
                if idx == 1 || idx == 3 {
                    let width = frame.width();
                    let pixels = frame.channel_mut(0, Edit::KeepsScale).into_pixels();
                    for y in 10..18 {
                        pixels[y * width + 20..y * width + 30].fill(f32::NAN);
                    }
                }
                write_mono_cfa_light(scratch.path(), idx, &frame)
            })
            .collect();
        // A bias of zero, which moves no sample: neither it nor a light states a sensor setting, so
        // the report counts every light as unverified, the two that drop among them.
        let masters = CalibrationMasters::from_images(
            CalibrationSet {
                dark: None,
                flat: None,
                bias: Some(constant_cfa(base.size(), 0.0, CfaType::Mono)),
                flat_dark: None,
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap();
        Self {
            scratch,
            paths,
            masters,
        }
    }

    /// The stack around `reference` on `tier`, which leaves a file where its cache was asked to
    /// stay and nowhere else.
    fn stack(&self, reference: Reference, tier: Tier) -> AlignStackResult {
        let mut config = AlignStackConfig {
            reference,
            ..AlignStackConfig::default()
        };
        config.registration.ransac.seed = 0x5EED_0F5E;
        let ingest = tier.ingest(&self.scratch, &IngestConfig::default());
        let result = config
            .calibrate_align_stack_paths(
                CalibratedLights {
                    groups: &[LightGroup {
                        paths: &self.paths,
                        masters: &self.masters,
                    }],
                    cosmic_ray: None,
                },
                &ingest,
                ProgressMonitor::unattended(),
            )
            .expect("stack the lights");
        let root = &ingest.cache_dir;
        let left = fs::exists(root) && fs::read_dir(root).unwrap().next().is_some();
        assert_eq!(left, tier == Tier::Kept, "{tier:?}");
        assert_eq!(
            result.product.report.calibration,
            Some(CalibrationReport {
                unverified_settings: self.paths.len() as u64,
                inferred_mono_lights: self.paths.len() as u64,
                masters_share: Some(PerColor::Mono(0.0)),
                ..CalibrationReport::default()
            }),
            "{tier:?}"
        );
        result
    }
}

/// The all-RAM and memory-bounded runs must produce the same stack. [`StorageTier`] decides only
/// where a frame lives, so the result has to be bit-identical either way.
///
/// The runs read the same mono-CFA FITS lights and differ only in their tier. RANSAC is seeded,
/// removing the pipeline's only other source of nondeterminism, so any difference is a real
/// divergence.
#[test]
fn ram_and_streaming_tiers_produce_identical_stacks() {
    let lights = MosaicFiles::write();
    let ram = lights.stack(Reference::Auto, Tier::Ram);
    let streaming = lights.stack(Reference::Auto, Tier::Spill);
    // The two budgets straddle the tier boundary, which the report shows by which frames went to
    // disk. The streaming run parks every light before the reference is known, then reads every
    // registered frame back; the RAM run writes nothing.
    assert_eq!(written(&ram), (0, 0));
    let all_parked = (lights.paths.len() as u64, ram.stacked_count() as u64);
    assert_eq!(written(&streaming), all_parked);
    assert_same_stack(&ram, &streaming, "streaming");
    // A decode cache keeps the mosaics, not the lights made of them, so every light is still
    // written to wait for its registration.
    let kept = lights.stack(Reference::Auto, Tier::Kept);
    assert_eq!(written(&kept), all_parked);
    assert_same_stack(&ram, &kept, "streaming, kept");

    assert_eq!(
        ram.dropped().collect::<Vec<_>>(),
        [2, 5],
        "the two starless frames should drop, in ascending index order"
    );
    assert_eq!(
        ram.stacked_count(),
        5,
        "every dithered frame should register against the reference"
    );
    // The master inherits the reference frame's metadata. Distinct per-frame observation times make
    // the comparison non-vacuous; the shared exposure is the stack's own.
    assert!(
        ram.product.image.metadata.header.date_obs.is_some(),
        "per-frame observation time did not survive the FITS round-trip; \
         the metadata comparison would be vacuous"
    );
    assert_eq!(ram.product.image.metadata.header.exposure_time, Some(10.0));
}

/// Naming the reference the automatic choice found takes each light through one pass on both tiers,
/// with the stack of the two passes. The spilled one-pass run writes each light once, warped.
#[test]
fn one_pass_around_a_named_reference_stacks_as_two_do() {
    let lights = MosaicFiles::write();
    let found = lights.stack(Reference::Auto, Tier::Ram);
    let named = Reference::Idx(found.reference());
    for (tier, writes) in [
        (Tier::Ram, (0, 0)),
        (Tier::Spill, (0, found.stacked_count() as u64)),
    ] {
        let one_pass = lights.stack(named.clone(), tier);
        assert_eq!(written(&one_pass), writes, "{tier:?}");
        assert_same_stack(&found, &one_pass, &format!("{tier:?} one-pass"));
    }
}

/// Two runs of the default configuration on the same lights give the same stack, bit for bit.
/// RANSAC's seed is fixed, and nothing downstream depends on the order threads finish in.
#[test]
fn two_default_runs_stack_bit_for_bit() {
    let base = base_field();
    let frames = || {
        vec![
            shifted(&base, 3.0, -2.0),
            base.clone(),
            shifted(&base, -5.0, 4.0),
            shifted(&base, 1.5, 6.5),
        ]
    };
    let run = || {
        AlignStackConfig::default()
            .align_stack_images(
                frames(),
                &IngestConfig::default(),
                ProgressMonitor::unattended(),
            )
            .expect("stack")
    };
    assert_same_stack(&run(), &run(), "second run");
}

/// Two runs stack the same lights against the same reference, bit for bit: every plane, the
/// alignment, the detection funnels and the inherited metadata.
fn assert_same_stack(expected: &AlignStackResult, actual: &AlignStackResult, label: &str) {
    assert_eq!(expected.reference(), actual.reference(), "{label}");
    // `Debug` prints every float in its shortest round-trip form, so equal text is equal bits.
    assert_eq!(
        format!("{:?}", expected.lights()),
        format!("{:?}", actual.lights()),
        "{label}"
    );
    let (expected, actual) = (&expected.product, &actual.product);
    assert_eq!(expected.image.desc(), actual.image.desc(), "{label}");
    for channel in 0..expected.image.channel_count() {
        assert_eq!(
            bits(expected.image.channel(channel).pixels()),
            bits(actual.image.channel(channel).pixels()),
            "{label}: image channel {channel}"
        );
        // A plane the combine emits for one run it emits for the other.
        assert_eq!(
            expected
                .weight
                .as_ref()
                .map(|weight| bits(weight.map.channel(channel))),
            actual
                .weight
                .as_ref()
                .map(|weight| bits(weight.map.channel(channel))),
            "{label}: weight channel {channel}"
        );
        assert_eq!(
            expected
                .inverse_variance
                .as_ref()
                .map(|variance| bits(variance.channel(channel).pixels())),
            actual
                .inverse_variance
                .as_ref()
                .map(|variance| bits(variance.channel(channel).pixels())),
            "{label}: variance channel {channel}"
        );
    }
    assert_eq!(
        expected
            .coverage
            .as_ref()
            .map(|coverage| bits(coverage.to_plane(0, expected.image.desc().size()).pixels())),
        actual
            .coverage
            .as_ref()
            .map(|coverage| bits(coverage.to_plane(0, actual.image.desc().size()).pixels())),
        "{label}: coverage"
    );
    assert_eq!(
        expected.image.metadata.header.date_obs, actual.image.metadata.header.date_obs,
        "{label}: the master inherits another frame's metadata"
    );
}

#[cfg(feature = "real-data")]
#[test]
fn calibrate_align_stack_runs_end_to_end_on_real_lights() {
    use crate::internals::real_data::{self, raw_frames};

    let masters = real_data::calibration_masters();
    let all = raw_frames("Lights");
    let lights = &all[..all.len().min(3)];
    assert!(lights.len() >= 2, "need ≥2 lights to exercise registration");
    let frame = real_data::raw_light(&lights[0]);

    let result = AlignStackConfig::default()
        .calibrate_align_stack_paths(
            CalibratedLights {
                groups: &[LightGroup {
                    paths: lights,
                    masters: &masters,
                }],
                cosmic_ray: None,
            },
            &IngestConfig::default(),
            ProgressMonitor::unattended(),
        )
        .expect("calibrate_align_stack_paths");

    // Three lights of one field a few minutes apart all register, and the stack has a light's
    // geometry and only finite samples.
    assert_eq!(result.dropped().next(), None);
    assert_eq!(result.stacked_count(), lights.len());
    assert_eq!(result.product.image.desc(), frame.desc());
    for channel in 0..frame.channel_count() {
        assert!(
            result
                .product
                .image
                .channel(channel)
                .iter()
                .all(|v| v.is_finite())
        );
    }
    let coverage = result
        .product
        .coverage
        .as_ref()
        .expect("a warped stack measures its coverage")
        .to_plane(0, result.product.image.desc().size());
    // All three frames reach most pixels: the dataset's 3% of warm pixels, repaired before the
    // demosaic, cost each frame its own photosites alone. Measured 96.8% of the pixels; with the
    // repairs' flags grown by the demosaic's reach, all three reached 1 pixel.
    let full = coverage
        .pixels()
        .iter()
        .filter(|&&share| share == 1.0)
        .count();
    assert!(
        full >= coverage.pixels().len() / 100 * 95,
        "all three frames reach {full} of {} pixels",
        coverage.pixels().len()
    );
}

/// A combine failure reaches the caller on one path: a cancel, an empty set and a frame-store
/// failure as the pipeline's own variants, anything else as the combine's.
#[test]
fn combine_failures_arrive_on_one_path() {
    assert!(matches!(
        AlignStackError::from(StackError::Cancelled),
        AlignStackError::Cancelled
    ));
    assert!(matches!(
        AlignStackError::from(StackError::NoFrames),
        AlignStackError::NoFrames
    ));
    assert!(matches!(
        AlignStackError::from(StackError::NoCommonCoverage { idx: 1 }),
        AlignStackError::Stack(StackError::NoCommonCoverage { idx: 1 })
    ));
    assert!(matches!(
        AlignStackError::from(StackError::FrameStore(FrameStoreError::CreateDir {
            path: PathBuf::from("cache"),
            source: ErrorKind::PermissionDenied.into(),
        })),
        AlignStackError::FrameStore(FrameStoreError::CreateDir { .. })
    ));
    assert!(matches!(
        AlignStackError::from(StackError::Admission(AdmissionError::StoredFrameChannels {
            idx: 1,
            expected: 3,
            actual: 1,
        })),
        AlignStackError::Admission(AdmissionError::StoredFrameChannels { idx: 1, .. })
    ));
    assert!(matches!(
        AlignStackError::from(StackError::Config(InvalidConfigField {
            field: "min_survivors",
            expected: "at least 1",
            value: 0.0,
            bound: None,
        })),
        AlignStackError::Config(AlignStackConfigError::Stack(InvalidConfigField {
            field: "min_survivors",
            ..
        }))
    ));
}
