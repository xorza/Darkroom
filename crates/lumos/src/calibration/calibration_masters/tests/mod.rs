mod dark_scale;
#[cfg(feature = "real-data")]
mod real_data;
mod synthetic;

use std::io::Cursor;
use std::path::PathBuf;

use common::{Buffer2, CancelToken, TempDir, USize2};
use fits_well::FitsReader;
use glam::USizeVec2;

use crate::calibration::calibration_component::CalibrationComponent;
use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_masters::MasterParts;
use crate::calibration::calibration_masters::additive::Additive;
use crate::calibration::calibration_outcome::{CalibrationOutcome, DarkOutcome};
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::dark_scale::{DarkScale, DarkScaleSource};
use crate::calibration::defect_map::defect_summary::{ColorDefects, DefectSummary};
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::defect_map::{DefectMap, HotPixels};
use crate::calibration::error::{CalibrationError, MasterMismatch};
use crate::calibration::master_build::MastersConfig;
use crate::calibration::master_role::MasterRole;
use crate::calibration::prepared_flat::PreparedFlat;
use crate::calibration::subtraction::SubtractionTarget;
use crate::combine::stack_config::StackConfig;
use crate::frame::capture_condition::CaptureCondition;
use crate::frame::error::SettingMismatch;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_color::CfaColor;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::cfa::per_color::PerColor;
use crate::image::cfa::xtrans_pattern::XTransPattern;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::derived_facts::DerivedFacts;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RowOrder, SourceProvenance,
};
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::image::metadata::temperature_difference::TemperatureDifference;
use crate::image::metadata::temperature_source::TemperatureSource;
use crate::ingest::ingest_config::IngestConfig;
use crate::internals::assertions::assert_close;
use crate::internals::cfa::{XTRANS_PATTERN, cfa_from_plane, constant_cfa, make_cfa};
use crate::io::fits::cfa;
use crate::io::load_ctx::LoadCtx;
use crate::noise::QUANTIZATION_SIGMA_PER_STEP;
use crate::progress::progress_monitor::ProgressMonitor;

fn bundle(images: CalibrationSet<Option<CfaImage>>) -> CalibrationMasters {
    CalibrationMasters::from_images(images, SigmaThreshold::DEFAULT, &CancelToken::never()).unwrap()
}

#[test]
fn calibrating_a_calibrated_light_is_refused() {
    // A second calibrate() would subtract the dark / divide the flat twice. The record can come
    // from the file (`LUMCALB`, `LUMCALD`, `LUMCALF`), so it is refused as input.
    let mut images = CalibrationSet::default();
    *images.get_mut(MasterRole::Dark) = Some(constant_cfa(USize2::new(4, 4), 0.125, CfaType::Mono));
    let masters =
        CalibrationMasters::from_images(images, SigmaThreshold::new(5.0), &CancelToken::never())
            .unwrap();
    let mut light = constant_cfa(USize2::new(4, 4), 0.5, CfaType::Mono);
    masters.calibrate(&mut light).unwrap();
    // The dark still holds the bias, so the light lost both additive parts.
    assert_eq!(
        light.metadata.derived.calibration(),
        CalibrationState::ADDITIVE
    );
    assert_eq!(light.data().pixels(), &[0.375; 16]);
    assert_eq!(
        masters.calibrate(&mut light),
        Err(CalibrationError::AlreadyCalibrated)
    );
    assert_eq!(light.data().pixels(), &[0.375; 16]);
}

/// A flat whose subtracted mean is not positive (a dark given as the flat, or a subtractor above
/// its level) is refused at build, per color for a CFA flat.
#[test]
fn a_flat_with_no_positive_mean_is_refused() {
    for (cfa_type, flat, subtractor, color) in [
        (CfaType::Mono, 0.0f32, None, None),
        (CfaType::Mono, 0.25, Some(0.5f32), None),
        (
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            0.25,
            Some(0.5),
            Some(CfaColor::Red),
        ),
    ] {
        let mut images = CalibrationSet::default();
        *images.get_mut(MasterRole::Flat) = Some(constant_cfa(USize2::new(4, 4), flat, cfa_type));
        *images.get_mut(MasterRole::FlatDark) =
            subtractor.map(|level| constant_cfa(USize2::new(4, 4), level, cfa_type));
        assert!(
            matches!(
                CalibrationMasters::from_images(images, SigmaThreshold::new(5.0), &CancelToken::never()),
                Err(CalibrationError::NonPositiveFlat { color: c }) if c == color
            ),
            "{cfa_type:?} flat {flat} minus {subtractor:?}"
        );
    }
}

/// A bundle whose masters span two sensor patterns is refused at assembly: the flat-dark is
/// subtracted from the flat pixel for pixel before any light is there to compare with.
#[test]
fn a_bundle_spanning_two_patterns_is_refused() {
    let images = CalibrationSet {
        flat: Some(constant_cfa(
            USize2::new(2, 2),
            0.5,
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        )),
        flat_dark: Some(constant_cfa(
            USize2::new(2, 2),
            0.1,
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr)),
        )),
        ..CalibrationSet::default()
    };
    assert!(matches!(
        CalibrationMasters::from_images(images, SigmaThreshold::DEFAULT, &CancelToken::never()),
        Err(CalibrationError::CfaPatternMismatch {
            component: MasterRole::FlatDark,
            expected: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            master: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr)),
        })
    ));
}

/// A master stored from the other end than the light, or than the masters it lines up with, is
/// refused, in place of being subtracted upside down. One that states no order cannot be told, so
/// it is taken, and its own file states none either.
#[test]
fn a_master_stored_upside_down_is_refused() {
    let frame = |level, row_order| {
        let mut frame = constant_cfa(USize2::new(2, 2), level, CfaType::Mono);
        let provenance = ImageProvenance {
            source: SourceProvenance::CameraRaw,
            color: ColorProvenance::Monochrome,
            clipped: false,
            demosaic: DemosaicProvenance::None,
            row_order,
        };
        frame.metadata.derived.set_provenance(Some(provenance));
        frame
    };
    let (top_down, bottom_up) = (Some(RowOrder::TopDown), Some(RowOrder::BottomUp));
    let masters = |bias: Option<CfaImage>, dark| {
        CalibrationMasters::from_images(
            CalibrationSet {
                bias,
                dark: Some(dark),
                ..CalibrationSet::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
    };
    let dark = masters(None, frame(0.1, bottom_up)).unwrap();
    assert_eq!(
        dark.calibrate(&mut frame(0.5, top_down)),
        Err(CalibrationError::RowOrderMismatch {
            component: MasterRole::Dark,
            expected: RowOrder::TopDown,
            master: RowOrder::BottomUp,
        })
    );
    assert!(dark.calibrate(&mut frame(0.5, bottom_up)).is_ok());

    // The dark comes first in a set, and in a bundle.
    let mismatch = CalibrationError::RowOrderMismatch {
        component: MasterRole::Bias,
        expected: RowOrder::BottomUp,
        master: RowOrder::TopDown,
    };
    let refused = masters(Some(frame(0.05, top_down)), frame(0.1, bottom_up));
    assert_eq!(refused.unwrap_err(), mismatch);
    let mut thermal = frame(0.1, bottom_up);
    thermal
        .metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    let refused = CalibrationMasters::assemble(MasterParts {
        additive: Additive::BiasAndThermal {
            bias: frame(0.05, top_down),
            thermal,
        },
        flat: None,
        defect_map: None,
    });
    assert_eq!(refused.unwrap_err(), mismatch);

    let silent = frame(0.1, None);
    let mut file = Cursor::new(Vec::new());
    cfa::write(&silent, &mut file).unwrap();
    let file = file.into_inner();
    let reader = FitsReader::from_bytes(&file).unwrap();
    assert!(!reader.hdus()[0].header.contains("ROWORDER").unwrap());
    let silent = masters(None, silent).unwrap();
    for order in [top_down, bottom_up] {
        let mut light = frame(0.5, order);
        assert!(silent.calibrate(&mut light).is_ok(), "{order:?}");
        assert_eq!(light.data().pixels(), [0.4; 4], "{order:?}");
    }
}

/// A dark whose files name no pattern takes the one its flat names: its hot pixel at (1, 0) is a
/// green one of an RGGB sensor. Alone it is of a mono one.
#[test]
fn a_patternless_dark_is_searched_by_the_pattern_of_its_set() {
    let size = USize2::new(64, 64);
    let mut dark = constant_cfa(size, 0.01, CfaType::Mono);
    dark.data_mut()[(1, 0)] = 0.5;
    dark.metadata.derived.mark_pattern_inferred();
    let flat = constant_cfa(
        size,
        0.5,
        CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
    );
    for (flat, hot) in [(Some(flat), &[0, 1, 0][..]), (None, &[1])] {
        let masters = bundle(CalibrationSet {
            dark: Some(dark.clone()),
            flat,
            ..Default::default()
        });
        let colors = masters.defect_summary().unwrap().colors;
        let found: Vec<usize> = colors.as_slice().iter().map(|color| color.hot).collect();
        assert_eq!(found, hot);
    }
}

/// What a calibration states of patterns nobody named: a light taken as mono, and a mosaic light
/// whose bias or dark is of such files, which takes the light's pattern. A mono light has no
/// pattern to give, and masters that name theirs are neither.
#[test]
fn a_calibration_states_the_patterns_nobody_named() {
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let image = |value: f32, cfa_type: CfaType, inferred: bool| {
        let mut image = constant_cfa(USize2::new(2, 2), value, cfa_type);
        if inferred {
            image.metadata.derived.mark_pattern_inferred();
        }
        image
    };
    for role in [MasterRole::Bias, MasterRole::Dark] {
        for (light, master, stated) in [
            ((rggb, false), (CfaType::Mono, true), [false, true]),
            ((rggb, false), (rggb, false), [false, false]),
            ((CfaType::Mono, true), (CfaType::Mono, true), [true, false]),
            ((CfaType::Mono, true), (CfaType::Mono, false), [true, false]),
            (
                (CfaType::Mono, false),
                (CfaType::Mono, true),
                [false, false],
            ),
        ] {
            let mut images = CalibrationSet::default();
            *images.get_mut(role) = Some(image(0.125, master.0, master.1));
            let mut light_image = image(0.5, light.0, light.1);
            let outcome = bundle(images).calibrate(&mut light_image).unwrap();
            assert_eq!(
                [outcome.pattern_inferred, outcome.patternless_master],
                stated,
                "{role}: {light:?} under {master:?}"
            );
            assert_eq!(light_image.data().pixels(), &[0.375; 4]);
        }
    }
}

fn masters_with_component(role: MasterRole, cfa_type: CfaType) -> CalibrationMasters {
    masters_with_sized_component(role, cfa_type, USize2::new(2, 2))
}

fn masters_with_sized_component(
    role: MasterRole,
    cfa_type: CfaType,
    size: USize2,
) -> CalibrationMasters {
    let master = constant_cfa(size, 1.0, cfa_type);
    let mut images = CalibrationSet::default();
    *images.get_mut(role) = Some(master);
    bundle(images)
}

#[test]
fn calibrate_rejects_mismatched_cfa_before_mutation() {
    #[derive(Debug)]
    struct Case {
        role: MasterRole,
        light: CfaType,
        master: CfaType,
        expected: CalibrationError,
    }

    // The same layout one row down is a different X-Trans phase.
    let xtrans_a = CfaType::Mosaic(Mosaic::XTrans(XTRANS_PATTERN));
    let mut shifted = XTRANS_PATTERN.rows();
    shifted.rotate_left(1);
    let xtrans_b = CfaType::Mosaic(Mosaic::XTrans(XTransPattern::new(shifted)));
    let cases = [
        Case {
            role: MasterRole::Dark,
            light: CfaType::Mono,
            master: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            expected: CalibrationError::CfaPatternMismatch {
                component: MasterRole::Dark,
                expected: CfaType::Mono,
                master: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            },
        },
        Case {
            role: MasterRole::Flat,
            light: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            master: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr)),
            expected: CalibrationError::CfaPatternMismatch {
                component: MasterRole::Flat,
                expected: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
                master: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Bggr)),
            },
        },
        Case {
            role: MasterRole::Bias,
            light: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
            master: xtrans_a,
            expected: CalibrationError::CfaPatternMismatch {
                component: MasterRole::Bias,
                expected: CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
                master: xtrans_a,
            },
        },
        Case {
            role: MasterRole::Dark,
            light: xtrans_a,
            master: xtrans_b,
            expected: CalibrationError::CfaPatternMismatch {
                component: MasterRole::Dark,
                expected: xtrans_a,
                master: xtrans_b,
            },
        },
    ];

    for case in cases {
        let masters = masters_with_component(case.role, case.master);
        let mut light = constant_cfa(USize2::new(2, 2), 0.5, case.light);
        let original_data = light.data().to_vec();

        assert_eq!(masters.calibrate(&mut light), Err(case.expected));
        assert_eq!(light.data().pixels(), original_data);
        assert_eq!(light.metadata.derived.calibration(), CalibrationState::NONE);
    }

    // A master whose pattern matches but whose extent does not is bad input too: unchecked, the
    // pass would index past it. Each role a bundle keeps is applied by a different operation.
    for component in [MasterRole::Dark, MasterRole::Flat, MasterRole::Bias] {
        let masters = masters_with_sized_component(component, CfaType::Mono, USize2::new(4, 4));
        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        let original_data = light.data().to_vec();

        assert_eq!(
            masters.calibrate(&mut light),
            Err(CalibrationError::SizeMismatch {
                component: component.into(),
                expected: USize2::new(2, 2),
                master: USize2::new(4, 4),
            })
        );
        assert_eq!(light.data().pixels(), original_data);
        assert_eq!(light.metadata.derived.calibration(), CalibrationState::NONE);
    }

    // A master of another camera is refused when both name theirs.
    let named = |instrument: Option<&str>| {
        let mut master = constant_cfa(USize2::new(2, 2), 0.1, CfaType::Mono);
        master.metadata.header.instrument = instrument.map(str::to_owned);
        bundle(CalibrationSet {
            bias: Some(master),
            ..CalibrationSet::default()
        })
    };
    let light = |instrument: Option<&str>| {
        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light.metadata.header.instrument = instrument.map(str::to_owned);
        light
    };
    let mut other = light(Some("Canon EOS 600D"));
    assert_eq!(
        named(Some("Canon EOS 6D")).calibrate(&mut other),
        Err(CalibrationError::InstrumentMismatch {
            component: MasterRole::Bias,
            light: "Canon EOS 600D".to_owned(),
            master: "Canon EOS 6D".to_owned(),
        })
    );
    assert_eq!(other.metadata.derived.calibration(), CalibrationState::NONE);
    for (master, frame) in [
        (Some("Canon EOS 6D"), Some("Canon EOS 6D")),
        (None, Some("Canon EOS 6D")),
        (Some("Canon EOS 6D"), None),
    ] {
        assert!(
            named(master).calibrate(&mut light(frame)).is_ok(),
            "master {master:?}, light {frame:?}"
        );
    }

    // A master on another declared span converts by the exact ratio of the spans. The light
    // reads 0.5; the dark or bias reads 0.25 on a span four times the light's, so it is worth
    // 0.25 × 4 = 1.0 and leaves −0.5. The flat divides a normalized copy of itself, so its span
    // cancels.
    for (component, expected) in [
        (MasterRole::Dark, -0.5f32),
        (MasterRole::Bias, -0.5),
        (MasterRole::Flat, 0.5),
    ] {
        let mut master = constant_cfa(USize2::new(2, 2), 0.25, CfaType::Mono);
        master
            .metadata
            .derived
            .set_domain(Some(raw_domain(65_532.0)));
        let mut images = CalibrationSet::default();
        *images.get_mut(component) = Some(master);
        let masters = bundle(images);

        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light
            .metadata
            .derived
            .set_domain(Some(raw_domain(16_383.0)));
        assert_eq!(
            masters.calibrate(&mut light).map(drop),
            Ok(()),
            "{component:?}"
        );
        assert_eq!(light.data().pixels(), &[expected; 4], "{component:?}");
    }

    // A span the decoder had to assume cannot be converted: a `[0, 1]` master against a light on
    // another span would remove ~0.01 from ~3000 and mark the light calibrated.
    for component in [MasterRole::Dark, MasterRole::Bias] {
        let mut master = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        master
            .metadata
            .derived
            .set_domain(Some(fits_domain(1.0, None, ScaleOrigin::Assumed)));
        let mut images = CalibrationSet::default();
        *images.get_mut(component) = Some(master);
        let masters = bundle(images);

        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light
            .metadata
            .derived
            .set_domain(Some(raw_domain(16_383.0)));
        let original_data = light.data().to_vec();

        assert_eq!(
            masters.calibrate(&mut light),
            Err(CalibrationError::SampleDomainMismatch {
                component,
                target: SubtractionTarget::Light,
                frame: raw_domain(16_383.0),
                master: fits_domain(1.0, None, ScaleOrigin::Assumed),
            })
        );
        assert_eq!(light.data().pixels(), original_data);
        assert_eq!(light.metadata.derived.calibration(), CalibrationState::NONE);
    }

    // A master and a light on one span whose BUNIT names different quantities are refused too.
    {
        let mut master = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        master.metadata.derived.set_domain(Some(fits_domain(
            1.0,
            Some("count/s"),
            ScaleOrigin::Declared,
        )));
        let mut images = CalibrationSet::default();
        *images.get_mut(MasterRole::Dark) = Some(master);
        let masters = bundle(images);

        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light.metadata.derived.set_domain(Some(fits_domain(
            1.0,
            Some("Jy/beam"),
            ScaleOrigin::Declared,
        )));
        let original_data = light.data().to_vec();

        assert_eq!(
            masters.calibrate(&mut light),
            Err(CalibrationError::SampleDomainMismatch {
                component: MasterRole::Dark,
                target: SubtractionTarget::Light,
                frame: fits_domain(1.0, Some("Jy/beam"), ScaleOrigin::Declared),
                master: fits_domain(1.0, Some("count/s"), ScaleOrigin::Declared),
            })
        );
        assert_eq!(light.data().pixels(), original_data);
        assert_eq!(light.metadata.derived.calibration(), CalibrationState::NONE);

        // A master that states no unit is "cannot tell", not a disagreement.
        let mut master = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        master
            .metadata
            .derived
            .set_domain(Some(fits_domain(1.0, None, ScaleOrigin::Declared)));
        let mut images = CalibrationSet::default();
        *images.get_mut(MasterRole::Dark) = Some(master);
        let masters = bundle(images);
        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light.metadata.derived.set_domain(Some(fits_domain(
            1.0,
            Some("Jy/beam"),
            ScaleOrigin::Declared,
        )));
        assert_eq!(masters.calibrate(&mut light).map(drop), Ok(()));
    }

    // A set that does match still calibrates. The dark also carries a defect map detected at its
    // own size, which the same pass checks against the light.
    let masters = masters_with_sized_component(MasterRole::Dark, CfaType::Mono, USize2::new(4, 4));
    let mut light = constant_cfa(USize2::new(4, 4), 0.5, CfaType::Mono);
    assert_eq!(masters.calibrate(&mut light).map(drop), Ok(()));

    // Matching spans pass, and so does a pair where only one side declares one: an undeclared
    // span is "cannot tell".
    for (light_span, master_span) in [
        (Some(65_535.0), Some(65_535.0)),
        (Some(65_535.0), None),
        (None, Some(65_535.0)),
        (None, None),
    ] {
        let mut master = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        master
            .metadata
            .derived
            .set_domain(master_span.map(raw_domain));
        let mut images = CalibrationSet::default();
        *images.get_mut(MasterRole::Dark) = Some(master);
        let masters = bundle(images);

        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light
            .metadata
            .derived
            .set_domain(light_span.map(raw_domain));
        assert_eq!(
            masters.calibrate(&mut light).map(drop),
            Ok(()),
            "light {light_span:?} against master {master_span:?}"
        );
    }
}

/// A dark that kept its pedestal of 2048 ADU on a 65536 span, applied to a RAW light with the
/// black removed on a 16384 span: the map is gain 4 and offset −2048/16384 = −0.125, so a dark
/// holding only the pedestal, 2048/65536 = 0.03125, maps to 4 × 0.03125 − 0.125 = 0 and leaves
/// the light as it was. Dyadic values, so the result is exact. A dark whose pedestal nobody
/// recorded is refused rather than guessed.
///
/// With a bias beside it, every frame keeping 2048 on the 65536 span (bias 0.03125, the dark
/// 0.0625 above it, the light 0.25 above that), the dark loses the bias and its pedestal with it.
/// The light loses the bias first, and its pedestal with it, so the dark's map is taken against
/// the light without one: the light keeps 0.25 exactly. A map taken against the light as it was
/// would remove the pedestal twice, leaving 0.25 − 2048/65536 = 0.21875.
#[test]
fn a_dark_that_kept_its_pedestal_subtracts_only_its_signal() {
    let kept = SampleDomain {
        scale: 65_536.0,
        origin: ScaleOrigin::Declared,
        pedestal: Pedestal::Kept(2048.0),
        unit: None,
    };
    let calibrate = |pedestal| {
        let mut dark = constant_cfa(USize2::new(2, 2), 0.031_25, CfaType::Mono);
        dark.metadata.derived.set_domain(Some(SampleDomain {
            pedestal,
            ..kept.clone()
        }));
        let mut light = constant_cfa(USize2::new(2, 2), 0.5, CfaType::Mono);
        light
            .metadata
            .derived
            .set_domain(Some(raw_domain(16_384.0)));
        bundle(CalibrationSet {
            dark: Some(dark),
            ..Default::default()
        })
        .calibrate(&mut light)
        .map(|_| light)
    };

    let light = calibrate(Pedestal::Kept(2048.0)).unwrap();
    assert_eq!(light.data().pixels(), &[0.5; 4]);
    assert_eq!(
        light.metadata.derived.domain().unwrap().pedestal,
        Pedestal::Removed
    );
    assert!(matches!(
        calibrate(Pedestal::Unknown),
        Err(CalibrationError::SampleDomainMismatch { .. })
    ));

    let kept_frame = |value| {
        let mut frame = constant_cfa(USize2::new(2, 2), value, CfaType::Mono);
        frame.metadata.derived.set_domain(Some(kept.clone()));
        frame
    };
    let masters = bundle(CalibrationSet {
        dark: Some(kept_frame(0.093_75)),
        bias: Some(kept_frame(0.031_25)),
        ..Default::default()
    });
    let mut light = kept_frame(0.343_75);
    masters.calibrate(&mut light).unwrap();
    assert_eq!(light.data().pixels(), &[0.25; 4]);
    assert_eq!(
        light.metadata.derived.domain().unwrap().pedestal,
        Pedestal::Removed
    );
    assert_eq!(
        light.metadata.derived.calibration(),
        CalibrationState::ADDITIVE
    );
}

fn raw_domain(scale: f64) -> SampleDomain {
    SampleDomain {
        scale,
        origin: ScaleOrigin::Declared,
        pedestal: Pedestal::Removed,
        unit: None,
    }
}

/// The same, for the one decoder that can also declare what its samples measure.
fn fits_domain(scale: f64, unit: Option<&str>, origin: ScaleOrigin) -> SampleDomain {
    SampleDomain {
        scale,
        origin,
        pedestal: Pedestal::Unknown,
        unit: unit.map(str::to_owned),
    }
}

#[test]
fn a_set_that_cannot_be_loaded_cannot_be_built() {
    // Masters that describe different sensors, with no flat present to compare them: `from_images`
    // has to refuse a set that `save` would write and only `load` reject.
    let mismatched = CalibrationSet {
        dark: Some(constant_cfa(USize2::new(4, 4), 0.01, CfaType::Mono)),
        flat: None,
        bias: Some(constant_cfa(USize2::new(8, 8), 0.005, CfaType::Mono)),
        flat_dark: None,
    };
    assert_eq!(
        CalibrationMasters::from_images(mismatched, SigmaThreshold::DEFAULT, &CancelToken::never())
            .unwrap_err()
            .to_string(),
        // Dark is seen first, so it sets the expectation the bias then fails.
        "bias master is 8x8, expected 4x4",
    );

    // The flat's subtractor was already checked, so it must still be caught as the odd one out.
    let mismatched_flat = CalibrationSet {
        dark: Some(constant_cfa(USize2::new(4, 4), 0.01, CfaType::Mono)),
        flat: Some(constant_cfa(USize2::new(6, 6), 1.0, CfaType::Mono)),
        bias: None,
        flat_dark: None,
    };
    assert_eq!(
        CalibrationMasters::from_images(
            mismatched_flat,
            SigmaThreshold::DEFAULT,
            &CancelToken::never()
        )
        .unwrap_err()
        .to_string(),
        "flat master is 6x6, expected 4x4",
    );

    let coherent = CalibrationSet {
        dark: Some(constant_cfa(USize2::new(4, 4), 0.01, CfaType::Mono)),
        flat: None,
        bias: Some(constant_cfa(USize2::new(4, 4), 0.005, CfaType::Mono)),
        flat_dark: None,
    };
    let masters =
        CalibrationMasters::from_images(coherent, SigmaThreshold::DEFAULT, &CancelToken::never())
            .expect("a coherent set builds");
    assert_eq!(
        masters.components().collect::<Vec<_>>(),
        [
            CalibrationComponent::Master(MasterRole::Dark),
            CalibrationComponent::Master(MasterRole::Bias),
            CalibrationComponent::Defects
        ]
    );
}

/// An empty role stacks to no master without touching a file, and a set of no masters is an empty
/// bundle. Each role stacks under its own preset; a flat-dark shares the dark's.
#[test]
fn empty_roles_yield_no_masters() {
    let built = CalibrationMasters::build(
        CalibrationSet::<&[PathBuf]>::default(),
        &MastersConfig::default(),
        &IngestConfig::default(),
        ProgressMonitor::unattended(),
    )
    .unwrap();
    assert_eq!(built.components().count(), 0);
    let masters = bundle(CalibrationSet::default());
    assert_eq!(masters.components().collect::<Vec<_>>(), Vec::new());

    for (role, preset) in [
        (MasterRole::Dark, StackConfig::bias_or_dark()),
        (MasterRole::FlatDark, StackConfig::bias_or_dark()),
        (MasterRole::Flat, StackConfig::flat()),
        (MasterRole::Bias, StackConfig::bias_or_dark()),
    ] {
        assert_eq!(
            format!("{:?}", role.stack_config()),
            format!("{preset:?}"),
            "{role}"
        );
    }
}

#[test]
fn new_constructor() {
    let dark = constant_cfa(USize2::new(4, 4), 0.1, CfaType::Mono);
    let flat = constant_cfa(USize2::new(4, 4), 0.8, CfaType::Mono);
    let bias = constant_cfa(USize2::new(4, 4), 0.02, CfaType::Mono);
    let flat_dark = constant_cfa(USize2::new(4, 4), 0.03, CfaType::Mono);

    let masters = bundle(CalibrationSet {
        dark: Some(dark),
        flat: Some(flat),
        bias: Some(bias),
        flat_dark: Some(flat_dark),
    });
    assert_eq!(
        masters.components().collect::<Vec<_>>(),
        vec![
            CalibrationComponent::Master(MasterRole::Dark),
            CalibrationComponent::Master(MasterRole::Flat),
            CalibrationComponent::Master(MasterRole::Bias),
            CalibrationComponent::Defects,
        ]
    );
    assert_eq!(
        masters
            .components()
            .map(|component| component.to_string())
            .collect::<Vec<_>>(),
        // The flat-dark is spent on the flat and not kept.
        vec!["dark", "flat", "bias", "defects"]
    );
    let summary = masters.defect_summary().unwrap();
    assert_eq!(
        (
            summary.hot_pixels,
            summary.cold_pixels,
            summary.defective_pixels
        ),
        (0, 0, 0)
    );
}

#[test]
fn cold_detection_uses_subtracted_unfloored_flat_response() {
    #[derive(Debug, Clone, Copy)]
    enum SubtractorKind {
        Bias,
        FlatDark,
    }

    let width = 7;
    let height = 7;
    let dead = 3 * width + 3;

    for kind in [SubtractorKind::Bias, SubtractorKind::FlatDark] {
        let mut flat_pixels = vec![11.0; width * height];
        flat_pixels[dead] = 10.0;
        let flat = make_cfa(USize2::new(width, height), flat_pixels, CfaType::Mono);
        let subtractor = constant_cfa(USize2::new(width, height), 10.0, CfaType::Mono);
        let mut images = CalibrationSet {
            flat: Some(flat),
            ..Default::default()
        };
        match kind {
            SubtractorKind::Bias => images.bias = Some(subtractor),
            SubtractorKind::FlatDark => images.flat_dark = Some(subtractor),
        }

        let masters = bundle(images);
        let defects = masters.defect_map.as_ref().unwrap();
        assert_eq!(defects.cold_idxs(), [dead], "{kind:?}");

        let prepared = masters.flat.as_ref().unwrap().divisor();
        assert_eq!(prepared.data()[dead], 0.1, "{kind:?}");
        let expected_normal = 49.0 / 48.0;
        assert!(
            (prepared.data()[0] - expected_normal).abs() < 1e-6,
            "{kind:?}: {} != {expected_normal}",
            prepared.data()[0]
        );
    }
}

#[test]
fn from_images_rejects_cancelled_operation() {
    let cancel = CancelToken::new();
    cancel.cancel();

    let result = CalibrationMasters::from_images(
        CalibrationSet {
            dark: Some(constant_cfa(USize2::new(4, 4), 0.1, CfaType::Mono)),
            ..Default::default()
        },
        SigmaThreshold::DEFAULT,
        &cancel,
    );

    assert!(matches!(result, Err(CalibrationError::Cancelled)));
}

#[test]
fn new_no_dark_no_hot_pixels() {
    let flat = constant_cfa(USize2::new(4, 4), 0.8, CfaType::Mono);

    let masters = bundle(CalibrationSet {
        flat: Some(flat),
        ..Default::default()
    });

    assert_eq!(
        masters.components().collect::<Vec<_>>(),
        vec![
            CalibrationComponent::Master(MasterRole::Flat),
            CalibrationComponent::Defects
        ]
    );
    let summary = masters.defect_summary().unwrap();
    assert_eq!(
        (
            summary.hot_pixels,
            summary.cold_pixels,
            summary.defective_pixels
        ),
        (0, 0, 0)
    );
}

/// A light loses the dark, or the bias when there is no dark, never both. Dyadic levels keep
/// every subtraction exact: 0.5 − 0.125 = 0.375 and 0.5 − 0.0625 = 0.4375. Where a master holds no
/// measurement, the light holds none either: a dark saturated at pixel 5 and a bias with no data
/// at pixel 9 leave the light `NO_DATA` at both, through the bias the dark lost, and nowhere else.
/// A bias whose pixel 9 holds a meaningless 0.5 would leave the light 0 there; the light holds
/// the median of its neighbours instead, 0.4375.
#[test]
fn calibrate_subtracts_the_dark_or_else_the_bias() {
    let size = USize2::new(4, 4);
    let level = |value| Some(constant_cfa(size, value, CfaType::Mono));
    for (dark, bias, expected) in [
        (Some(0.125), None, 0.375f32),
        (None, Some(0.0625), 0.4375),
        (Some(0.125), Some(0.0625), 0.375),
    ] {
        let masters = bundle(CalibrationSet {
            dark: dark.and_then(level),
            bias: bias.and_then(level),
            ..Default::default()
        });
        let mut light = constant_cfa(size, 0.5, CfaType::Mono);
        masters.calibrate(&mut light).unwrap();
        assert!(
            light.data().iter().all(|&v| v == expected),
            "dark {dark:?}, bias {bias:?}: {:?}",
            light.data().pixels()
        );
        assert!(light.flags().is_none());
    }

    let flagged = |value, idx, flag| {
        let mut master = constant_cfa(size, value, CfaType::Mono);
        master.set_flags(PixelFlags::from_fn(size, |at| {
            if at == idx {
                flag
            } else {
                QualityFlags::default()
            }
        }));
        master
    };
    let masters = bundle(CalibrationSet {
        dark: Some(flagged(0.125, 5, QualityFlags::SATURATED)),
        bias: Some(flagged(0.0625, 9, QualityFlags::NO_DATA)),
        ..Default::default()
    });
    let mut light = constant_cfa(size, 0.5, CfaType::Mono);
    masters.calibrate(&mut light).unwrap();
    // Where a master held no measurement the light holds none either, and calibration repairs it.
    let flags = light.flags().unwrap();
    assert_eq!(flags.count(QualityFlags::NO_DATA), 2);
    assert_eq!(flags.count(QualityFlags::REPAIRED), 2);
    let null = QualityFlags::NO_DATA.union(QualityFlags::REPAIRED);
    assert_eq!(flags.at(5), null);
    assert_eq!(flags.at(9), null);

    let mut bias = flagged(0.0625, 9, QualityFlags::NO_DATA);
    bias.data_mut()[9] = 0.5;
    let masters = bundle(CalibrationSet {
        bias: Some(bias),
        ..Default::default()
    });
    let mut light = constant_cfa(size, 0.5, CfaType::Mono);
    masters.calibrate(&mut light).unwrap();
    assert_eq!(light.data().pixels(), &[0.4375; 16]);
}

/// The flat divides out the vignetting `v` and leaves `signal · mean(v)`, whichever masters are
/// present, provided the light loses the dark (or else the bias) and the flat loses the flat-dark
/// (or else the bias). A light `signal·v + s_light` against a flat `k·v + s_flat`: subtracting
/// puts `signal·v` over `k·v`, normalized by `k·mean(v)`. Every level is dyadic, so both
/// subtractions and the mean are exact; the divisor `v/mean(v)` and the division round once each,
/// so every pixel lands within ε of `signal · mean(v)`. A flat-dark that lost its bias holds its
/// thermal 1/64 alone, so the flat holds the bias under it, 1/32 + 1/64 = 3/64, and loses both.
///
/// A flat stacked with a subtractor taken from each frame already lost that part, and holds only
/// the rest: one that lost its thermal 1/64 to a thermal flat-dark still loses its bias here, and
/// one that lost a part is never given it again. A flat that lost its bias beside a flat-dark that
/// still holds one, with no bias to separate the two, is refused.
#[test]
fn calibrate_divides_by_the_flat_less_its_own_subtractor() {
    let size = USize2::new(2, 1);
    let (signal, vignetting, k) = ([0.25f32, 0.5], [0.75f32, 1.0], 0.5f32);
    let mean_v = f32::midpoint(vignetting[0], vignetting[1]);
    let (dark, bias, flat_dark) = (0.0625f32, 0.03125f32, 0.015_625f32);
    let level = |value| constant_cfa(size, value, CfaType::Mono);
    let none = CalibrationState::NONE;
    for (name, has_dark, has_bias, has_flat_dark, thermal_flat_dark, flat_lost) in [
        ("flat alone", false, false, false, false, none),
        ("dark and bias", true, true, false, false, none),
        ("dark and flat-dark", true, false, true, false, none),
        ("bias and flat-dark", false, true, true, false, none),
        ("all three", true, true, true, false, none),
        ("bias and thermal flat-dark", false, true, true, true, none),
        ("all three, thermal flat-dark", true, true, true, true, none),
        (
            "flat lost its dark signal",
            false,
            true,
            true,
            true,
            CalibrationState::THERMAL,
        ),
        (
            "flat lost both",
            true,
            true,
            true,
            true,
            CalibrationState::ADDITIVE,
        ),
        (
            "flat lost its bias",
            false,
            true,
            false,
            false,
            CalibrationState::BIAS,
        ),
    ] {
        let light_sub = if has_dark {
            dark
        } else if has_bias {
            bias
        } else {
            0.0
        };
        let flat_holds = if thermal_flat_dark {
            bias + flat_dark
        } else if has_flat_dark {
            flat_dark
        } else if has_bias {
            bias
        } else {
            0.0
        };
        let flat_sub = flat_holds
            - if flat_lost.bias { bias } else { 0.0 }
            - if flat_lost.thermal { flat_dark } else { 0.0 };
        let light: Vec<f32> = (0..2)
            .map(|i| signal[i] * vignetting[i] + light_sub)
            .collect();
        let mut flat = make_cfa(
            size,
            (0..2).map(|i| k * vignetting[i] + flat_sub).collect(),
            CfaType::Mono,
        );
        flat.metadata.derived.set_calibration(flat_lost);
        let masters = bundle(CalibrationSet {
            dark: has_dark.then(|| level(dark)),
            flat: Some(flat),
            bias: has_bias.then(|| level(bias)),
            flat_dark: has_flat_dark.then(|| {
                let mut flat_dark = level(flat_dark);
                if thermal_flat_dark {
                    flat_dark
                        .metadata
                        .derived
                        .set_calibration(CalibrationState::BIAS);
                }
                flat_dark
            }),
        });
        let mut light = make_cfa(size, light, CfaType::Mono);
        masters.calibrate(&mut light).unwrap();
        for (i, &signal) in signal.iter().enumerate() {
            let expected = signal * mean_v;
            assert_close!(
                light.data()[i],
                expected,
                f32::EPSILON * expected,
                "{name}, pixel {i}"
            );
        }
    }

    let mut flat = level(0.5);
    flat.metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    assert_eq!(
        CalibrationMasters::from_images(
            CalibrationSet {
                flat: Some(flat),
                flat_dark: Some(level(flat_dark)),
                ..Default::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap_err(),
        CalibrationError::UnusableFlatDark
    );
}

#[test]
fn defect_detection_zero_median_no_false_positives() {
    // A quantized bias can have MAD=0 though a few samples occupy adjacent ADC levels.
    let mut data = vec![0.0f32; 100];
    data[10] = 0.0001;
    data[20] = 0.0002;
    data[30] = 0.0001;
    data[50] = 0.5;

    let dark = CfaImage::from_plane(
        Buffer2::new((10, 10), data),
        CfaType::Mono,
        ImageMetadata {
            header: ObservationHeader::default(),
            derived: DerivedFacts::builder()
                .quantization_sigma(Some(QUANTIZATION_SIGMA_PER_STEP / 4095.0))
                .build(),
        },
    );

    let defect_map = DefectMap::new(dark.size())
        .detect_hot(
            &dark,
            dark.cfa_type(),
            SigmaThreshold::new(5.0),
            &CancelToken::never(),
        )
        .unwrap();

    assert_eq!(defect_map.hot().idxs, [50]);
}

/// A hot pixel is repaired from its own color. The light's red, green and blue sit at 0.5, 0.3 and
/// 0.2 over a dark of 0.0625, so after subtraction the hot red at (2, 2) can only come back as
/// 0.5 − 0.0625 = 0.4375 if every neighbour it took the median of was red; a green or blue one
/// would pull it toward 0.2375 or 0.1375. The hot light pixel reads 0.9, under the saturation
/// level, so the repair is the one flag it gets.
///
/// Neither repair reads a pixel with no measurement. With the four nearest of the hot pixel's
/// eight red neighbours null in the light, each filled with 0.9, a median over all eight would be
/// (0.4375 + 0.8375)/2 = 0.6375; over the four measured ones it is 0.4375. Each null is then
/// repaired from its own measured reds, the repaired hot pixel left out: 0.4375 too.
#[test]
fn calibrate_hot_pixel_correction() {
    let (w, h) = (6, 6);
    let pattern = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let mut dark_pixels = Buffer2::new_filled((w, h), 0.0625_f32);
    dark_pixels[(2, 2)] = 0.9;
    let masters = bundle(CalibrationSet {
        dark: Some(cfa_from_plane(dark_pixels, pattern)),
        ..Default::default()
    });
    let summary = masters.defect_summary().unwrap();
    assert_eq!(
        (
            summary.hot_pixels,
            summary.cold_pixels,
            summary.defective_pixels
        ),
        (1, 0, 1)
    );
    assert_eq!(summary.percentage(), 100.0 / (w * h) as f32);
    assert_eq!(
        summary.colors.of(CfaColor::Red).unwrap().percentage(),
        100.0 / 9.0
    );

    let baseline = [0.5f32, 0.3, 0.2];
    let mut light_pixels = Buffer2::new_default((w, h));
    for y in 0..h {
        for x in 0..w {
            light_pixels[(x, y)] = baseline[pattern.slot_at(USizeVec2::new(x, y))];
        }
    }
    light_pixels[(2, 2)] = 0.9;
    let mut light = cfa_from_plane(light_pixels.clone(), pattern);
    masters.calibrate(&mut light).unwrap();
    assert_eq!(light.data()[2 * w + 2], 0.5 - 0.0625);
    let flags = light.flags().unwrap();
    assert_eq!(flags.count(QualityFlags::REPAIRED), 1);
    assert_eq!(
        flags.at_pos(USizeVec2::new(2, 2)),
        QualityFlags::DEFECT.union(QualityFlags::REPAIRED)
    );

    let nulls = [(0, 2), (4, 2), (2, 0), (2, 4)].map(|(x, y)| y * w + x);
    for &idx in &nulls {
        light_pixels.pixels_mut()[idx] = 0.9;
    }
    let mut light = cfa_from_plane(light_pixels, pattern);
    light.set_flags(PixelFlags::from_fn(USize2::new(w, h), |idx| {
        if nulls.contains(&idx) {
            QualityFlags::NO_DATA
        } else {
            QualityFlags::default()
        }
    }));
    masters.calibrate(&mut light).unwrap();
    assert_eq!(light.data()[2 * w + 2], 0.5 - 0.0625);
    for idx in nulls {
        assert_eq!(light.data()[idx], 0.5 - 0.0625, "null at {idx}");
    }
}

#[test]
fn ram_bytes_sums_present_frames_and_defects() {
    // A 10×8 mono CFA frame holds 80 f32 pixels = 320 bytes.
    let dark = constant_cfa(USize2::new(10, 8), 0.1, CfaType::Mono);
    assert_eq!(dark.ram_bytes(), 10 * 8 * 4);

    // The mask's rows pad to 128 bits, so a 10-wide row is two words: 8 rows × 2 × 8 B = 128 B, all
    // of an empty map. Three indices add 3 × 8 B, the two hot pixels' excess and noise 2 × 2 × 4 B,
    // and their two places among the brightest 2 × 8 B.
    let mask_bytes = 8 * 2 * size_of::<u64>();
    assert_eq!(DefectMap::new(USize2::new(10, 8)).ram_bytes(), mask_bytes);
    let defects = DefectMap::from_lists(
        USize2::new(10, 8),
        HotPixels {
            idxs: vec![1, 2],
            excess: vec![0.5, 0.25],
            noise: vec![0.0625, 0.0625],
        },
        vec![7],
    )
    .unwrap();
    let list_bytes = (3 + 2) * size_of::<usize>() + 2 * 2 * size_of::<f32>();
    assert_eq!(defects.ram_bytes(), list_bytes + mask_bytes);

    let masters = CalibrationMasters {
        additive: Additive::Thermal(dark),
        flat: Some(
            PreparedFlat::checked_divisor(constant_cfa(USize2::new(10, 8), 1.0, CfaType::Mono))
                .unwrap(),
        ),
        defect_map: Some(defects),
        imposed: None,
    };
    // 320 each of the dark and the flat + the flat's gain, a node each 4 px and one past the end:
    // ⌈9/4⌉ + 1 by ⌈7/4⌉ + 1, 4 × 3 nodes of 4 B + the defects' lists and mask.
    assert_eq!(
        masters.ram_bytes(),
        2 * (10 * 8 * 4) + 4 * 3 * 4 + list_bytes + mask_bytes
    );
    // Three of the 80 pixels of a mono sensor: 3.75%.
    let summary = masters.defect_summary().unwrap();
    assert_eq!(
        summary,
        DefectSummary {
            hot_pixels: 2,
            cold_pixels: 1,
            defective_pixels: 3,
            pixels: 80,
            colors: PerColor::Mono(ColorDefects {
                hot: 2,
                cold: 1,
                defective: 3,
                photosites: 80,
                at_hot_cap: false,
            }),
        }
    );
    assert_eq!(summary.percentage(), 3.75);
}

fn with_pedestal(mut frame: CfaImage, pedestal: Pedestal) -> CfaImage {
    frame.metadata.derived.set_domain(Some(SampleDomain {
        pedestal,
        ..raw_domain(4096.0)
    }));
    frame
}

/// A flat or a light that may still hold an offset is never divided without a subtractor:
/// `(S + b)/flat` puts the offset under the vignetting. A flat whose pedestal the decoder removed,
/// as a RAW decode does, needs none; one that kept it or does not say is refused. The light's rule
/// is the same, once the bundle holds a flat and no bias or dark that holds the offset: a dark
/// that lost its bias when stacked removes none. A flat-dark that lost its bias removes the dark
/// signal alone, so with no bias the flat keeps its offset and is refused. A master that lost more
/// than its role can (a bias anything, a flat-dark its dark signal too) is refused as such.
#[test]
fn an_offset_is_never_divided_by_the_flat() {
    let size = USize2::new(4, 4);
    let flat = |pedestal| with_pedestal(constant_cfa(size, 0.5, CfaType::Mono), pedestal);
    for pedestal in [Pedestal::Kept(256.0), Pedestal::Unknown] {
        assert_eq!(
            CalibrationMasters::from_images(
                CalibrationSet {
                    flat: Some(flat(pedestal)),
                    ..Default::default()
                },
                SigmaThreshold::DEFAULT,
                &CancelToken::never(),
            )
            .unwrap_err(),
            CalibrationError::FlatWithoutSubtractor,
            "{pedestal:?}"
        );
    }
    let masters = bundle(CalibrationSet {
        flat: Some(flat(Pedestal::Removed)),
        ..Default::default()
    });
    let mut kept = with_pedestal(
        constant_cfa(size, 0.5, CfaType::Mono),
        Pedestal::Kept(256.0),
    );
    assert_eq!(
        masters.calibrate(&mut kept),
        Err(CalibrationError::LightWithoutSubtractor)
    );
    assert_eq!(kept.metadata.derived.calibration(), CalibrationState::NONE);
    let mut thermal = constant_cfa(size, 0.0625, CfaType::Mono);
    thermal
        .metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    let with_thermal_dark = bundle(CalibrationSet {
        flat: Some(flat(Pedestal::Removed)),
        dark: Some(thermal),
        ..Default::default()
    });
    assert_eq!(
        with_thermal_dark.calibrate(&mut kept),
        Err(CalibrationError::LightWithoutSubtractor)
    );
    for (role, lost, expected) in [
        (
            MasterRole::Bias,
            CalibrationState::BIAS,
            CalibrationError::OverCalibratedMaster {
                component: MasterRole::Bias,
            },
        ),
        (
            MasterRole::FlatDark,
            CalibrationState::ADDITIVE,
            CalibrationError::OverCalibratedMaster {
                component: MasterRole::FlatDark,
            },
        ),
        (
            MasterRole::FlatDark,
            CalibrationState::BIAS,
            CalibrationError::FlatWithoutSubtractor,
        ),
    ] {
        let mut subtractor = constant_cfa(size, 0.125, CfaType::Mono);
        subtractor.metadata.derived.set_calibration(lost);
        let mut set = CalibrationSet {
            flat: Some(flat(Pedestal::Kept(256.0))),
            ..Default::default()
        };
        match role {
            MasterRole::Bias => set.bias = Some(subtractor),
            _ => set.flat_dark = Some(subtractor),
        }
        assert_eq!(
            CalibrationMasters::from_images(set, SigmaThreshold::DEFAULT, &CancelToken::never())
                .unwrap_err(),
            expected,
            "{role:?} that lost {lost:?}"
        );
    }
    let mut removed = with_pedestal(constant_cfa(size, 0.5, CfaType::Mono), Pedestal::Removed);
    assert_eq!(
        masters.calibrate(&mut removed),
        Ok(CalibrationOutcome {
            settings_compared: true,
            masters_share: Some(PerColor::Mono(0.0)),
            ..CalibrationOutcome::default()
        })
    );
    assert_eq!(removed.data().pixels(), &[0.5; 16]);
}

/// Calibration flags saturation before it moves the samples, so no level is applied after it. A
/// light with no decoder flags saturates at 0.95:
/// - its saturated 1.0, less a dark of 1/8, reads 0.875 and stays flagged;
/// - its 0.92 under a flat of 0.9 reads 1.022 and is not flagged.
///
/// A light whose decoder flagged saturation keeps the decoder's flags: its unflagged 0.97 stays
/// unflagged. Either way the light records that its flags are complete, drops the `DATAMAX` the
/// samples moved away from, and keeps both through a FITS save and reload.
#[test]
fn calibration_records_saturation_before_it_moves_the_samples() {
    let size = USize2::new(2, 2);
    let saturated = |light: &CfaImage| {
        (0..4)
            .filter(|&idx| {
                light
                    .flags()
                    .is_some_and(|flags| flags.at(idx).intersects(QualityFlags::SATURATED))
            })
            .collect::<Vec<_>>()
    };

    let dark = bundle(CalibrationSet {
        dark: Some(constant_cfa(size, 0.125, CfaType::Mono)),
        ..Default::default()
    });
    let mut light = make_cfa(size, vec![1.0, 0.5, 0.5, 0.5], CfaType::Mono);
    dark.calibrate(&mut light).unwrap();
    assert_eq!(light.data().pixels()[0], 0.875);
    assert_eq!(saturated(&light), [0]);
    assert!(light.metadata.derived.saturation_flagged());

    let dir = TempDir::new("lumos-calibrated-saturation");
    let path = dir.path().join("light.fits");
    light.write_fits(&path).unwrap();
    let loaded = LoadCtx::default().cfa(&path).unwrap();
    assert!(loaded.metadata.derived.saturation_flagged());
    assert_eq!(saturated(&loaded), [0]);

    let flat = bundle(CalibrationSet {
        flat: Some(make_cfa(size, vec![1.0, 0.9, 1.05, 1.05], CfaType::Mono)),
        ..Default::default()
    });
    let mut light = make_cfa(size, vec![0.5, 0.92, 0.5, 0.5], CfaType::Mono);
    flat.calibrate(&mut light).unwrap();
    assert_eq!(light.data().pixels()[1], 0.92f32 / 0.9);
    assert_eq!(saturated(&light), Vec::<usize>::new());
    assert!(light.metadata.derived.saturation_flagged());

    let mut decoded = make_cfa(size, vec![0.5, 0.5, 0.97, 0.5], CfaType::Mono);
    decoded.metadata.derived.set_saturation_flagged(true);
    dark.calibrate(&mut decoded).unwrap();
    assert_eq!(saturated(&decoded), Vec::<usize>::new());
}

fn sensor_compared(difference: Option<TemperatureDifference>) -> DarkComparison {
    DarkComparison {
        exposure_compared: true,
        temperature: Some(TemperatureSource::Sensor),
        temperature_difference: difference,
    }
}

/// A bias or a dark read at another sensor setting than the light is refused, and one whose
/// setting the light or the master does not state is taken and counted: a dark at ISO 800 refuses
/// a light at ISO 1600, a dark stating none calibrates it unverified, and one at 1600 verified. A
/// flat of another binning is refused, and one through another filter is taken and counted.
#[test]
fn masters_are_matched_to_the_light_on_its_setting_and_filter() {
    let size = USize2::new(4, 4);
    let at_iso = |level, iso| {
        let mut image = constant_cfa(size, level, CfaType::Mono);
        image.metadata.header.iso = iso;
        image
    };
    let dark = |iso| {
        bundle(CalibrationSet {
            dark: Some(at_iso(0.125, iso)),
            ..Default::default()
        })
    };
    assert_eq!(
        dark(Some(800)).calibrate(&mut at_iso(0.5, Some(1600))),
        Err(CalibrationError::MasterMismatch {
            component: MasterRole::Dark,
            target: SubtractionTarget::Light,
            source: MasterMismatch::Setting(SettingMismatch {
                condition: CaptureCondition::Iso,
                frame: 1600.0,
                master: 800.0,
            }),
        })
    );
    for (iso, compared) in [(None, false), (Some(1600), true)] {
        let outcome = dark(iso).calibrate(&mut at_iso(0.5, Some(1600))).unwrap();
        assert_eq!(outcome.settings_compared, compared, "{iso:?}");
    }

    let with_flat = |xbinning, filter: &str| {
        let mut flat = constant_cfa(size, 0.5, CfaType::Mono);
        flat.metadata.header.xbinning = Some(xbinning);
        flat.metadata.header.filter = Some(filter.to_owned());
        bundle(CalibrationSet {
            bias: Some(constant_cfa(size, 0.125, CfaType::Mono)),
            flat: Some(flat),
            ..Default::default()
        })
    };
    let light = || {
        let mut light = constant_cfa(size, 0.5, CfaType::Mono);
        light.metadata.header.xbinning = Some(1);
        light.metadata.header.filter = Some("Ha ".to_owned());
        light
    };
    assert_eq!(
        with_flat(2, "Ha").calibrate(&mut light()),
        Err(CalibrationError::SettingMismatch {
            component: MasterRole::Flat,
            source: SettingMismatch {
                condition: CaptureCondition::XBinning,
                frame: 1.0,
                master: 2.0,
            },
        })
    );
    for (filter, differs) in [("Ha", false), ("OIII", true)] {
        let outcome = with_flat(1, filter).calibrate(&mut light()).unwrap();
        assert_eq!(outcome.filter_differs, differs, "{filter}");
    }
}

/// A dark is matched to the light. Lights of 300 s at 0.5, a bias of 0.125 and a dark of 120 s
/// holding the bias and a thermal signal of 0.0625.
/// - Without the bias the dark cannot be separated, and is refused.
/// - With it, the dark keeps 0.0625 of thermal signal, scaled by 300/120 = 2.5 to 0.15625: the
///   light is 0.5 − 0.125 − 0.15625 = 0.21875, exact in binary.
/// - At the light's own exposure, or within 1% of it, no scale; with an exposure undeclared on
///   either side, no scale and the outcome says it was not compared.
/// - Temperatures 3 °C apart calibrate as any others, the difference in the outcome and the
///   light's temperature unverified; with one undeclared, as a DSLR's, the outcome says so.
/// - A dark that lost its bias per frame when stacked holds the thermal 0.0625 alone and is not
///   given the bias a second time: with the bias the light is 0.21875 again, and without it the
///   light keeps its bias, 0.5 − 0.15625 = 0.34375.
#[test]
fn a_dark_is_matched_to_the_light() {
    let size = USize2::new(4, 4);
    let dark = |exposure: Option<f64>, temperature: Option<f64>| {
        let mut dark = constant_cfa(size, 0.1875, CfaType::Mono);
        dark.metadata.header.exposure_time = exposure;
        dark.metadata.header.ccd_temp = temperature;
        dark
    };
    let light = |exposure: Option<f64>, temperature: Option<f64>| {
        let mut light = constant_cfa(size, 0.5, CfaType::Mono);
        light.metadata.header.exposure_time = exposure;
        light.metadata.header.ccd_temp = temperature;
        light
    };
    let bias = || constant_cfa(size, 0.125, CfaType::Mono);
    let ratio = |factor| DarkScale {
        factor,
        source: DarkScaleSource::Exposure { fit_pixels: 0 },
    };

    let unseparated = bundle(CalibrationSet {
        dark: Some(dark(Some(120.0), Some(-10.0))),
        ..Default::default()
    });
    assert_eq!(
        unseparated.calibrate(&mut light(Some(300.0), Some(-10.0))),
        Err(CalibrationError::MasterMismatch {
            component: MasterRole::Dark,
            target: SubtractionTarget::Light,
            source: MasterMismatch::Exposure {
                frame: 300.0,
                dark: 120.0
            }
        })
    );

    let separated = bundle(CalibrationSet {
        dark: Some(dark(Some(120.0), Some(-10.0))),
        bias: Some(bias()),
        ..Default::default()
    });
    let mut scaled = light(Some(300.0), Some(-10.0));
    assert_eq!(
        separated.calibrate(&mut scaled),
        Ok(CalibrationOutcome {
            dark: DarkOutcome::Scaled {
                comparison: sensor_compared(None),
                scale: ratio(2.5)
            },
            masters_share: Some(PerColor::Mono(0.0)),
            ..CalibrationOutcome::default()
        })
    );
    assert_eq!(scaled.data().pixels(), &[0.218_75; 16]);

    for exposure in [120.0, 121.0] {
        let mut matched = light(Some(exposure), Some(-10.0));
        assert_eq!(
            separated.calibrate(&mut matched),
            Ok(CalibrationOutcome {
                dark: DarkOutcome::Scaled {
                    comparison: sensor_compared(None),
                    scale: ratio(1.0)
                },
                masters_share: Some(PerColor::Mono(0.0)),
                ..CalibrationOutcome::default()
            })
        );
        assert_eq!(matched.data().pixels(), &[0.3125; 16], "{exposure} s");
    }
    let mut warmer = light(Some(120.0), Some(-7.0));
    assert_eq!(
        separated.calibrate(&mut warmer),
        Ok(CalibrationOutcome {
            dark: DarkOutcome::Scaled {
                comparison: sensor_compared(Some(TemperatureDifference {
                    reading: TemperatureSource::Sensor,
                    frame: -7.0,
                    dark: -10.0,
                })),
                scale: ratio(1.0)
            },
            masters_share: Some(PerColor::Mono(0.0)),
            ..CalibrationOutcome::default()
        })
    );
    assert_eq!(warmer.data().pixels(), &[0.3125; 16]);
    assert_eq!(
        warmer.metadata.derived.dark_comparison(),
        Some(sensor_compared(Some(TemperatureDifference {
            reading: TemperatureSource::Sensor,
            frame: -7.0,
            dark: -10.0,
        })))
    );
    for (exposure, temperature, compared) in [
        (
            None,
            Some(-10.0),
            DarkComparison {
                exposure_compared: false,
                temperature: Some(TemperatureSource::Sensor),
                temperature_difference: None,
            },
        ),
        (
            Some(120.0),
            None,
            DarkComparison {
                exposure_compared: true,
                temperature: None,
                temperature_difference: None,
            },
        ),
    ] {
        let mut silent = light(exposure, temperature);
        assert_eq!(
            separated.calibrate(&mut silent),
            Ok(CalibrationOutcome {
                dark: DarkOutcome::Scaled {
                    comparison: compared,
                    scale: ratio(1.0)
                },
                masters_share: Some(PerColor::Mono(0.0)),
                ..CalibrationOutcome::default()
            })
        );
        assert_eq!(silent.metadata.derived.dark_comparison(), Some(compared));
    }

    let thermal = || {
        let mut dark = constant_cfa(size, 0.0625, CfaType::Mono);
        dark.metadata.header.exposure_time = Some(120.0);
        dark.metadata.header.ccd_temp = Some(-10.0);
        dark.metadata
            .derived
            .set_calibration(CalibrationState::BIAS);
        dark
    };
    for (bias, expected) in [(Some(bias()), 0.218_75), (None, 0.343_75)] {
        let stacked_calibrated = bundle(CalibrationSet {
            dark: Some(thermal()),
            bias,
            ..Default::default()
        });
        let mut scaled = light(Some(300.0), Some(-10.0));
        assert_eq!(
            stacked_calibrated.calibrate(&mut scaled),
            Ok(CalibrationOutcome {
                dark: DarkOutcome::Scaled {
                    comparison: sensor_compared(None),
                    scale: ratio(2.5)
                },
                masters_share: Some(PerColor::Mono(0.0)),
                ..CalibrationOutcome::default()
            })
        );
        assert_eq!(scaled.data().pixels(), &[expected; 16]);
    }
}

/// A flat-dark is matched to the flat as a dark is to a light. A flat of 2 s at −10 °C over the
/// vignetting `v` = (0.75, 1.0), `0.5·v` above a bias of 1/32 and a thermal signal of 2/64; a
/// flat-dark of 1 s holding 1/64 of it.
/// - Without its bias the flat-dark is scaled by 2/1 to 2/64, and the flat loses that and the
///   bias, so a light `signal·v` above the bias is left `signal · mean(v)` within ε.
/// - A flat-dark of the flat's own 2 s is not scaled, so the flat keeps 1/64 of the thermal
///   signal: its first pixel is 0.375 + 1/64 = 0.390625 against a mean of 0.453125, and the light
///   there reads 0.1875 · 0.453125 / 0.390625 = 0.2175 rather than 0.21875.
/// - A condition the flat does not state, or one its frames' flat-dark match left uncompared, is
///   reported by the bundle.
/// - With the bias still in it and no bias to separate it, the flat-dark cannot be scaled, and is
///   refused. One 1.5 °C warmer than the flat is taken, and its temperature reported unverified.
#[test]
fn a_flat_dark_is_matched_to_the_flat() {
    let size = USize2::new(2, 1);
    let (signal, vignetting) = ([0.25f32, 0.5], [0.75f32, 1.0]);
    let (bias, thermal) = (0.031_25f32, 0.015_625f32);
    let conditions = |mut frame: CfaImage, exposure: f64, temperature: f64| {
        frame.metadata.header.exposure_time = Some(exposure);
        frame.metadata.header.ccd_temp = Some(temperature);
        frame
    };
    let flat = || {
        conditions(
            make_cfa(
                size,
                (0..2)
                    .map(|i| 0.5 * vignetting[i] + bias + 2.0 * thermal)
                    .collect(),
                CfaType::Mono,
            ),
            2.0,
            -10.0,
        )
    };
    let flat_dark = |temperature| {
        conditions(
            constant_cfa(size, bias + thermal, CfaType::Mono),
            1.0,
            temperature,
        )
    };
    let masters = bundle(CalibrationSet {
        flat: Some(flat()),
        bias: Some(constant_cfa(size, bias, CfaType::Mono)),
        flat_dark: Some(flat_dark(-10.0)),
        ..Default::default()
    });
    let mut light = make_cfa(
        size,
        (0..2).map(|i| signal[i] * vignetting[i] + bias).collect(),
        CfaType::Mono,
    );
    masters.calibrate(&mut light).unwrap();
    let mean_v = f32::midpoint(vignetting[0], vignetting[1]);
    for (i, &signal) in signal.iter().enumerate() {
        let expected = signal * mean_v;
        assert_close!(
            light.data()[i],
            expected,
            f32::EPSILON * expected,
            "pixel {i}"
        );
    }
    let unscaled = bundle(CalibrationSet {
        flat: Some(flat()),
        bias: Some(constant_cfa(size, bias, CfaType::Mono)),
        flat_dark: Some(conditions(flat_dark(-10.0), 2.0, -10.0)),
        ..Default::default()
    });
    let mut light = make_cfa(
        size,
        (0..2).map(|i| signal[i] * vignetting[i] + bias).collect(),
        CfaType::Mono,
    );
    unscaled.calibrate(&mut light).unwrap();
    assert_close!(light.data()[0], 0.2175, 2.0 * f32::EPSILON * 0.2175);

    // What the match compared is kept on the prepared flat: a flat that states no temperature
    // leaves it uncompared here, and one whose frames each took a flat-dark of no stated exposure
    // keeps that record.
    assert_eq!(masters.flat_dark(), Some(sensor_compared(None)));
    let mut silent = flat();
    silent.metadata.header.ccd_temp = None;
    let mut stacked = flat();
    stacked
        .metadata
        .derived
        .set_calibration(CalibrationState::THERMAL);
    stacked
        .metadata
        .derived
        .set_dark_comparison(Some(DarkComparison {
            exposure_compared: false,
            temperature: Some(TemperatureSource::Sensor),
            temperature_difference: None,
        }));
    for (flat, compared) in [
        (silent, DarkComparison::UNSHARED_TEMPERATURE),
        (
            stacked,
            DarkComparison {
                exposure_compared: false,
                temperature: Some(TemperatureSource::Sensor),
                temperature_difference: None,
            },
        ),
    ] {
        let masters = bundle(CalibrationSet {
            flat: Some(flat),
            bias: Some(constant_cfa(size, bias, CfaType::Mono)),
            flat_dark: Some(flat_dark(-10.0)),
            ..Default::default()
        });
        assert_eq!(masters.flat_dark(), Some(compared));
    }

    assert_eq!(
        CalibrationMasters::from_images(
            CalibrationSet {
                flat: Some(flat()),
                flat_dark: Some(flat_dark(-10.0)),
                ..Default::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap_err(),
        CalibrationError::MasterMismatch {
            component: MasterRole::FlatDark,
            target: SubtractionTarget::Master(MasterRole::Flat),
            source: MasterMismatch::Exposure {
                frame: 2.0,
                dark: 1.0,
            },
        }
    );
    let warmer = bundle(CalibrationSet {
        flat: Some(flat()),
        bias: Some(constant_cfa(size, bias, CfaType::Mono)),
        flat_dark: Some(flat_dark(-8.5)),
        ..Default::default()
    });
    assert_eq!(
        warmer.flat_dark(),
        Some(sensor_compared(Some(TemperatureDifference {
            reading: TemperatureSource::Sensor,
            frame: -10.0,
            dark: -8.5,
        })))
    );
}

/// A flat-dark of another setting than the bias keeps its bias and takes the offset out of the flat
/// alone. Over two pixels of vignetting `v` = (3/4, 1) a flat of 1 s at ISO 100 reads
/// `0.5·v + 3/64`, its flat-dark 3/64 of bias and dark signal: at ISO 800 the bias, 1/32, is not
/// the flat-dark's, and the divisor is `v` over its mean 7/8, (6/7, 8/7). A bias of ISO 100 leaves
/// the flat-dark 1/64 of dark signal and the flat loses both, 1/32 + 1/64 = 3/64: the same divisor.
#[test]
fn a_flat_dark_of_another_setting_than_the_bias_keeps_its_own() {
    let size = USize2::new(2, 1);
    let master = |samples: [f32; 2], iso, exposure| {
        let mut master = make_cfa(size, samples.to_vec(), CfaType::Mono);
        master.metadata.header.iso = Some(iso);
        master.metadata.header.exposure_time = Some(exposure);
        master
    };
    for bias_iso in [800, 100] {
        let masters = bundle(CalibrationSet {
            bias: Some(master([1.0 / 32.0; 2], bias_iso, 0.0)),
            flat_dark: Some(master([3.0 / 64.0; 2], 100, 1.0)),
            flat: Some(master([0.375 + 3.0 / 64.0, 0.5 + 3.0 / 64.0], 100, 1.0)),
            ..Default::default()
        });
        let (_, divisor) = masters
            .masters()
            .find(|&(role, _)| role == MasterRole::Flat)
            .unwrap();
        for (pixel, expected) in [6.0 / 7.0, 8.0 / 7.0].into_iter().enumerate() {
            assert_close!(
                divisor.data()[pixel],
                expected,
                f32::EPSILON * expected,
                "bias at ISO {bias_iso}, pixel {pixel}"
            );
        }
    }
}

/// A dark of another setting than the bias keeps its bias, and the bias leaves the set. A dark of
/// 1 s reads 3/64 at ISO 800, the bias 1/32.
/// - The bias at ISO 100: a light of 1 s at ISO 800 loses the dark as it is, 0.5 + 3/64 → 0.5, and
///   one of 2 s is refused, as the bias in the dark does not scale.
/// - The bias at ISO 800: it stays, and the dark holds 3/64 − 1/32 = 1/64 of dark signal.
#[test]
fn a_dark_of_another_setting_than_the_bias_keeps_its_own() {
    let size = USize2::new(2, 1);
    let frame = |level, iso, exposure| {
        let mut frame = constant_cfa(size, level, CfaType::Mono);
        frame.metadata.header.iso = Some(iso);
        frame.metadata.header.exposure_time = Some(exposure);
        frame
    };
    let set = |bias_iso| {
        bundle(CalibrationSet {
            bias: Some(frame(1.0 / 32.0, bias_iso, 0.0)),
            dark: Some(frame(3.0 / 64.0, 800, 1.0)),
            ..Default::default()
        })
    };

    let whole = set(100);
    assert!(whole.additive.bias().is_none());
    assert!(whole.dark_holds_bias());
    let mut light = frame(0.5 + 3.0 / 64.0, 800, 1.0);
    let outcome = whole.calibrate(&mut light).unwrap();
    assert_eq!(light.data().pixels(), &[0.5; 2]);
    assert!(matches!(outcome.dark, DarkOutcome::AsIs(_)), "{outcome:?}");
    assert_eq!(
        whole.calibrate(&mut frame(0.5, 800, 2.0)),
        Err(CalibrationError::MasterMismatch {
            component: MasterRole::Dark,
            target: SubtractionTarget::Light,
            source: MasterMismatch::Exposure {
                frame: 2.0,
                dark: 1.0,
            },
        })
    );

    let separated = set(800);
    assert!(separated.additive.bias().is_some());
    assert!(!separated.dark_holds_bias());
    let dark = separated.additive.dark().unwrap();
    assert_eq!(dark.data().pixels(), &[1.0 / 64.0; 2]);
}

/// Every flag a calibration sets is counted as it is set, and the counts equal a recount of the
/// plane: a light saturated at one pixel and holding a null at another, against a bias with no
/// measurement at a third, a dark with a hot pixel, and a flat dead at a fourth, ends with
/// `SATURATED`, `NO_DATA`, `REPAIRED` and `DEFECT`, each where its cause is. The dead photosite's
/// repair takes the `FLAT_FLOOR` of the division it replaced.
#[test]
fn calibration_counts_its_flags_as_it_sets_them() {
    let size = USize2::new(16, 16);
    let at = |x: usize, y: usize| y * size.width + x;
    let mut bias = constant_cfa(size, 0.0625, CfaType::Mono);
    bias.set_flags(PixelFlags::from_fn(size, |idx| {
        if idx == at(4, 4) {
            QualityFlags::NO_DATA
        } else {
            QualityFlags::default()
        }
    }));
    let mut dark = constant_cfa(size, 0.125, CfaType::Mono);
    dark.data_mut()[at(8, 8)] = 0.9;
    let mut flat = constant_cfa(size, 0.5, CfaType::Mono);
    flat.data_mut()[at(12, 3)] = 0.01;
    let masters = bundle(CalibrationSet {
        dark: Some(dark),
        flat: Some(flat),
        bias: Some(bias),
        flat_dark: None,
    });
    let mut light = constant_cfa(size, 0.5, CfaType::Mono);
    light.data_mut()[at(2, 10)] = 0.99;
    light.set_flags(PixelFlags::from_fn(size, |idx| {
        if idx == at(10, 12) {
            QualityFlags::NO_DATA
        } else {
            QualityFlags::default()
        }
    }));
    masters.calibrate(&mut light).unwrap();

    let flags = light.flags().unwrap();
    let bytes = flags.bytes();
    for flag in [
        QualityFlags::NO_DATA,
        QualityFlags::SATURATED,
        QualityFlags::DEFECT,
        QualityFlags::REPAIRED,
    ] {
        let recount = bytes
            .iter()
            .filter(|&&byte| QualityFlags::from_byte(byte).intersects(flag))
            .count();
        assert!(recount > 0, "{flag:?} was set somewhere");
        assert_eq!(
            flags.count(flag),
            u64::try_from(recount).unwrap(),
            "{flag:?}"
        );
    }
    assert!(flags.at(at(2, 10)).intersects(QualityFlags::SATURATED));
    assert!(flags.at(at(4, 4)).intersects(QualityFlags::NO_DATA));
    assert!(flags.at(at(10, 12)).intersects(QualityFlags::REPAIRED));
    assert!(flags.at(at(8, 8)).intersects(QualityFlags::DEFECT));
    assert_eq!(
        flags.at(at(12, 3)),
        QualityFlags::DEFECT.union(QualityFlags::REPAIRED)
    );
    assert_eq!(flags.count(QualityFlags::FLAT_FLOOR), 0);
}
