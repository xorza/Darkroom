use crate::internals::synthetic::distortion::{Grid, RadialField, RadialPairs};
use crate::registration::distortion::sip::*;
use crate::registration::transform::Transform;

/// How far an exact fit may miss. Hartley-normalized monomials of a 1000 px grid keep the design's
/// condition number in the thousands, and corrections up to 35 px round at 8e-15 px, so the fit is
/// good to ~1e-11 px; 1e-9 holds it.
const EXACT_FIT_PX: f64 = 1e-9;

/// The barrel field every case starts from: `d·1e-7·|d|²` about (500, 500), 25 px per axis at the
/// corners of the `[0, 1000]²` grid.
fn barrel() -> RadialField {
    RadialField::new(DVec2::new(500.0, 500.0), 1e-7)
}

fn rms(residuals: &[f64]) -> f64 {
    (residuals.iter().map(|r| r * r).sum::<f64>() / residuals.len() as f64).sqrt()
}

/// The warp of `model` under `sip` fitted to `pairs`, each weighed alike.
fn fit_alike(model: LinearModel, pairs: &RadialPairs, sip: SipModel) -> SipFit {
    let RadialPairs { reference, target } = pairs;
    let weights = vec![1.0; reference.len()];
    let pairs = SipPairs {
        reference,
        target,
        weights: &weights,
    };
    SipPolynomial::fit_with(model, pairs, sip).expect("a fixture's pairs fit")
}

/// The correction of an order-`order` fit of `field` sampled on `grid`, about its own centre and
/// under a translation.
fn fit_field(field: &RadialField, grid: Grid, order: SipOrder) -> SipPolynomial {
    let sip = SipModel {
        order,
        origin: field.centre,
    };
    fit_alike(LinearModel::Translation, &field.pairs(grid), sip).sip
}

mod basis;
mod correction;
mod fitting;
mod reference;
