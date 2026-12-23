use std::path::PathBuf;

use common::TempDir;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::error::MasterStackError;
use crate::calibration::master_role::MasterRole;
use crate::calibration::master_stack::MasterStack;
use crate::combine::reducer::sample_quality::SampleQuality;
use crate::combine::rejection::Rejection;
use crate::combine::rejection::gesd_config::GesdConfig;
use crate::combine::rejection::rejection_scale::RejectionScale;
use crate::combine::rejection::sigma_bounds::SigmaBounds;
use crate::combine::rejection::sigma_clip_config::SigmaClipConfig;
use crate::combine::rejection::trim_config::{TrimBounds, TrimConfig};
use crate::combine::rejection::winsorized_clip_config::WinsorizedClipConfig;
use crate::combine::stack_config::internals::combine;
use crate::combine::stack_config::small_n::SmallN;
use crate::combine::stack_config::trail_growth::TrailGrowth;
use crate::combine::stack_config::*;
use crate::drizzle::drizzle_config::DrizzleConfig;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::error::DrizzleError;
use crate::drizzle::registered_pass::RegisteredPass;
use crate::image::linear_image::LinearImage;
use crate::pipeline::align_stack_config::AlignStackConfig;
use crate::pipeline::align_stack_result::AlignStackResult;
use crate::pipeline::calibrated_lights::{CalibratedLights, LightGroup};
use crate::pipeline::error::{AlignStackConfigError, AlignStackError};
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;

/// A pixel of fewer samples than the floor falls back; at and above it, the rejection runs.
#[test]
fn small_n_falls_back_below_min_frames() {
    let floor5 = SmallN::median_below(5);
    assert!(floor5.falls_back(4));
    assert!(!floor5.falls_back(5));
    assert!(!floor5.falls_back(50));
}

/// Every method preset's rejection and small-stack fallback, and nothing else: the policy around
/// it is the role's. Sigma clip falls back to the median below 5 frames, GESD below 15, Winsorized
/// and trim, which clip once about every sample or measure no spread, below 4, and a clip by the
/// CCD model, which estimates nothing, never.
#[test]
fn method_presets_set_the_method_alone() {
    let of_three = Some(SmallN::median_below(4));
    let ccd = Rejection::SigmaClip(SigmaClipConfig {
        scale: RejectionScale::CcdModel,
        ..SigmaClipConfig::DEFAULT
    });
    for (name, combine, rejection, small_n) in [
        (
            "sigma clipped",
            Combine::sigma_clip(2.0),
            Rejection::sigma_clip(2.0),
            Some(SmallN::median_below(5)),
        ),
        ("ccd", Combine::rejected(ccd), ccd, None),
        (
            "winsorized",
            Combine::winsorized(2.0),
            Rejection::winsorized(2.0),
            of_three,
        ),
        ("trim", Combine::trim(15.0), Rejection::trim(15.0), of_three),
        (
            "gesd",
            Combine::gesd(),
            Rejection::gesd(),
            Some(SmallN::median_below(15)),
        ),
    ] {
        assert_eq!(
            combine,
            Combine::RejectedMean {
                rejection,
                small_n,
                trails: None,
            },
            "{name}"
        );
        assert_eq!(rejection.small_n(), small_n, "{name}");
    }
}

/// Every role preset's combine, weighting and normalization.
#[test]
fn role_presets_set_the_policy_of_their_frames() {
    for (name, config, combine, weighting, normalization) in [
        (
            "light",
            StackConfig::light(),
            Combine::sigma_clip(3.0),
            Weighting::Noise,
            Normalization::Global,
        ),
        (
            "bias or dark",
            StackConfig::bias_or_dark(),
            Combine::winsorized(3.0),
            Weighting::Equal,
            Normalization::None,
        ),
        (
            "flat",
            StackConfig::flat(),
            Combine::winsorized(3.0),
            Weighting::Equal,
            Normalization::Multiplicative,
        ),
    ] {
        assert_eq!(config.combine, combine, "{name}");
        assert_eq!(config.weighting, weighting, "{name}");
        assert_eq!(config.normalization, normalization, "{name}");
        assert_eq!(config.quality, QualityPlanes::STANDARD, "{name}");
        assert_eq!(config.min_survivors, DEFAULT_MIN_SURVIVORS, "{name}");
    }
    assert_eq!(AlignStackConfig::default().stack, StackConfig::light());
}

#[test]
fn validate_valid_config() {
    let config = StackConfig {
        combine: Combine::sigma_clip(2.5),
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    assert!(Combiner::checked(config).is_ok());
}

#[test]
fn validate_invalid_config_returns_exact_errors() {
    // Each case: the config, and the field its rejection must name with the value it carries.
    let range_checks = [
        (
            StackConfig {
                combine: Combine::sigma_clip(-1.0),
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "sigma.low",
            -1.0,
        ),
        (
            StackConfig {
                min_survivors: 0,
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "min_survivors",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::SigmaClip(SigmaClipConfig {
                        sigma: SigmaBounds::asymmetric(2.0, f32::INFINITY),
                        max_iterations: 3,
                        ..SigmaClipConfig::DEFAULT
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "sigma.high",
            f64::INFINITY,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::SigmaClip(SigmaClipConfig {
                        sigma: SigmaBounds::symmetric(2.0),
                        max_iterations: 0,
                        ..SigmaClipConfig::DEFAULT
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "max_iterations",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::Winsorized(WinsorizedClipConfig {
                        sigma: SigmaBounds::symmetric(0.0),
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "sigma.low",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::trim(60.0),
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "percent.low",
            60.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::Trim(TrimConfig {
                        percent: TrimBounds::asymmetric(10.0, 60.0),
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "percent.high",
            60.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::Trim(TrimConfig {
                        percent: TrimBounds::symmetric(50.0),
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "percent.low + percent.high",
            100.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::Gesd(GesdConfig {
                        alpha: 1.0,
                        outliers_percent: 30.0,
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "alpha",
            1.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::Gesd(GesdConfig {
                        alpha: 0.0,
                        outliers_percent: 30.0,
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "alpha",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::Gesd(GesdConfig {
                        outliers_percent: 0.0,
                        ..GesdConfig::DEFAULT
                    }),
                    small_n: Some(SmallN::median_below(5)),
                    trails: None,
                },
                weighting: Weighting::Equal,
                normalization: Normalization::None,
                ..StackConfig::light()
            },
            "outliers_percent",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::rejected(Rejection::SigmaClip(SigmaClipConfig {
                    structure: -0.5,
                    ..SigmaClipConfig::DEFAULT
                })),
                ..StackConfig::light()
            },
            "structure",
            -0.5,
        ),
        (
            StackConfig {
                combine: Combine::rejected(Rejection::SigmaClip(SigmaClipConfig {
                    structure: f32::INFINITY,
                    ..SigmaClipConfig::DEFAULT
                })),
                ..StackConfig::light()
            },
            "structure",
            f64::INFINITY,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::sigma_clip(3.0),
                    small_n: None,
                    trails: Some(TrailGrowth {
                        min_length_px: 0,
                        grow_px: 3,
                    }),
                },
                ..StackConfig::light()
            },
            "trails.min_length_px",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::sigma_clip(3.0),
                    small_n: None,
                    trails: Some(TrailGrowth {
                        min_length_px: 40,
                        grow_px: 0,
                    }),
                },
                ..StackConfig::light()
            },
            "trails.grow_px",
            0.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::sigma_clip(3.0),
                    small_n: None,
                    trails: Some(TrailGrowth {
                        min_length_px: 40,
                        grow_px: 64,
                    }),
                },
                ..StackConfig::light()
            },
            "trails.grow_px",
            64.0,
        ),
        // A trim cuts the highest samples of every pixel.
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::trim(10.0),
                    small_n: None,
                    trails: Some(TrailGrowth {
                        min_length_px: 40,
                        grow_px: 3,
                    }),
                },
                ..StackConfig::light()
            },
            "trails.min_length_px",
            40.0,
        ),
        // A floor of 1 falls back at no pixel, a second spelling of none; one past 33 is past
        // the median's tabled variance.
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::sigma_clip(2.5),
                    small_n: Some(SmallN::median_below(1)),
                    trails: None,
                },
                ..StackConfig::light()
            },
            "small_n.min_frames",
            1.0,
        ),
        (
            StackConfig {
                combine: Combine::RejectedMean {
                    rejection: Rejection::sigma_clip(2.5),
                    small_n: Some(SmallN::median_below(34)),
                    trails: None,
                },
                ..StackConfig::light()
            },
            "small_n.min_frames",
            34.0,
        ),
    ];
    for (config, field, value) in range_checks {
        let invalid = Combiner::checked(config).unwrap_err();
        assert_eq!((invalid.field, invalid.value), (field, value));
    }
}

/// A median drops the inverse variance and the dispersion, any mean keeps every plane asked for,
/// and the reducer measures a pixel's quality exactly when one of weight, inverse variance and
/// dispersion is asked for: coverage is written by the gather, not the reducer.
#[test]
fn quality_plane_request_drops_variance_for_a_non_linear_combine() {
    let median = Combine::Median;
    assert_eq!(
        median.planes(QualityPlanes::ALL),
        median.planes(QualityPlanes::STANDARD),
        "a reducer that is not a weighted mean reports no variance factor and no dispersion"
    );
    assert_eq!(
        median.planes(QualityPlanes::ALL),
        QualityPlanes {
            inverse_variance: false,
            dispersion: false,
            ..QualityPlanes::ALL
        },
    );
    for mean in [Combine::Mean, Combine::sigma_clip(2.5)] {
        assert_eq!(mean.planes(QualityPlanes::ALL), QualityPlanes::ALL);
        assert_eq!(
            mean.planes(QualityPlanes::IMAGE_ONLY),
            QualityPlanes::IMAGE_ONLY,
            "a method never adds a plane the caller declined"
        );
    }

    assert_eq!(
        SampleQuality::of(QualityPlanes::IMAGE_ONLY),
        SampleQuality::ValueOnly
    );
    assert_eq!(
        SampleQuality::of(QualityPlanes {
            coverage: true,
            ..QualityPlanes::IMAGE_ONLY
        }),
        SampleQuality::ValueOnly
    );
    for planes in [
        QualityPlanes {
            weight: true,
            ..QualityPlanes::IMAGE_ONLY
        },
        QualityPlanes {
            inverse_variance: true,
            ..QualityPlanes::IMAGE_ONLY
        },
        QualityPlanes {
            dispersion: true,
            ..QualityPlanes::IMAGE_ONLY
        },
    ] {
        assert_eq!(
            SampleQuality::of(planes),
            SampleQuality::Measured,
            "{planes:?}"
        );
    }
}

#[test]
fn stack_nonexistent_file() {
    let paths = vec![PathBuf::from("/nonexistent/image.fits")];
    let result = (StackConfig {
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    })
    .stack_paths(
        &paths,
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    );
    assert!(matches!(result.unwrap_err(), StackError::ImageLoad(_)));
}

#[test]
fn stack_images_in_memory_mean() {
    let desc = PlanarDesc::new((4, 4), ChannelLayout::Mono);
    let images = vec![
        LinearImage::from_interleaved(desc, vec![10.0; 16]),
        LinearImage::from_interleaved(desc, vec![20.0; 16]),
        LinearImage::from_interleaved(desc, vec![30.0; 16]),
    ];
    let config = StackConfig {
        combine: Combine::Mean,
        weighting: Weighting::Equal,
        normalization: Normalization::None,
        ..StackConfig::light()
    };
    let frames = images.into_iter().map(StackFrame::from).collect();
    let result = combine(frames, &config).unwrap().image;
    assert_eq!(result.channel_count(), 1);
    assert_eq!(result.channel(0).pixels(), &[20.0; 16]);
}

#[test]
fn disk_backed_stack_combines_via_mmap() {
    // Force the disk tier (1-byte memory budget): mean(10, 20, 30) = 20 at every pixel.
    let temp_dir = TempDir::new("lumos_disk_stack_combine_test");

    let desc = PlanarDesc::new((4, 4), ChannelLayout::Mono);
    let mut paths = Vec::new();
    for (i, &v) in [10.0f32, 20.0, 30.0].iter().enumerate() {
        let image = LinearImage::from_interleaved(desc, vec![v; 16]);
        let path = temp_dir.join(format!("frame{i}.tiff"));
        image.write_raster(&path).unwrap();
        paths.push(path);
    }

    let config = StackConfig {
        combine: Combine::Mean,
        normalization: Normalization::None,
        weighting: Weighting::Equal,
        ..StackConfig::light()
    };
    let ingest = IngestConfig {
        memory_override: Some(1), // forces disk-backed (mmap) storage
        ..IngestConfig::with_cache_dir(temp_dir.join("cache"))
    };
    let result = config
        .stack_paths(&paths, &ingest, ProgressMonitor::unattended())
        .unwrap()
        .image;
    assert_eq!(result.channel(0).pixels(), &[20.0; 16]);
}

/// No frames, and a setting outside its range, are refused alike by every entry that combines: with
/// the same error, and before a frame is read, as the path here names no file.
#[test]
fn every_entry_refuses_no_frames_and_an_invalid_setting_first() {
    let missing = Path::new("/nonexistent/image.fits");
    let ingest = IngestConfig::default();
    let monitor = ProgressMonitor::unattended;
    let image =
        || LinearImage::from_interleaved(PlanarDesc::new((1, 1), ChannelLayout::Mono), vec![1.0]);
    let warp = || WarpTransform::from(Transform::identity());
    let refusals = |stack: StackConfig, count: usize| -> [(&str, StackError); 9] {
        let paths = vec![missing; count];
        let images = || vec![image(); count];
        let drizzle = DrizzleConfig::default();
        let pass = RegisteredPass {
            stack,
            ..RegisteredPass::default()
        };
        let align = AlignStackConfig {
            stack,
            ..AlignStackConfig::default()
        };
        let drizzled = |refused: Result<StackProduct, DrizzleError>| match refused {
            Err(DrizzleError::Stack(error)) => error,
            other => panic!("a stack refusal, not {other:?}"),
        };
        let aligned = |refused: Result<AlignStackResult, AlignStackError>| match refused {
            Err(AlignStackError::NoFrames) => StackError::NoFrames,
            Err(AlignStackError::Config(AlignStackConfigError::Stack(invalid))) => {
                StackError::Config(invalid)
            }
            other => panic!("a stack refusal, not {other:?}"),
        };
        let path_frames = || {
            paths
                .iter()
                .map(|&path| DrizzleFrame::new(path, warp()))
                .collect()
        };
        let frames = images().into_iter().map(StackFrame::from).collect();
        [
            (
                "stack_paths",
                stack.stack_paths(&paths, &ingest, monitor()).unwrap_err(),
            ),
            (
                "stack_images",
                stack.stack_images(frames, monitor()).unwrap_err(),
            ),
            (
                "master_stack",
                match (MasterStack {
                    paths: &paths,
                    role: MasterRole::Dark,
                    config: stack,
                    ingest: &ingest,
                    subtract: &[],
                })
                .run(monitor())
                {
                    Err(MasterStackError::Stack(error)) => error,
                    other => panic!("a stack refusal, not {other:?}"),
                },
            ),
            (
                "drizzle_paths",
                drizzled(drizzle.drizzle_paths(path_frames(), &pass, &ingest, monitor())),
            ),
            (
                "drizzle_cfa_paths",
                drizzled(drizzle.drizzle_cfa_paths(path_frames(), &pass, &ingest, monitor())),
            ),
            (
                "drizzle_images",
                drizzled(
                    drizzle.drizzle_images(
                        images()
                            .into_iter()
                            .map(|image| DrizzleFrame::new(image, warp()))
                            .collect(),
                        &pass,
                        &ingest,
                        monitor(),
                    ),
                ),
            ),
            (
                "align_stack_paths",
                aligned(align.align_stack_paths(&paths, &ingest, monitor())),
            ),
            (
                "align_stack_images",
                aligned(align.align_stack_images(images(), &ingest, monitor())),
            ),
            (
                "calibrate_align_stack_paths",
                aligned(align.calibrate_align_stack_paths(
                    CalibratedLights {
                        groups: &[LightGroup {
                            paths: &paths,
                            masters: &CalibrationMasters::default(),
                        }],
                        cosmic_ray: None,
                    },
                    &ingest,
                    monitor(),
                )),
            ),
        ]
    };
    let invalid = StackConfig {
        combine: Combine::sigma_clip(-1.0),
        ..StackConfig::light()
    };
    for config in [StackConfig::light(), invalid] {
        for (entry, error) in refusals(config, 0) {
            assert!(matches!(error, StackError::NoFrames), "{entry}: {error:?}");
        }
    }
    for (entry, error) in refusals(invalid, 2) {
        assert!(
            matches!(
                &error,
                StackError::Config(invalid) if invalid.field == "sigma.low" && invalid.value == -1.0
            ),
            "{entry}: {error:?}"
        );
    }
}
