//! The `Auto` model choice by GRIC: it settles on the fewest parameters that fit, takes no model
//! for a blend, honours the caller's accuracy gate, keeps a model that fit when another fails, and
//! reports every model's reason when none fits.

use glam::DVec2;

use crate::internals::synthetic::transforms::{StarScatter, add_star_noise};
use crate::registration::distortion::sip::SipConfig;
use crate::registration::distortion::sip::sip_order::SipOrder;
use crate::registration::error::{FailedModel, ModelFailure, RegistrationError};
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::tests::helpers::{self, FWHM_TIGHT, FieldMotion, map_stars};
use crate::registration::transform::linear_model::LinearModel;
use crate::registration::transform::{Transform, TransformType};
use crate::registration::transform_model::{ModelChoice, TransformModel};
use crate::star_detection::star::Star;

/// Each truth fits exactly with its own model and leaves every simpler one pixels off on stars of
/// position σ 0.01 px, so GRIC takes the truth's model and none more general.
#[test]
fn auto_selects_the_simplest_adequate_model() {
    let ref_stars = StarScatter {
        count: 90,
        side: 2000.0,
        seed: 101_010,
    }
    .stars(FWHM_TIGHT);
    let registrar = Registrar::new(RegistrationConfig {
        model: TransformModel::default(),
        matching: helpers::matching_config(6),
        ..Default::default()
    });
    let reference = registrar.reference(ref_stars.clone()).unwrap();

    // Rigid (rotation + translation, scale exactly 1.0) → Euclidean, NOT Similarity.
    let euclid = map_stars(
        &ref_stars,
        &FieldMotion {
            offset: DVec2::new(40.0, -25.0),
            angle_deg: 0.8,
            scale: 1.0,
        }
        .about(1000.0),
    );
    let result = reference.register(&euclid).expect("euclidean auto");
    assert_eq!(
        result.warp().linear().transform_type(),
        TransformType::Euclidean,
        "scale-1 rigid set should select Euclidean, got {:?}",
        result.warp().linear().transform_type()
    );

    // Uniform scale ≠ 1 → Euclidean can't fit the scale → Similarity.
    let sim = map_stars(
        &ref_stars,
        &FieldMotion {
            offset: DVec2::new(30.0, -20.0),
            angle_deg: 0.5,
            scale: 1.002,
        }
        .about(1000.0),
    );
    let result = reference.register(&sim).expect("similarity auto");
    assert_eq!(
        result.warp().linear().transform_type(),
        TransformType::Similarity,
        "uniformly-scaled set should select Similarity, got {:?}",
        result.warp().linear().transform_type()
    );

    // Anisotropic scale (shear-like) → Euclidean/Similarity fail → Affine, NOT Homography.
    let affine = map_stars(
        &ref_stars,
        &Transform::affine([1.003, 0.0, 20.0, 0.0, 0.998, -15.0]),
    );
    let result = reference.register(&affine).expect("affine auto");
    assert_eq!(
        result.warp().linear().transform_type(),
        TransformType::Affine,
        "anisotropic set should select Affine (not jump to Homography), got {:?}",
        result.warp().linear().transform_type()
    );

    // Perspective → no linear model fits → Homography.
    let homog = map_stars(
        &ref_stars,
        &Transform::homography([1.0, 0.0, 25.0, 0.0, 1.0, -18.0, 1e-5, 5e-6]),
    );
    let result = reference.register(&homog).expect("homography auto");
    assert_eq!(
        result.warp().linear().transform_type(),
        TransformType::Homography,
        "perspective set should select Homography, got {:?}",
        result.warp().linear().transform_type()
    );
}

/// One blend among 50 true pairs buys no model. 50 stars under a rotation, exact to σ 0.01 px, and
/// one more whose target sits 4 px off: the robust fit's gate drops the blend, the Euclidean fit is
/// exact on the rest, and GRIC takes it. A least-squares ladder read 0.57 px RMS from the blend and
/// climbed to an affine map.
#[test]
fn a_blend_buys_no_model() {
    let ref_stars = StarScatter {
        count: 51,
        side: 2000.0,
        seed: 4242,
    }
    .stars(FWHM_TIGHT);
    let truth = FieldMotion {
        offset: DVec2::new(12.0, -5.0),
        angle_deg: 0.4,
        scale: 1.0,
    }
    .about(1000.0);
    let mut target = map_stars(&ref_stars, &truth);
    target[50].pos += DVec2::new(4.0, 0.0);
    let config = RegistrationConfig {
        model: TransformModel::default(),
        matching: helpers::matching_config(6),
        ..Default::default()
    };
    let result = Registrar::new(config)
        .register(&ref_stars, &target)
        .expect("registers");
    assert_eq!(
        result.warp().linear().transform_type(),
        TransformType::Euclidean
    );
    assert_eq!(result.matches().len(), 50);
    assert!(result.matches().iter().all(|m| m.idxs.reference != 50));
    for p in [DVec2::ZERO, DVec2::splat(2000.0)] {
        assert!(result.warp().linear().apply(p).distance(truth.apply(p)) <= 1e-9);
    }
}

/// GRIC weighs fit against degrees of freedom; the caller's accuracy gate is a requirement. On 90
/// stars of position σ 0.5 px, an anisotropy of 5e-4 across 2000 px leaves the Euclidean fit about
/// 0.2 px RMS, `z²` ≈ 0.08 a pair against the affine map's exact fit: 90·0.08 + 3·ln 360 ≈ 25 for
/// Euclidean, 6·ln 360 ≈ 35 for the affine map, so GRIC takes the simpler. A gate of 0.15 px
/// refuses it while the affine map passes, and the affine map is the answer; a Euclidean model
/// asked for by name has no other to fall back on and is refused with its RMS.
#[test]
fn a_tight_accuracy_gate_is_a_requirement_gric_honours() {
    let ref_stars: Vec<Star> = StarScatter {
        count: 90,
        side: 2000.0,
        seed: 101_010,
    }
    .stars(FWHM_TIGHT)
    .into_iter()
    .map(|star| Star {
        pos_sigma: 0.5,
        ..star
    })
    .collect();
    let target = map_stars(
        &ref_stars,
        &Transform::affine([1.000_25, 0.0, 20.0, 0.0, 0.999_75, -15.0]),
    );
    let config = RegistrationConfig {
        model: TransformModel::default(),
        matching: helpers::matching_config(6),
        ..Default::default()
    };

    let relaxed = Registrar::new(config.clone())
        .register(&ref_stars, &target)
        .expect("relaxed gate");
    assert_eq!(
        relaxed.warp().linear().transform_type(),
        TransformType::Euclidean
    );
    let euclidean_rms = relaxed.rms_error_px();
    assert!(
        (0.15..=0.3).contains(&euclidean_rms),
        "the fixture must leave the Euclidean fit past the strict gate, got {euclidean_rms}"
    );

    let strict = RegistrationConfig {
        max_rms_error_px: 0.15,
        ..config
    };
    let fixed = Registrar::new(RegistrationConfig {
        model: TransformModel::Plain(ModelChoice::Fixed(TransformType::Euclidean)),
        ..strict.clone()
    })
    .register(&ref_stars, &target);
    let Err(RegistrationError::AccuracyTooLow {
        rms_error,
        max_allowed,
    }) = fixed
    else {
        panic!("a fixed model past the gate is refused, not {fixed:?}");
    };
    assert_eq!((rms_error, max_allowed), (euclidean_rms, 0.15));

    let strict = Registrar::new(strict)
        .register(&ref_stars, &target)
        .expect("a tight gate must take the model that meets it, not fail on the one GRIC prefers");
    assert_eq!(
        strict.warp().linear().transform_type(),
        TransformType::Affine
    );
    assert!(strict.rms_error_px() <= 1e-9, "{}", strict.rms_error_px());
}

/// A model that fit is a candidate even when another fails: reporting the failure would lose a
/// usable alignment and drop the frame in the pipeline. A SIP correction of order 5 needs 3 × 18 =
/// 54 pairs, which 40 stars cannot supply: an affine map asked for under one fails, and under
/// `Auto` the plain models compete, every star matched.
#[test]
fn a_frame_too_sparse_for_its_sip_registers_by_a_plain_model() {
    let ref_stars = StarScatter {
        count: 40,
        side: 2000.0,
        seed: 5150,
    }
    .stars(FWHM_TIGHT);
    let target = add_star_noise(
        &map_stars(
            &ref_stars,
            &Transform::affine([1.0006, 0.0, 20.0, 0.0, 0.9994, -15.0]),
        ),
        1.2,
        12,
    );
    let register = |choice| {
        Registrar::new(RegistrationConfig {
            model: TransformModel::WithSip(
                choice,
                SipConfig {
                    max_order: SipOrder::Five,
                    ..Default::default()
                },
            ),
            ..Default::default()
        })
        .register(&ref_stars, &target)
    };
    let fixed = register(ModelChoice::Fixed(LinearModel::Affine));
    assert!(
        matches!(
            fixed,
            Err(RegistrationError::Model(ModelFailure::TooFewSipPoints {
                found: 40,
                required: 54
            }))
        ),
        "{fixed:?}"
    );
    let result = register(ModelChoice::Auto).expect("the plain models fit");
    assert_eq!(result.matches().len(), 40);
    let warp = result.into_warp();
    assert!(warp.sip().is_none(), "{warp:?}");
}

/// When no model fits, every model's reason reaches the caller, each with its own count, on one
/// line.
#[test]
fn every_model_failing_reports_every_reason() {
    let error = RegistrationError::EveryModelFailed {
        failures: [
            (TransformType::Euclidean, 31),
            (TransformType::Similarity, 33),
            (TransformType::Affine, 35),
        ]
        .map(|(model, found)| FailedModel {
            model,
            failure: ModelFailure::TooFewSipPoints {
                found,
                required: 54,
            },
        })
        .to_vec(),
    };
    let message = error.to_string();
    for (model, found) in [("Euclidean", "31"), ("Similarity", "33"), ("Affine", "35")] {
        assert!(message.contains(model), "{model} missing from {message}");
        assert!(message.contains(found), "{found} missing from {message}");
    }
    assert!(!message.contains('\n'), "must stay one line: {message}");
}
