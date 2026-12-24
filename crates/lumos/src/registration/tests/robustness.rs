//! Registration of star catalogs whose correspondence is known: every model, noise, missing and
//! spurious stars, partial overlap, large rotations and scales, and the smallest catalogs.

use common::{Libm, par};
use glam::DVec2;
use rayon::prelude::*;

use crate::internals::synthetic::transforms::{StarScatter, add_star_noise};
use crate::registration::distortion::sip::SipConfig;
use crate::registration::distortion::sip::sip_order::SipOrder;
use crate::registration::error::{ModelFailure, RegistrationCatalog, RegistrationError};
use crate::registration::final_fit::FitModel;
use crate::registration::final_fit::fit_catalogs::FitCatalogs;
use crate::registration::match_idxs::MatchIdxs;
use crate::registration::model_search::ModelSearch;
use crate::registration::point_pairs::PointPairs;
use crate::registration::prepared_pair::PreparedPair;
use crate::registration::ransac::RansacEstimator;
use crate::registration::ransac::ransac_config::RansacConfig;
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::tests::helpers::{
    self, FWHM_NORMAL, FieldMotion, map_stars, max_deviation,
};
use crate::registration::transform::linear_model::LinearModel;
use crate::registration::transform::{Transform, TransformType};
use crate::registration::transform_model::{ModelChoice, TransformModel};
use crate::registration::tuning;
use crate::star_detection::star::Star;
use common::Rng;

/// How far an exact fit may stray, in pixels, anywhere on the field.
///
/// On exact positions the consensus set is every true pair and the refit is exact but for rounding:
/// Hartley-normalized coordinates keep the condition number in the hundreds, and f64 rounding of
/// coordinates up to 3000 px is 4.5e-13 px, so the fit is good to ~1e-10 px.
const EXACT_FIT_PX: f64 = 1e-10;

/// One registration of a synthetic catalog against a known reference → target transform.
#[derive(Debug, Clone)]
struct Scenario {
    name: &'static str,
    model: TransformType,
    truth: Transform,
    stars: usize,
    side: f64,
    seed: u64,
    noise: f64,
    missing: f64,
    spurious: usize,
    /// Keep only target stars inside `[50, side − 50]²`, as a frame of the same size would.
    overlap: bool,
    unconstrained: bool,
    min_matches: usize,
}

/// The two catalogs and the true pairs between them.
#[derive(Debug)]
struct Catalogs {
    reference: Vec<Star>,
    target: Vec<Star>,
    pairs: Vec<MatchIdxs>,
}

impl Scenario {
    fn new(name: &'static str, model: TransformType, truth: Transform) -> Self {
        Self {
            name,
            model,
            truth,
            stars: 100,
            side: 2000.0,
            seed: 1,
            noise: 0.0,
            missing: 0.0,
            spurious: 0,
            overlap: false,
            unconstrained: false,
            min_matches: 4,
        }
    }

    fn catalogs(&self) -> Catalogs {
        let reference = StarScatter {
            count: self.stars,
            side: self.side,
            seed: self.seed,
        }
        .stars(FWHM_NORMAL);
        let images = add_star_noise(
            &map_stars(&reference, &self.truth),
            self.noise,
            self.seed + 1,
        );
        let mut drop = Rng::seeded(self.seed + 2);
        let inside = |star: &Star| {
            let range = 50.0..=self.side - 50.0;
            !self.overlap || (range.contains(&star.pos.x) && range.contains(&star.pos.y))
        };
        let mut target = Vec::new();
        let mut pairs = Vec::new();
        for (idx, star) in images.into_iter().enumerate() {
            if inside(&star) && drop.unit_f64() >= self.missing {
                pairs.push(MatchIdxs {
                    reference: idx,
                    target: target.len(),
                });
                target.push(star);
            }
        }
        target.extend(
            StarScatter {
                count: self.spurious,
                side: self.side,
                seed: self.seed + 3,
            }
            .spurious(FWHM_NORMAL),
        );
        Catalogs {
            reference,
            target,
            pairs,
        }
    }

    fn config(&self) -> RegistrationConfig {
        let mut config = RegistrationConfig {
            model: TransformModel::Plain(ModelChoice::Fixed(self.model)),
            matching: helpers::matching_config(self.min_matches),
            ..Default::default()
        };
        if self.unconstrained {
            config.ransac = RansacConfig {
                max_rotation_rad: None,
                scale_range: None,
                ..Default::default()
            };
        }
        config
    }

    /// Register, and hold the result to the truth.
    ///
    /// The matched pairs are exactly the true ones: every star with an image, none of the spurious
    /// ones (appended after the true images), and no star whose image left the frame. The noise
    /// here is at most 0.5 px per axis, inside the 3.03 px recovery radius of `FWHM_NORMAL`.
    ///
    /// The fit is held to [`EXACT_FIT_PX`] on exact positions. With noise of amplitude `a`, so
    /// `σ = a/√3` per axis, a least-squares fit's error at a point is `σ·√h` for the point's
    /// leverage `h`. For `n` pairs spread uniformly over a square and points inside its bounds,
    /// `h ≤ (1 + 3u² + 3v²)/n ≤ 7/n` for a model linear in the coordinates, and the homography's
    /// linearized `u², uv` terms raise that to 21/n. Five σ per axis, √2 for the distance, checked
    /// over the box the paired reference stars span.
    fn check(&self) {
        let catalogs = self.catalogs();
        let result = Registrar::new(self.config())
            .register(&catalogs.reference, &catalogs.target)
            .unwrap_or_else(|error| panic!("{}: {error}", self.name));
        let found = result.warp().linear();
        assert_eq!(found.transform_type(), self.model, "{}", self.name);

        let mut matched: Vec<MatchIdxs> = result.matches().iter().map(|m| m.idxs).collect();
        matched.sort_by_key(|m| (m.reference, m.target));
        assert_eq!(matched, catalogs.pairs, "{}: matched pairs", self.name);

        let deviation = max_deviation(
            &found,
            &self.truth,
            catalogs
                .pairs
                .iter()
                .map(|pair| catalogs.reference[pair.reference].pos),
        );
        let bound = if self.noise == 0.0 {
            EXACT_FIT_PX
        } else {
            let leverage = if self.model == TransformType::Homography {
                21.0
            } else {
                7.0
            };
            5.0 * (self.noise / 3f64.sqrt()) * (2.0 * leverage / catalogs.pairs.len() as f64).sqrt()
        };
        assert!(
            deviation <= bound,
            "{}: the fit strays {deviation} px from the truth, bound {bound}",
            self.name
        );
        if self.noise == 0.0 {
            assert!(
                result.rms_error_px() <= EXACT_FIT_PX,
                "{}: rms {}",
                self.name,
                result.rms_error_px()
            );
        }
    }
}

fn run(scenarios: &[Scenario]) {
    for scenario in scenarios {
        scenario.check();
    }
}

/// Every model recovers its own transform exactly, and an over-parameterized model recovers a
/// simpler one: a similarity of Euclidean data has scale 1.
#[test]
fn every_model_recovers_an_exact_transform() {
    use TransformType::*;
    let translation = Scenario {
        stars: 50,
        side: 1000.0,
        ..Scenario::new(
            "translation",
            Translation,
            Transform::translation(DVec2::new(25.5, -15.3)),
        )
    };
    run(&[
        translation,
        Scenario {
            stars: 60,
            seed: 7,
            ..Scenario::new(
                "large translation",
                Translation,
                Transform::translation(DVec2::new(200.0, -150.0)),
            )
        },
        Scenario::new(
            "rotation about the centre",
            Euclidean,
            FieldMotion {
                offset: DVec2::ZERO,
                angle_deg: 0.5,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "rotation and translation",
            Euclidean,
            FieldMotion {
                offset: DVec2::new(35.0, 25.0),
                angle_deg: 0.5,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "similarity",
            Similarity,
            FieldMotion {
                offset: DVec2::new(15.0, -10.0),
                angle_deg: 0.3,
                scale: 1.002,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "differential scale",
            Affine,
            Transform::affine([1.002, 0.0, 10.0, 0.0, 0.998, -5.0]),
        ),
        Scenario::new(
            "shear",
            Affine,
            Transform::affine([1.0, 0.003, 10.0, 0.0, 1.0, -5.0]),
        ),
        Scenario::new(
            "rotation and differential scale",
            Affine,
            Transform::affine([
                1.003 * 0.4f64.to_radians().libm_cos(),
                -0.997 * 0.4f64.to_radians().libm_sin(),
                20.0,
                1.003 * 0.4f64.to_radians().libm_sin(),
                0.997 * 0.4f64.to_radians().libm_cos(),
                -12.0,
            ]),
        ),
        Scenario::new(
            "mild perspective",
            Homography,
            Transform::homography([1.0, 0.0, 25.0, 0.0, 1.0, -18.0, 1e-5, 5e-6]),
        ),
        Scenario::new(
            "perspective and rotation",
            Homography,
            Transform::homography([
                0.3f64.to_radians().libm_cos(),
                -0.3f64.to_radians().libm_sin(),
                30.0,
                0.3f64.to_radians().libm_sin(),
                0.3f64.to_radians().libm_cos(),
                -20.0,
                2e-5,
                1e-5,
            ]),
        ),
        Scenario::new(
            "similarity model on Euclidean data",
            Similarity,
            FieldMotion {
                offset: DVec2::new(20.0, 15.0),
                angle_deg: 0.6,
                scale: 1.0,
            }
            .about(750.0),
        ),
        Scenario::new(
            "affine model on similarity data",
            Affine,
            FieldMotion {
                offset: DVec2::new(30.0, -20.0),
                angle_deg: 0.4,
                scale: 1.005,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "quarter-pixel translation",
            Translation,
            Transform::translation(DVec2::new(0.25, -0.25)),
        ),
        Scenario::new(
            "half-pixel translation",
            Translation,
            Transform::translation(DVec2::new(0.5, 0.5)),
        ),
        Scenario::new(
            "hundredth of a degree",
            Euclidean,
            FieldMotion {
                offset: DVec2::ZERO,
                angle_deg: 0.01,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "scale of 1.0005",
            Similarity,
            FieldMotion {
                offset: DVec2::ZERO,
                angle_deg: 0.0,
                scale: 1.0005,
            }
            .about(1000.0),
        ),
        Scenario {
            stars: 200,
            side: 3000.0,
            min_matches: 8,
            ..Scenario::new(
                "dense field, large shift and scale",
                Similarity,
                FieldMotion {
                    offset: DVec2::new(150.0, -100.0),
                    angle_deg: 0.0,
                    scale: 1.008,
                }
                .about(1500.0),
            )
        },
    ]);
}

/// A rotation or scale far from the identity registers once RANSAC's plausibility limits are
/// lifted.
#[test]
fn large_rotations_and_scales_register() {
    use TransformType::*;
    let large = |name, model, truth| Scenario {
        unconstrained: true,
        ..Scenario::new(name, model, truth)
    };
    run(&[
        large(
            "45°",
            Euclidean,
            FieldMotion {
                offset: DVec2::new(20.0, -15.0),
                angle_deg: 45.0,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        large(
            "90°",
            Euclidean,
            FieldMotion {
                offset: DVec2::ZERO,
                angle_deg: 90.0,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        large(
            "−45°",
            Euclidean,
            FieldMotion {
                offset: DVec2::new(-10.0, 25.0),
                angle_deg: -45.0,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        large(
            "scale 2",
            Similarity,
            FieldMotion {
                offset: DVec2::ZERO,
                angle_deg: 0.0,
                scale: 2.0,
            }
            .about(1000.0),
        ),
        large(
            "scale ½",
            Similarity,
            FieldMotion {
                offset: DVec2::ZERO,
                angle_deg: 0.0,
                scale: 0.5,
            }
            .about(1000.0),
        ),
        large(
            "scale 1.5 at 30°",
            Similarity,
            FieldMotion {
                offset: DVec2::new(50.0, -30.0),
                angle_deg: 30.0,
                scale: 1.5,
            }
            .about(1000.0),
        ),
    ]);
}

/// A meridian flip turns the field by 180° and an alt-az session by any angle: under the default
/// limits, which set no rotation limit, both register exactly for a rigid and a similarity model.
#[test]
fn a_meridian_flip_registers_under_the_default_limits() {
    use TransformType::*;
    run(&[
        Scenario::new(
            "180°",
            Euclidean,
            FieldMotion {
                offset: DVec2::new(12.0, -7.0),
                angle_deg: 180.0,
                scale: 1.0,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "180° at scale 1.01",
            Similarity,
            FieldMotion {
                offset: DVec2::new(-30.0, 4.0),
                angle_deg: 180.0,
                scale: 1.01,
            }
            .about(1000.0),
        ),
        Scenario::new(
            "37°",
            Euclidean,
            FieldMotion {
                offset: DVec2::new(5.0, 9.0),
                angle_deg: 37.0,
                scale: 1.0,
            }
            .about(1000.0),
        ),
    ]);
}

/// A mirrored field turns every triangle the other way, so no true triangle pair agrees and the
/// field is refused, under the affine model that could map it too.
#[test]
fn a_mirrored_field_is_refused() {
    let scenario = Scenario::new(
        "mirror",
        TransformType::Affine,
        Transform::affine([-1.0, 0.0, 2000.0, 0.0, 1.0, 0.0]),
    );
    let catalogs = scenario.catalogs();
    let error = Registrar::new(scenario.config())
        .register(&catalogs.reference, &catalogs.target)
        .unwrap_err();
    assert!(
        matches!(
            error,
            RegistrationError::NoMatchingPatterns { .. }
                | RegistrationError::Model(ModelFailure::TooFewInliers { .. })
        ),
        "{error}"
    );
}

/// Missing and spurious stars are left out of the match, and the fit stays exact.
#[test]
fn missing_and_spurious_stars_are_left_out() {
    use TransformType::*;
    let shift = |x, y| Transform::translation(DVec2::new(x, y));
    run(&[
        Scenario {
            spurious: 10,
            seed: 11,
            ..Scenario::new("10% spurious", Translation, shift(30.0, -20.0))
        },
        Scenario {
            missing: 0.1,
            seed: 12,
            ..Scenario::new("10% missing", Translation, shift(25.0, 15.0))
        },
        Scenario {
            missing: 0.1,
            spurious: 10,
            seed: 13,
            ..Scenario::new("10% of each", Translation, shift(40.0, -30.0))
        },
        Scenario {
            stars: 80,
            spurious: 16,
            seed: 14,
            ..Scenario::new(
                "20% spurious, rotated",
                Euclidean,
                FieldMotion {
                    offset: DVec2::new(35.0, 25.0),
                    angle_deg: 0.5,
                    scale: 1.0,
                }
                .about(1000.0),
            )
        },
        Scenario {
            spurious: 15,
            seed: 15,
            ..Scenario::new(
                "affine with spurious stars",
                Affine,
                Transform::affine([1.01, 0.005, 40.0, 0.0, 0.99, -25.0]),
            )
        },
        Scenario {
            stars: 120,
            spurious: 20,
            seed: 16,
            min_matches: 6,
            ..Scenario::new(
                "homography with spurious stars",
                Homography,
                Transform::homography([
                    0.3f64.to_radians().libm_cos(),
                    -0.3f64.to_radians().libm_sin(),
                    30.0,
                    0.3f64.to_radians().libm_sin(),
                    0.3f64.to_radians().libm_cos(),
                    -20.0,
                    2e-5,
                    1e-5,
                ]),
            )
        },
    ]);
}

/// A target that sees only part of the reference field: the match holds exactly the stars both
/// frames contain.
#[test]
fn partial_overlap_matches_only_the_shared_stars() {
    use TransformType::*;
    let overlapping = |name, model, truth, seed| Scenario {
        overlap: true,
        seed,
        stars: 150,
        ..Scenario::new(name, model, truth)
    };
    run(&[
        overlapping(
            "75%",
            Translation,
            Transform::translation(DVec2::new(500.0, 0.0)),
            21,
        ),
        overlapping(
            "50%",
            Translation,
            Transform::translation(DVec2::new(1000.0, 0.0)),
            22,
        ),
        // As many stars of its own as the reference has outside the overlap.
        Scenario {
            spurious: 125,
            ..overlapping(
                "17%",
                Translation,
                Transform::translation(DVec2::new(1650.0, 0.0)),
                25,
            )
        },
        overlapping(
            "diagonal",
            Translation,
            Transform::translation(DVec2::new(400.0, 400.0)),
            23,
        ),
        overlapping(
            "rotated",
            Euclidean,
            FieldMotion {
                offset: DVec2::new(600.0, 0.0),
                angle_deg: 0.5,
                scale: 1.0,
            }
            .about(1000.0),
            24,
        ),
    ]);
}

/// A shallow frame registers to a deep one: 150 stars against their own 20 brightest, moved. The
/// deep frame's triangles over all its stars join neighbours the shallow one does not see, so both
/// sides form theirs over 20.
#[test]
fn a_shallow_frame_registers_to_a_deep_one() {
    let truth = FieldMotion {
        offset: DVec2::new(35.0, -20.0),
        angle_deg: 2.0,
        scale: 1.0,
    }
    .about(1000.0);
    for seed in 0..20 {
        let deep: Vec<Star> = StarScatter {
            count: 150,
            side: 2000.0,
            seed,
        }
        .stars(FWHM_NORMAL)
        .into_iter()
        .enumerate()
        .map(|(idx, star)| star.with_flux(1000.0 - idx as f32))
        .collect();
        let shallow = map_stars(&deep[..20], &truth);
        let registrar = Registrar::new(RegistrationConfig::default());
        for (reference, target) in [(&deep, &shallow), (&shallow, &deep)] {
            let result = registrar
                .register(reference, target)
                .unwrap_or_else(|error| panic!("seed {seed}: {error}"));
            assert!(
                result
                    .matches()
                    .iter()
                    .map(|star_match| star_match.idxs)
                    .eq((0..20).map(|idx| MatchIdxs {
                        reference: idx,
                        target: idx
                    })),
                "seed {seed}"
            );
        }
    }
}

/// Twelve stars a frame of which eight are shared, over ten fields: triangles match fewer than the
/// eight pairs a fit needs in some of them, and the fit finds all eight in every one.
#[test]
fn eight_shared_stars_of_twelve_register() {
    let truth = Transform::translation(DVec2::new(30.0, -18.0));
    let field = |seed| {
        StarScatter {
            count: 12,
            side: 2000.0,
            seed,
        }
        .stars(FWHM_NORMAL)
    };
    let registrar = Registrar::new(RegistrationConfig::default());
    let mut fewest = usize::MAX;
    for seed in 0..10 {
        let reference = field(2 * seed);
        let mut target = map_stars(&reference, &truth);
        target[8..].copy_from_slice(&field(2 * seed + 1)[8..]);
        let catalog = registrar.reference(reference).unwrap();
        let pair = PreparedPair::new(&catalog, &target).unwrap();
        fewest = fewest.min(pair.matches().len());
        let result = catalog.register(&target).unwrap();
        let matched: Vec<usize> = result
            .matches()
            .iter()
            .map(|star_match| star_match.idxs.reference)
            .collect();
        assert_eq!(matched, (0..8).collect::<Vec<_>>(), "seed {seed}");
    }
    assert!(fewest < 8, "triangles match all eight in every field");
}

/// A linear model under a SIP correction registers from its own sample, the 1 to 3 matches a
/// homography cannot be drawn from: the fit then finds all 20 pairs, over the 9 an order of 2
/// asks for and under the 36 of an order of 4.
#[test]
fn a_corrected_model_registers_from_its_own_sample() {
    let truth = Transform::translation(DVec2::new(30.0, -18.0));
    let reference = StarScatter {
        count: 20,
        side: 2000.0,
        seed: 3,
    }
    .stars(FWHM_NORMAL);
    let target = map_stars(&reference, &truth);
    let registrar = Registrar::new(RegistrationConfig::default());
    let catalog = registrar.reference(reference).unwrap();
    let pair = PreparedPair::new(&catalog, &target).unwrap();
    let matches = pair.matches();
    let fit = |linear, match_count: usize, order| {
        let sip = SipConfig {
            max_order: order,
            ..Default::default()
        };
        pair.search(&matches[..match_count]).fit(
            TransformModel::WithSip(ModelChoice::Fixed(linear), sip),
            catalog.origin(),
        )
    };
    for (linear, match_count) in [
        (LinearModel::Translation, 1),
        (LinearModel::Translation, 3),
        (LinearModel::Euclidean, 2),
        (LinearModel::Similarity, 2),
        (LinearModel::Affine, 3),
    ] {
        let fitted = fit(linear, match_count, SipOrder::Two).unwrap();
        assert_eq!(fitted.result.matches().len(), 20, "{linear:?}");
    }
    let refused = fit(LinearModel::Translation, 3, SipOrder::Four).unwrap_err();
    assert!(
        matches!(
            refused,
            RegistrationError::Model(ModelFailure::TooFewSipPoints {
                found: 20,
                required: 36
            })
        ),
        "{refused:?}"
    );
}

/// Two unrelated skies do not register, by any preset. Of 2000 stars each over 6000 × 6000 px, a
/// few dozen always pair up within the recovery radius under some transform, and before the pairs
/// were held against chance 13 such skies of 200 did register.
#[test]
fn unrelated_skies_do_not_register() {
    assert_unrelated_skies_are_refused(RegistrationConfig::default());
}

#[test]
fn unrelated_skies_do_not_register_in_a_wide_field() {
    assert_unrelated_skies_are_refused(RegistrationConfig::wide_field());
}

/// `config` refuses 40 pairs of unrelated skies, some of them by chance alone.
fn assert_unrelated_skies_are_refused(config: RegistrationConfig) {
    let sky = |seed| {
        StarScatter {
            count: 2000,
            side: 6000.0,
            seed,
        }
        .stars(FWHM_NORMAL)
    };
    let registrar = Registrar::new(config);
    let refused_by_chance = par::into_iter(0..40_u64)
        .filter(|&seed| {
            let error = registrar
                .register(&sky(seed), &sky(1000 + seed))
                .expect_err("two skies");
            match error {
                RegistrationError::Model(ModelFailure::ByChance { .. }) => true,
                RegistrationError::EveryModelFailed { failures } => failures
                    .iter()
                    .any(|failed| matches!(failed.failure, ModelFailure::ByChance { .. })),
                _ => false,
            }
        })
        .count();
    assert!(refused_by_chance > 0, "no pair of skies reached the test");
}

/// Position noise moves the fit by no more than its least-squares error.
#[test]
fn noisy_positions_fit_within_their_noise() {
    use TransformType::*;
    run(&[
        Scenario {
            noise: 0.5,
            seed: 31,
            ..Scenario::new(
                "similarity, ±0.5 px",
                Similarity,
                FieldMotion {
                    offset: DVec2::new(15.0, -10.0),
                    angle_deg: 0.3,
                    scale: 1.002,
                }
                .about(1000.0),
            )
        },
        Scenario {
            noise: 0.3,
            missing: 0.1,
            spurious: 5,
            seed: 32,
            ..Scenario::new(
                "Euclidean, ±0.3 px, 10% missing, 5 spurious",
                Euclidean,
                FieldMotion {
                    offset: DVec2::new(45.0, -30.0),
                    angle_deg: 1.0,
                    scale: 1.0,
                }
                .about(1000.0),
            )
        },
        Scenario {
            noise: 0.5,
            overlap: true,
            stars: 150,
            seed: 33,
            ..Scenario::new(
                "Euclidean, ±0.5 px, 60% overlap",
                Euclidean,
                FieldMotion {
                    offset: DVec2::new(800.0, 0.0),
                    angle_deg: 0.5,
                    scale: 1.0,
                }
                .about(1000.0),
            )
        },
        Scenario {
            noise: 0.4,
            missing: 0.1,
            seed: 34,
            ..Scenario::new(
                "affine, ±0.4 px, 10% missing",
                Affine,
                Transform::affine([1.005, 0.003, 30.0, 0.0, 0.995, 20.0]),
            )
        },
        Scenario {
            noise: 0.3,
            overlap: true,
            stars: 150,
            seed: 35,
            min_matches: 6,
            ..Scenario::new(
                "homography, ±0.3 px, 85% overlap",
                Homography,
                Transform::homography([1.0, 0.002, 300.0, -0.001, 1.0, -20.0, 2e-5, 1e-5]),
            )
        },
    ]);
}

/// The smallest catalogs that register: six stars for a translation and eight for a similarity,
/// at `min_matches` 3; three stars, below a similarity's gate of four, are refused before matching.
#[test]
fn the_smallest_catalogs_register_and_three_stars_do_not() {
    let small = |name, model, truth, stars| Scenario {
        stars,
        side: 1000.0,
        min_matches: 3,
        ..Scenario::new(name, model, truth)
    };
    run(&[
        small(
            "six stars",
            TransformType::Translation,
            Transform::translation(DVec2::new(15.0, -10.0)),
            6,
        ),
        small(
            "eight stars",
            TransformType::Similarity,
            FieldMotion {
                offset: DVec2::new(10.0, -8.0),
                angle_deg: 0.5,
                scale: 1.01,
            }
            .about(500.0),
            8,
        ),
    ]);

    let three = small(
        "three stars",
        TransformType::Similarity,
        Transform::translation(DVec2::new(10.0, 5.0)),
        3,
    );
    let catalogs = three.catalogs();
    let result = Registrar::new(three.config()).register(&catalogs.reference, &catalogs.target);
    assert!(
        matches!(
            result,
            Err(RegistrationError::TooFewStars {
                catalog: RegistrationCatalog::Reference,
                found: 3,
                required: 4
            })
        ),
        "expected TooFewStars {{ found: 3 }}, got {result:?}"
    );
}

/// A fit is held to `min_matches` after the final fit, not only the matcher. Twelve matches of
/// which three agree on a translation: RANSAC fits the three exactly, the RMS is zero, and the
/// final fit has no star within reach of the others, so it rests on 3 pairs where 8 are asked.
#[test]
fn a_fit_on_fewer_inliers_than_min_matches_is_refused() {
    let shift = DVec2::new(4.0, -2.0);
    let reference: Vec<DVec2> = (0..12u8)
        .map(|i| DVec2::new(40.0 * f64::from(i % 4), 40.0 * f64::from(i / 4)))
        .collect();
    let target: Vec<DVec2> = reference
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            if i < 3 {
                p + shift
            } else {
                DVec2::new(
                    900.0 + 37.0 * f64::from(i as u8),
                    700.0 - 53.0 * f64::from(i as u8),
                )
            }
        })
        .collect();
    let mut config = RegistrationConfig {
        model: TransformModel::Plain(ModelChoice::Fixed(TransformType::Translation)),
        ..RegistrationConfig::default()
    };
    config.ransac.seed = 1;
    let as_stars = |points: &[DVec2]| points.iter().map(|&p| Star::at(p)).collect::<Vec<_>>();
    let catalogs = FitCatalogs::new(&as_stars(&reference), &as_stars(&target));
    let search = ModelSearch {
        pairs: PointPairs { reference, target },
        confidences: vec![1.0; 12],
        catalogs: &catalogs,
        ransac: RansacEstimator::new(config.ransac, 1.0),
        recovery_radius: tuning::recovery_radius(1.0),
        min_matches: config.matching.min_matches,
        max_rms_error_px: config.max_rms_error_px,
    };
    let error = search
        .estimate_and_refine(FitModel::Plain(TransformType::Translation))
        .unwrap_err();
    assert!(
        matches!(
            error,
            ModelFailure::TooFewInliers {
                found: 3,
                required: 8
            }
        ),
        "{error:?}"
    );
}
