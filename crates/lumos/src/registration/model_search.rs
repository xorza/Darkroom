//! [`ModelSearch`]: one frame pair's matches, fitted by the model a registration asks for.

use common::Libm;
use std::time::Instant;

use arrayvec::ArrayVec;
use common::ErrorChain;
use glam::DVec2;

use crate::math::statistics::CHI2_999_2DOF;
use crate::registration::distortion::sip::{SipConfig, SipModel};
use crate::registration::error::{FailedModel, ModelFailure, RegistrationError};
use crate::registration::final_fit::fit_catalogs::FitCatalogs;
use crate::registration::final_fit::{FinalFit, FinalFitFailure, FitModel};
use crate::registration::match_idxs::MatchIdxs;
use crate::registration::point_pairs::PointPairs;
use crate::registration::ransac::RansacEstimator;
use crate::registration::transform::linear_model::LinearModel;
use crate::registration::transform::{Transform, TransformType};
use crate::registration::transform_model::{ModelChoice, TransformModel};
use crate::registration::warp_transform::WarpTransform;

/// The models `Auto` chooses among with no SIP correction, from the fewest degrees of freedom to
/// the most; under one, [`LinearModel::AUTO`].
const AUTO_MODELS: [TransformType; 4] = [
    TransformType::Euclidean,
    TransformType::Similarity,
    TransformType::Affine,
    TransformType::Homography,
];

/// What every model a registration tries is fitted from: RANSAC's matched positions and
/// confidences, the full catalogs the final fit reads, the RANSAC estimator, the radius the final
/// fit recovers pairs within, and the gates every fit is held to.
#[derive(Debug)]
pub(super) struct ModelSearch<'a> {
    /// The triangle matches' positions, among each catalog's brightest stars.
    pub(super) pairs: PointPairs,
    /// Each match's confidence, by index into `pairs`.
    pub(super) confidences: Vec<f64>,
    pub(super) catalogs: &'a FitCatalogs,
    pub(super) ransac: RansacEstimator,
    pub(super) recovery_radius: f64,
    /// The fewest pairs a fit may rest on.
    pub(super) min_matches: usize,
    /// The caller's RMS gate, which `Auto` prefers a model inside of.
    pub(super) max_rms_error_px: f64,
}

impl ModelSearch<'_> {
    /// The fit of `model`, or of the model `Auto` chooses, its SIP correction taken about its own
    /// reference point or else `origin`.
    pub(super) fn fit(
        &self,
        model: TransformModel,
        origin: DVec2,
    ) -> Result<FinalFit, RegistrationError> {
        let sip = |config: SipConfig| SipModel {
            order: config.max_order,
            origin: config.reference_point.unwrap_or(origin),
        };
        match model {
            TransformModel::Plain(ModelChoice::Auto) => self.select_by_gric(None),
            TransformModel::WithSip(ModelChoice::Auto, config) => {
                self.select_by_gric(Some(sip(config)))
            }
            TransformModel::Plain(ModelChoice::Fixed(transform)) => {
                Ok(self.estimate_and_refine(FitModel::Plain(transform))?)
            }
            TransformModel::WithSip(ModelChoice::Fixed(linear), config) => {
                Ok(self.estimate_and_refine(FitModel::WithSip(linear, sip(config)))?)
            }
        }
    }

    /// `Auto` model selection by the geometric robust information criterion (Torr 1998). Every
    /// model of [`AUTO_MODELS`] is fitted, and with a SIP correction asked for every model of
    /// [`LinearModel::AUTO`] under every order up to `sip`'s too, so a frame too sparse for the
    /// correction registers by a plain model. The one of lowest
    ///
    /// `GRIC = Σ min(zᵢ², χ²₀.₉₉₉(2)) + λ₂·k`
    ///
    /// wins, ties to the simpler, among the models whose RMS meets the caller's `max_rms_error_px`,
    /// or among all when none does, for `register` to refuse. The sum runs over the union of every
    /// fitted model's pairs, each model's residual on each in units of the pair's σ, so a pair a
    /// model cannot follow costs it the cap rather than leaving its RMS unmeasured; `zᵢ` is that
    /// residual over the pair's σ raised by the most general fitted model's excess variance. The cap
    /// is the final fit's own gate: Torr's `λ₃·(r − d)` = 4 calls 13 % of true pairs outliers, and
    /// the few corner stars that show a lens in a sparse field then never repay the terms that
    /// follow them. A pair of 2-D points is `r = 4` numbers, so each parameter costs
    /// `λ₂ = ln(r·n)`, with `k` the transform's parameters and the SIP correction's; Torr's
    /// `λ₁·d·n` is the same for every candidate and drops out.
    ///
    /// The candidates are fitted from the fewest parameters to the most. A plain model starts from
    /// RANSAC's hypothesis of its type; a corrected one from the last fit of a lower order, the
    /// lowest from the most general plain fit, so its first pass reaches the corners a linear map
    /// misses. When no plain model fits, none is corrected and every one's failure reaches the
    /// caller as [`EveryModelFailed`](RegistrationError::EveryModelFailed), since they fail
    /// independently.
    fn select_by_gric(&self, sip: Option<SipModel>) -> Result<FinalFit, RegistrationError> {
        let mut fitted: Vec<(FitModel, FinalFit)> = Vec::new();
        let mut failures: Vec<FailedModel> = Vec::new();
        let mut candidates: ArrayVec<FitModel, 16> =
            AUTO_MODELS.into_iter().map(FitModel::Plain).collect();
        if let Some(sip) = sip {
            candidates.extend(sip.order.up_to().flat_map(|order| {
                LinearModel::AUTO.map(|linear| FitModel::WithSip(linear, SipModel { order, ..sip }))
            }));
        }
        debug_assert!(candidates.is_sorted_by_key(|model| model.parameter_count()));
        for model in candidates {
            let seed = match model {
                FitModel::Plain(transform_type) => {
                    self.hypothesis(transform_type).map(WarpTransform::from)
                }
                FitModel::WithSip(_, sip) => {
                    // The corrected models all come after the plain ones, so with none here every
                    // plain model failed.
                    let Some((_, fit)) = fitted
                        .iter()
                        .rev()
                        .find(|(lower, _)| lower.sip_order() < Some(sip.order))
                    else {
                        break;
                    };
                    Ok(fit.result.warp().clone())
                }
            };
            match seed.and_then(|seed| self.refine(model, &seed)) {
                Ok(fit) => fitted.push((model, fit)),
                Err(error) => {
                    tracing::debug!(
                        model = ?model.transform_type(),
                        error = %ErrorChain::new(&error),
                        "Auto candidate failed"
                    );
                    failures.push(FailedModel {
                        model: model.transform_type(),
                        failure: error,
                    });
                }
            }
        }
        let Some(excess) = fitted.last().map(|(_, fit)| fit.excess_variance) else {
            return Err(RegistrationError::EveryModelFailed { failures });
        };
        let mut union: Vec<MatchIdxs> = fitted
            .iter()
            .flat_map(|(_, fit)| {
                fit.result
                    .matches()
                    .iter()
                    .map(|star_match| star_match.idxs)
            })
            .collect();
        union.sort_unstable_by_key(|pair| (pair.reference, pair.target));
        union.dedup();
        let per_parameter = (4.0 * union.len() as f64).libm_ln();
        let gric = |(model, fit): &(FitModel, FinalFit)| {
            union
                .iter()
                .map(|&pair| {
                    self.catalogs
                        .normalized_residual(fit.result.warp(), pair, excess)
                        .libm_powi(2)
                        .min(CHI2_999_2DOF)
                })
                .sum::<f64>()
                + per_parameter * model.parameter_count() as f64
        };
        let max_rms_error_px = self.max_rms_error_px;
        let any_accurate = fitted
            .iter()
            .any(|(_, fit)| fit.result.rms_error_px() <= max_rms_error_px);
        let scores: Vec<f64> = fitted
            .iter()
            .map(|candidate| {
                if any_accurate && candidate.1.result.rms_error_px() > max_rms_error_px {
                    f64::INFINITY
                } else {
                    gric(candidate)
                }
            })
            .collect();
        let best = (0..scores.len())
            .min_by(|&a, &b| scores[a].total_cmp(&scores[b]))
            .expect("the fits that failed returned before");
        tracing::debug!(?scores, chosen = ?fitted[best].0.transform_type(), "Auto chose by GRIC");
        Ok(fitted.swap_remove(best).1)
    }

    /// RANSAC's estimate of a `transform_type` over the matches: the hypothesis the final fit
    /// starts from.
    pub(super) fn hypothesis(
        &self,
        transform_type: TransformType,
    ) -> Result<Transform, ModelFailure> {
        let t0 = Instant::now();
        let ransac = self
            .ransac
            .estimate(&self.pairs, &self.confidences, transform_type)?;
        tracing::debug!(
            ransac_ms = t0.elapsed().as_secs_f64() * 1000.0,
            ransac_inliers = ransac.inliers.len(),
            "Registration RANSAC timing"
        );
        Ok(ransac.transform)
    }

    /// RANSAC's estimate of `model`'s transform, then the final fit of `model` over the full
    /// catalogs. A SIP correction starts from the plain homography where the matches give one, and
    /// is raised to its order one at a time.
    pub(super) fn estimate_and_refine(&self, model: FitModel) -> Result<FinalFit, ModelFailure> {
        let mut seed = WarpTransform::from(self.hypothesis(model.transform_type())?);
        if let FitModel::WithSip(linear, sip) = model {
            if self.pairs.reference.len() >= TransformType::Homography.min_points()
                && let Ok(fit) =
                    self.estimate_and_refine(FitModel::Plain(TransformType::Homography))
            {
                seed = fit.result.into_warp();
            }
            for order in sip.order.up_to().filter(|&order| order < sip.order) {
                let lower = FitModel::WithSip(linear, SipModel { order, ..sip });
                if let Ok(fit) = self.refine(lower, &seed) {
                    seed = fit.result.into_warp();
                }
            }
        }
        self.refine(model, &seed)
    }

    /// The final fit of `model` over the full catalogs, from `seed`.
    fn refine(&self, model: FitModel, seed: &WarpTransform) -> Result<FinalFit, ModelFailure> {
        let t0 = Instant::now();
        let fit = self
            .catalogs
            .fit(seed, model, self.recovery_radius)
            .map_err(|failure| match failure {
                FinalFitFailure::TooFewPairs { found, required } => {
                    ModelFailure::TooFewInliers { found, required }
                }
                FinalFitFailure::TooFewSipPairs { found, required } => {
                    ModelFailure::TooFewSipPoints { found, required }
                }
                FinalFitFailure::Degenerate => ModelFailure::DegenerateFit {
                    model: model.transform_type(),
                },
            })?;
        let fit_ms = t0.elapsed().as_secs_f64() * 1000.0;
        // A transform supported by a minimal sample has a near-zero RMS by construction, so the
        // accuracy gate alone would pass it.
        let min_matches = self.min_matches;
        if fit.result.matches().len() < min_matches {
            return Err(ModelFailure::TooFewInliers {
                found: fit.result.matches().len(),
                required: min_matches,
            });
        }
        let chance = self
            .catalogs
            .chance_test(fit.result.warp(), fit.result.matches());
        if !chance.passes(fit.result.matches().len()) {
            return Err(ModelFailure::ByChance {
                pairs: fit.result.matches().len(),
                expected: chance.expected(),
            });
        }
        tracing::debug!(
            fit_ms,
            excess_variance = fit.excess_variance,
            "Registration sub-step timing"
        );
        Ok(fit)
    }
}
