//! SIP distortion recovery through the full `register()` path: a known radial distortion is
//! recovered to the frame's corners, against a plain registration of the same field.

use common::Libm;
use glam::DVec2;

use crate::internals::synthetic::distortion::RadialField;
use crate::internals::synthetic::transforms::{StarScatter, poss_to_stars};
use crate::registration::distortion::sip::sip_order::SipOrder;
use crate::registration::distortion::sip::{SipConfig, SipPolynomial};
use crate::registration::registrar::Registrar;
use crate::registration::registration_config::RegistrationConfig;
use crate::registration::registration_result::RegistrationResult;
use crate::registration::tests::helpers;
use crate::registration::transform::linear_model::LinearModel;
use crate::registration::transform::{Transform, TransformType};
use crate::registration::transform_model::{ModelChoice, TransformModel};
use crate::registration::warp_transform::WarpTransform;
use crate::star_detection::star::Star;
use common::Rng;

/// A shift with a cubic barrel field before it, `d·1e-8·|d|²` about (512, 512), 3 to 4 px at the
/// corners, on 120 stars. With SIP of order 3 about the field's centre the warp is the field: GRIC
/// takes a rotation and the correction, every pair is matched and the warp lands on every star and
/// point of the frame to rounding. Without SIP no transform follows the field: the robust fit keeps
/// 108 of the 120 pairs (measured) and still leaves 0.22 px on them.
#[test]
fn register_with_sip_recovers_barrel_distortion() {
    let ref_pos = StarScatter {
        count: 120,
        side: 1024.0,
        seed: 42,
    }
    .poss();
    let field = RadialField {
        transform: Transform::translation(DVec2::new(7.0, -4.0)),
        ..RadialField::new(DVec2::new(512.0, 512.0), 1e-8)
    };
    let target_pos: Vec<DVec2> = ref_pos.iter().map(|&p| field.image(p)).collect();
    let ref_stars = poss_to_stars(&ref_pos, 3.0);
    let target_stars = poss_to_stars(&target_pos, 3.0);

    let base_config = RegistrationConfig {
        matching: helpers::matching_config(10),
        max_rms_error_px: 10.0,
        ..RegistrationConfig::default()
    };
    let with_sip = Registrar::new(RegistrationConfig {
        model: TransformModel::WithSip(
            ModelChoice::Auto,
            SipConfig {
                max_order: SipOrder::Three,
                reference_point: Some(field.centre),
            },
        ),
        ..base_config.clone()
    })
    .register(&ref_stars, &target_stars)
    .expect("SIP registration should succeed");
    assert_eq!(
        with_sip.warp().linear().transform_type(),
        TransformType::Euclidean
    );
    assert_eq!(with_sip.matches().len(), 120);
    let warp = with_sip.warp();
    for y in (0..=1024).step_by(128) {
        for x in (0..=1024).step_by(128) {
            let p = DVec2::new(f64::from(x), f64::from(y));
            let miss = warp.apply(p).distance(field.image(p));
            assert!(miss <= 1e-9, "at {p:?}: {miss:e}");
        }
    }

    let no_sip = Registrar::new(RegistrationConfig {
        model: TransformModel::Plain(ModelChoice::Auto),
        ..base_config
    })
    .register(&ref_stars, &target_stars)
    .expect("linear registration should succeed");
    assert!(no_sip.matches().len() < 120, "{}", no_sip.matches().len());
    assert!(no_sip.rms_error_px() > 0.1, "{}", no_sip.rms_error_px());
}

/// Two exposures through one lens, the second re-pointed: the stars of one sky, each where it falls
/// on the frame, its position off by a centroid's error.
#[derive(Debug, Clone, Copy)]
struct LensPair {
    stars: usize,
    /// The lens's cubic and quintic displacement at the frame's corner, in pixels.
    cubic_px: f64,
    quintic_px: f64,
    dither: DVec2,
    /// The position σ each star states; what its position is off by is drawn at
    /// [`POS_SIGMA`](Self::POS_SIGMA).
    stated_sigma: f64,
    seed: u64,
}

#[derive(Debug)]
struct Exposures {
    reference: Vec<Star>,
    target: Vec<Star>,
    /// The stars both hold.
    shared: usize,
}

impl Exposures {
    fn register(&self, model: TransformModel) -> RegistrationResult {
        Registrar::new(RegistrationConfig {
            model,
            ..RegistrationConfig::default()
        })
        .register(&self.reference, &self.target)
        .expect("the exposures register")
    }
}

impl LensPair {
    const FRAME: DVec2 = DVec2::new(6000.0, 4000.0);
    const POS_SIGMA: f64 = 0.1;
    /// 1000 stars through a lens that moves the corners 40 px, dithered by 30.
    const DITHERED: Self = Self {
        stars: 1000,
        cubic_px: 40.0,
        quintic_px: 0.0,
        dither: DVec2::new(30.0, 0.0),
        stated_sigma: Self::POS_SIGMA,
        seed: 1,
    };

    fn lens(&self) -> RadialField {
        let corner = Self::FRAME.length() / 2.0;
        RadialField {
            k4: self.quintic_px / corner.libm_powi(5),
            ..RadialField::new(Self::FRAME / 2.0, self.cubic_px / corner.libm_powi(3))
        }
    }

    fn exposures(&self) -> Exposures {
        let lens = self.lens();
        let mut rng = Rng::seeded(self.seed);
        let mut exposures = Exposures {
            reference: Vec::new(),
            target: Vec::new(),
            shared: 0,
        };
        for idx in 0..self.stars {
            let star = Star {
                pos_sigma: self.stated_sigma,
                ..Star::at(DVec2::ZERO)
                    .with_flux(1e4 / (idx + 1) as f32)
                    .with_fwhm(3.5)
            };
            let sky = DVec2::new(rng.unit_f64(), rng.unit_f64()) * Self::FRAME;
            let mut seen = 0;
            for (exposed, side) in [
                (sky, &mut exposures.reference),
                (sky + self.dither, &mut exposures.target),
            ] {
                let error = DVec2::new(rng.standard_normal(), rng.standard_normal());
                let pos = lens.image(exposed) + Self::POS_SIGMA * error;
                if pos.cmpge(DVec2::ZERO).all() && pos.cmple(Self::FRAME).all() {
                    side.push(star.with_pos(pos));
                    seen += 1;
                }
            }
            exposures.shared += usize::from(seen == 2);
        }
        exposures
    }

    /// The largest error of `warp` at the corners of what both frames show.
    fn corner_error(&self, warp: &WarpTransform) -> f64 {
        let lens = self.lens();
        let low = (-self.dither).max(DVec2::ZERO);
        let high = (Self::FRAME - self.dither).min(Self::FRAME);
        [
            low,
            DVec2::new(high.x, low.y),
            DVec2::new(low.x, high.y),
            high,
        ]
        .into_iter()
        .map(|corner| {
            let mut sky = corner;
            for _ in 0..50 {
                sky = corner - lens.displacement(sky);
            }
            warp.apply(corner).distance(lens.image(sky + self.dither))
        })
        .fold(0.0, f64::max)
    }
}

/// Between two exposures through one lens the field that is left is the lens's difference over the
/// dither, whose top terms a homography does not hold. A plain fit misses the corners by pixels, so
/// a polynomial of the full order fitted from it read 4 px there under the first lens and 40 under
/// the second. Raised one order at a time, with the gate opened again at each, the fit takes the
/// corners back.
#[test]
fn a_sip_fit_reaches_the_corners_of_a_strong_lens() {
    for pair in [
        LensPair {
            cubic_px: 40.0,
            quintic_px: -20.0,
            dither: DVec2::new(300.0, 0.0),
            ..LensPair::DITHERED
        },
        LensPair {
            cubic_px: 100.0,
            dither: DVec2::new(1000.0, 0.0),
            ..LensPair::DITHERED
        },
    ] {
        let exposures = pair.exposures();
        let result = exposures.register(TransformModel::default());
        assert_eq!(result.warp().sip().unwrap().order(), SipOrder::Four);
        let error = pair.corner_error(result.warp());
        assert!(error < 0.2, "{pair:?}: {error} px");
        let matched = result.matches().len();
        assert!(
            matched * 100 >= exposures.shared * 98,
            "{pair:?}: {matched} of {}",
            exposures.shared
        );
    }
}

/// The difference of a cubic lens over a dither is quadratic: `Auto` takes order 2 for it, whatever
/// higher one it may, and a fixed linear model the order it is given. The plain fit leaves the
/// corners 0.17 px off.
#[test]
fn a_dither_through_a_lens_takes_the_second_order() {
    let pair = LensPair::DITHERED;
    let exposures = pair.exposures();
    let order = |model| {
        let result = exposures.register(model);
        result.warp().sip().map(SipPolynomial::order)
    };
    for max_order in [SipOrder::Two, SipOrder::Five] {
        let config = SipConfig {
            max_order,
            ..SipConfig::default()
        };
        let auto = TransformModel::WithSip(ModelChoice::Auto, config);
        assert_eq!(order(auto), Some(SipOrder::Two));
        let fixed = ModelChoice::Fixed(LinearModel::Euclidean);
        assert_eq!(
            order(TransformModel::WithSip(fixed, config)),
            Some(max_order)
        );
    }

    let error = |model| pair.corner_error(exposures.register(model).warp());
    let corrected = error(TransformModel::default());
    assert!(corrected < 0.1, "{corrected} px");
    let plain = error(TransformModel::Plain(ModelChoice::Auto));
    assert!(plain > 0.1, "{plain} px");
}

/// With no lens the default takes no correction, and its fit is the plain one bit for bit.
#[test]
fn without_a_lens_the_default_is_the_plain_fit() {
    for stars in [30, 150, 1000] {
        let exposures = LensPair {
            stars,
            cubic_px: 0.0,
            ..LensPair::DITHERED
        }
        .exposures();
        let default = exposures.register(TransformModel::default());
        let plain = exposures.register(TransformModel::Plain(ModelChoice::Auto));
        assert!(default.warp().sip().is_none(), "{stars}");
        // Every pair's residual with it, so the two warps agree at every star.
        assert_eq!(default.matches(), plain.matches(), "{stars}");
    }
}

/// A sparse frame's own noise is no lens. Twelve stars that state a tenth of the σ they are drawn
/// at leave the noise for the fits to read, and a SIP fit that takes most of their numbers reads
/// too little of it, by which each simpler model looks wrong: with the GRIC's scale from such a fit
/// under half of these fields kept the rigid model they have.
#[test]
fn a_sparse_field_without_a_lens_keeps_the_rigid_model() {
    let rigid = (0..40)
        .filter(|&seed| {
            let exposures = LensPair {
                stars: 12,
                cubic_px: 0.0,
                stated_sigma: 0.01,
                seed,
                ..LensPair::DITHERED
            }
            .exposures();
            let result = exposures.register(TransformModel::default());
            let warp = result.warp();
            warp.sip().is_none() && warp.linear().transform_type() == TransformType::Euclidean
        })
        .count();
    assert!(rigid >= 30, "{rigid} of 40");
}

/// 150 stars show a lens in a handful at the corners, which the lower orders miss: they count for
/// what the misses are worth, up to the fit's own gate. Capped at 4 a pair, as Torr has it, the
/// criterion kept order 2 and the corners were 0.8 px off.
#[test]
fn a_few_corner_stars_show_a_lens_in_a_sparse_field() {
    let pair = LensPair {
        stars: 150,
        quintic_px: -20.0,
        dither: DVec2::new(100.0, 0.0),
        ..LensPair::DITHERED
    };
    let result = pair.exposures().register(TransformModel::default());
    assert_eq!(
        result.warp().sip().map(SipPolynomial::order),
        Some(SipOrder::Four)
    );
    let error = pair.corner_error(result.warp());
    assert!(error < 0.5, "{error} px");
}

/// A fixed affine map under a correction starts from the plain homography: from its own hypothesis
/// it lost this field's corners by 520 px.
#[test]
fn a_fixed_model_reaches_the_corners_too() {
    let pair = LensPair {
        cubic_px: 200.0,
        dither: DVec2::new(1000.0, 0.0),
        seed: 25,
        ..LensPair::DITHERED
    };
    let model = TransformModel::WithSip(
        ModelChoice::Fixed(LinearModel::Affine),
        SipConfig::default(),
    );
    let error = pair.corner_error(pair.exposures().register(model).warp());
    assert!(error < 0.6, "{error} px");
}
