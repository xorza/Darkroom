//! [`FitCatalogs`]: the catalogs as the final fit reads them, and the passes that fit over them.

use std::f64::consts::LN_2;

use common::Libm;
use glam::DVec2;

use crate::math::statistics;
use crate::math::statistics::CHI2_999_2DOF;
use crate::registration::chance_test::ChanceTest;
use crate::registration::error::ModelFailure;
use crate::registration::final_fit::weighted_pairs::WeightedPairs;
use crate::registration::final_fit::{FinalFit, FitModel};
use crate::registration::kd_tree::KdTree;
use crate::registration::match_idxs::MatchIdxs;
use crate::registration::registration_result::{RegistrationResult, StarMatch};
use crate::registration::warp_transform::WarpTransform;
use crate::star_detection::star::Star;

/// The median of the squared length of a 2-D residual, in units of the per-axis variance, when the
/// noise is what the position σ claims: the Rayleigh median squared, `2 ln 2`.
const MEDIAN_SQUARED_RESIDUAL: f64 = 2.0 * LN_2;

/// The Cauchy loss's tuning constant: 98.5% efficient on the length of a 2-D normal residual.
/// Holland and Welsch's 2.3849 is 95% efficient on a 1-D one and 94% here; the gate already ends
/// what a stray pair can pull, so little of the robustness that efficiency buys is missed.
pub(super) const CAUCHY_TUNING: f64 = 4.0;

/// The passes the fit may take. Each refit moves the weights and gate less than the last; the cap
/// only stops a fit that keeps trading one marginal pair.
const MAX_PASSES: usize = 50;

/// Two passes whose predictions differ by less than this, in pixels, are the same fit: a centroid
/// is good to a thousandth of a pixel at best.
const CONVERGED_PX: f64 = 1e-4;

/// Each star's position and positional variance as the final fit reads them, and the usable target
/// stars in a tree.
#[derive(Debug)]
pub(crate) struct FitCatalogs {
    reference: Vec<DVec2>,
    reference_variance: Vec<f64>,
    /// The reference stars that take part: the unsaturated ones.
    reference_usable: Vec<bool>,
    target: Vec<DVec2>,
    target_variance: Vec<f64>,
    /// The unsaturated target stars.
    target_tree: KdTree,
    /// For each point of `target_tree`, its index in the target catalog.
    target_idx: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
enum Gate {
    /// Within this many pixels of the prediction: the first pass, from a warp whose errors are not
    /// known.
    Radius(f64),
    /// Within `√χ²₀.₉₉₉(2)` of the pair's σ, its variance raised by this excess: every later pass.
    Excess(f64),
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    idxs: MatchIdxs,
    distance: f64,
    /// The pair's formal variance, its stars' position σ carried through the warp.
    variance: f64,
}

impl FitCatalogs {
    /// The catalogs of `reference` and `target`; the target holds at least one unsaturated star.
    pub(crate) fn new(reference: &[Star], target: &[Star]) -> Self {
        let variance = |star: &Star| star.pos_sigma * star.pos_sigma;
        let (target_points, target_idx): (Vec<DVec2>, Vec<usize>) = target
            .iter()
            .enumerate()
            .filter(|(_, star)| !star.saturated)
            .map(|(idx, star)| (star.pos, idx))
            .unzip();
        Self {
            reference: reference.iter().map(|star| star.pos).collect(),
            reference_variance: reference.iter().map(variance).collect(),
            reference_usable: reference.iter().map(|star| !star.saturated).collect(),
            target: target.iter().map(|star| star.pos).collect(),
            target_variance: target.iter().map(variance).collect(),
            target_tree: KdTree::build(target_points)
                .expect("registration gates the unsaturated targets before the fit"),
            target_idx,
        }
    }

    pub(crate) fn normalized_residual(
        &self,
        warp: &WarpTransform,
        pair: MatchIdxs,
        excess: f64,
    ) -> f64 {
        let pos = self.reference[pair.reference];
        (warp.apply(pos) - self.target[pair.target]).length()
            / (self.pair_variance(warp, pair) + excess).sqrt()
    }

    /// What a random field in the target's place would give a fit of `warp` over `matches`.
    pub(crate) fn chance_test(&self, warp: &WarpTransform, matches: &[StarMatch]) -> ChanceTest {
        let radius = matches
            .iter()
            .map(|star_match| star_match.residual)
            .fold(ChanceTest::MIN_RADIUS, f64::max);
        // A pair's prediction lies within the radius of its target, so each one is in reach.
        let targets = self.target_tree.points();
        let (low, high) = targets.iter().fold(
            (DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY)),
            |(low, high), &pos| (low.min(pos), high.max(pos)),
        );
        let (low, high) = (low - radius, high + radius);
        let in_reach = self
            .reference
            .iter()
            .zip(&self.reference_usable)
            .filter(|&(&pos, &usable)| {
                let predicted = warp.apply(pos);
                usable && predicted.cmpge(low).all() && predicted.cmple(high).all()
            })
            .count();
        ChanceTest {
            in_reach,
            radius,
            density: targets.len() as f64 / (high - low).element_product(),
        }
    }

    /// The variance of `pair`'s residual under `warp`, in target pixels: the reference star's
    /// variance carried through the warp's local area scale, plus the target's own.
    fn pair_variance(&self, warp: &WarpTransform, pair: MatchIdxs) -> f64 {
        warp.jacobian(self.reference[pair.reference])
            .determinant()
            .abs()
            * self.reference_variance[pair.reference]
            + self.target_variance[pair.target]
    }

    /// Every usable reference star's nearest usable target under `warp` that `gate` admits, each
    /// target taken by the reference star nearest it in units of σ.
    fn candidates(&self, warp: &WarpTransform, gate: Gate, out: &mut Vec<Candidate>) {
        out.clear();
        for (reference, &pos) in self.reference.iter().enumerate() {
            if !self.reference_usable[reference] {
                continue;
            }
            let predicted = warp.apply(pos);
            let Some(nearest) = self.target_tree.nearest_one(predicted) else {
                continue;
            };
            let idxs = MatchIdxs {
                reference,
                target: self.target_idx[nearest.idx],
            };
            let variance = self.pair_variance(warp, idxs);
            debug_assert!(
                variance > 0.0,
                "a positive position σ leaves every pair a variance"
            );
            let admitted = match gate {
                Gate::Radius(radius) => nearest.dist_sq <= radius * radius,
                Gate::Excess(excess) => nearest.dist_sq <= CHI2_999_2DOF * (variance + excess),
            };
            if admitted {
                out.push(Candidate {
                    idxs,
                    distance: nearest.dist_sq.sqrt(),
                    variance,
                });
            }
        }
        out.sort_unstable_by(|a, b| {
            a.idxs
                .target
                .cmp(&b.idxs.target)
                .then((a.distance / a.variance.sqrt()).total_cmp(&(b.distance / b.variance.sqrt())))
                .then(a.idxs.reference.cmp(&b.idxs.reference))
        });
        out.dedup_by_key(|candidate| candidate.idxs.target);
        out.sort_unstable_by_key(|candidate| (candidate.idxs.reference, candidate.idxs.target));
    }

    /// The fit of `model` from `seed`, the first pass gated at `radius` pixels.
    ///
    /// Passes only ever narrow their gate, so a seed that misses a corner by more than `radius`
    /// leaves its stars out for good, and a polynomial fitted to the middle runs wild there: a
    /// model of many terms starts from the fit of one with fewer.
    ///
    /// A pass matches, measures the excess variance `σₑ²` its residuals hold past their stars'
    /// position σ ([`excess_variance`]), weights each pair by `1/(1 + (z/c)²)` over its variance
    /// raised by it, `z` the residual over that σ, and refits. The next pass gates at
    /// `√χ²₀.₉₉₉(2)` of it. The fit has converged when a pass keeps the same pairs and moves no
    /// prediction by [`CONVERGED_PX`].
    ///
    /// The excess adds to each pair's variance, where one scale would multiply it: a floor every
    /// star shares (seeing's jitter, a distortion the model leaves) does not shrink with a star's
    /// SNR, so a scale fitted to the faint stars gates out the best-measured ones, three in ten
    /// under a 0.03 px floor at σ 0.01 px.
    pub(crate) fn fit(
        &self,
        seed: &WarpTransform,
        model: FitModel,
        radius: f64,
    ) -> Result<FinalFit, ModelFailure> {
        let mut warp = seed.clone();
        let mut gate = Gate::Radius(radius);
        let mut candidates = Vec::new();
        let mut prev: Vec<MatchIdxs> = Vec::new();
        let mut normalized = Vec::new();
        let mut pairs = WeightedPairs::default();
        let mut excess = 0.0;
        // The first pass's residuals are about the seed, which these pairs did not fit.
        let mut fitted = 0;
        for _ in 0..MAX_PASSES {
            self.candidates(&warp, gate, &mut candidates);
            let found = candidates.len();
            if found < model.transform_type().min_points() {
                return Err(ModelFailure::TooFewInliers {
                    found,
                    required: model.transform_type().min_points(),
                });
            }
            if found < model.required_pairs() {
                return Err(ModelFailure::TooFewSipPoints {
                    found,
                    required: model.required_pairs(),
                });
            }
            excess = excess_variance(&candidates, fitted, &mut normalized);

            pairs.clear();
            for candidate in &candidates {
                let variance = candidate.variance + excess;
                let robust = 1.0
                    / (1.0 + (candidate.distance / (CAUCHY_TUNING * variance.sqrt())).libm_powi(2));
                pairs.push(
                    self.reference[candidate.idxs.reference],
                    self.target[candidate.idxs.target],
                    robust / variance,
                );
            }
            let refit = pairs
                .fit_warp(model)
                .ok_or_else(|| ModelFailure::DegenerateFit {
                    model: model.transform_type(),
                })?;

            let same_pairs = candidates
                .iter()
                .map(|candidate| candidate.idxs)
                .eq(prev.iter().copied());
            let moved = pairs
                .reference
                .iter()
                .map(|&r| refit.apply(r).distance(warp.apply(r)))
                .fold(0.0, f64::max);
            warp = refit;
            fitted = model.parameter_count();
            if same_pairs && moved <= CONVERGED_PX {
                break;
            }
            prev.clear();
            prev.extend(candidates.iter().map(|candidate| candidate.idxs));
            gate = Gate::Excess(excess);
        }

        let matches: Vec<StarMatch> = candidates
            .iter()
            .map(|candidate| StarMatch {
                idxs: candidate.idxs,
                residual: (warp.apply(self.reference[candidate.idxs.reference])
                    - self.target[candidate.idxs.target])
                    .length(),
            })
            .collect();
        Ok(FinalFit {
            result: RegistrationResult::new(warp, matches),
            excess_variance: excess,
        })
    }
}

/// The variance, in square pixels, the residuals of `candidates` hold past their pairs' own: the
/// least `σₑ²` whose raised σ puts the median residual at the Rayleigh median `√(2 ln 2)`; 0 where
/// the pairs' own σ explains it. `dᵢ²/(vᵢ + σₑ²)` is above `2 ln 2` exactly where
/// `dᵢ²/(2 ln 2) − vᵢ` is above `σₑ²`, so the median of the latter is it.
///
/// `fitted` is the count of parameters the residuals were fitted with, 0 where they are about the
/// seed: the fit took that many of the pairs' `N = 2n` numbers to itself, so each `dᵢ²` counts
/// `N/(N − fitted)` times. With no number left over the residuals say nothing, and it is 0.
fn excess_variance(candidates: &[Candidate], fitted: usize, scratch: &mut Vec<f64>) -> f64 {
    let numbers = 2 * candidates.len();
    if numbers <= fitted {
        return 0.0;
    }
    let unbiased = numbers as f64 / (numbers - fitted) as f64;
    scratch.clear();
    scratch.extend(candidates.iter().map(|candidate| {
        candidate.distance * candidate.distance * unbiased / MEDIAN_SQUARED_RESIDUAL
            - candidate.variance
    }));
    statistics::median_mut(scratch).max(0.0)
}
