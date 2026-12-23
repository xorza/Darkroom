use crate::star_detection::roundness::Roundness;
use common::Libm;

/// A Gaussian of `(σx, σy)` and rotation `angle` at `(dx, dy)` from a stamp's centre.
#[derive(Debug, Clone, Copy)]
struct Gaussian {
    sigma: (f64, f64),
    angle: f64,
    offset: (f64, f64),
}

impl Gaussian {
    const fn round(sigma: f64) -> Self {
        Self {
            sigma: (sigma, sigma),
            angle: 0.0,
            offset: (0.0, 0.0),
        }
    }

    fn at(self, dx: isize, dy: isize) -> f64 {
        let Self {
            sigma,
            angle,
            offset,
        } = self;
        let (sin, cos) = angle.libm_sin_cos();
        let (x, y) = (dx as f64 - offset.0, dy as f64 - offset.1);
        let (u, v) = (x * cos + y * sin, -x * sin + y * cos);
        (-(u * u) / (2.0 * sigma.0 * sigma.0) - (v * v) / (2.0 * sigma.1 * sigma.1)).libm_exp()
    }

    fn measure(self, psf_sigma: f64) -> Roundness {
        Roundness::measure(psf_sigma, |dx, dy| self.at(dx, dy)).unwrap()
    }
}

/// photutils' `roundness2` and `roundness1` of the same stamps' DAOFIND cutouts, from its marginal
/// fit and quadrant slices reproduced in numpy over f64. Ours are f32, so they agree to its
/// rounding: a half ulp under 1 is 6e-8.
const PHOTUTILS_F32: f32 = 1e-7;

/// A round star reads 0 on both when centred. Off the centre both read the phase, to second order
/// for SROUND: at FWHM 2, on the 5 × 5 cutout, its worst over a 21 × 21 phase grid is 0.3637, at the
/// corner (½, ½), under the default `max_roundness` of 1. Measured on DAOFIND's convolved samples
/// instead, the same star reads up to 0.45.
#[test]
fn a_round_star_reads_only_its_phase() {
    let sigma = 2.0 / 2.354_82;
    let centred = Gaussian::round(sigma).measure(sigma);
    assert!(
        centred.ground.abs() < 1e-12 && centred.sround.abs() < 1e-6,
        "{centred:?}"
    );
    for (offset, ground, sround) in [
        ((0.5, 0.0), -0.219_274_97, -0.179_775_27),
        ((0.0, 0.5), 0.219_274_97, 0.179_775_27),
        ((0.5, 0.5), 0.0, 0.363_711_33),
        ((-0.3, 0.4), 0.061_485_24, -0.138_095_76),
    ] {
        let shifted = Gaussian {
            offset,
            ..Gaussian::round(sigma)
        }
        .measure(sigma);
        assert!(
            (shifted.ground - ground).abs() <= PHOTUTILS_F32
                && (shifted.sround - sround).abs() <= PHOTUTILS_F32,
            "{offset:?}: {shifted:?}"
        );
    }
}

/// Elongation by 2 : 1 along x reads GROUND −0.9833 and along y +0.9833; SROUND sees an axis
/// elongation in Q₁ and Q₃ against Q₂ and Q₄, −0.3365 along x and +0.3365 along y, and a diagonal
/// one in Q₁ and Q₃ alone, 0.6230, where GROUND reads 0. Each on the 5 × 5 cutout of PSF σ 1.5. A
/// source whose two signs cancel GROUND's numerator to a non-positive height has no roundness.
#[test]
fn elongation_has_its_sign_on_both_metrics() {
    for (sigma, angle, ground, sround) in [
        ((2.0, 1.0), 0.0, -0.983_267_7, -0.336_543_3),
        ((1.0, 2.0), 0.0, 0.983_267_7, 0.336_543_3),
        ((2.0, 1.0), std::f64::consts::FRAC_PI_4, 0.0, 0.623_014_3),
    ] {
        let elongated = Gaussian {
            sigma,
            angle,
            offset: (0.0, 0.0),
        }
        .measure(1.5);
        assert!(
            (elongated.ground - ground).abs() <= PHOTUTILS_F32
                && (elongated.sround - sround).abs() <= PHOTUTILS_F32,
            "{sigma:?} at {angle}: {elongated:?}"
        );
    }
    let positive = Gaussian::round(1.0);
    assert!(Roundness::measure(1.0, |dx, dy| -positive.at(dx, dy)).is_none());
}
