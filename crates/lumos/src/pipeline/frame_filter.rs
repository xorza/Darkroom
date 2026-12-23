//! [`FrameFilter`]: leaving out the lights that are worse than the others.

use crate::config_field::ConfigField;
use crate::error::InvalidConfigField;
use crate::math::statistics::median_mad::MedianMad;
use crate::pipeline::drop_reason::{DropReason, FilterMeasure};
use crate::pipeline::reference::ReferenceCandidate;

/// The fewest lights a filter judges: of fewer, a spread says nothing of the one it would drop.
const MIN_LIGHTS: usize = 5;

/// The least σ of the scores, as a share of their median: lights that differ by less are alike.
const SCORE_FLOOR: f32 = 0.02;

/// The least σ of the eccentricities.
const ECCENTRICITY_FLOOR: f32 = 0.02;

/// Leaves out a light whose stars are worse than the median light's by more than a limit, in σ of
/// the lights' own spread (from their MAD), before any is registered. A better light is never left
/// out, nor is the reference the caller names. It judges five lights at least, and no light whose
/// stars registration refuses, which leaves that one out itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameFilter {
    /// The limit on the median FWHM weighed by the star count, by which the reference is chosen
    /// too; `None` to judge no light by it. Default: 3.
    pub max_score_deviation: Option<f32>,
    /// The limit on the median eccentricity; `None` to judge no light by it. Default: 3.
    pub max_eccentricity_deviation: Option<f32>,
}

impl Default for FrameFilter {
    fn default() -> Self {
        Self {
            max_score_deviation: Some(3.0),
            max_eccentricity_deviation: Some(3.0),
        }
    }
}

impl FrameFilter {
    pub(super) fn validate(&self) -> Result<(), InvalidConfigField> {
        for (name, deviation) in [
            ("max_score_deviation", self.max_score_deviation),
            (
                "max_eccentricity_deviation",
                self.max_eccentricity_deviation,
            ),
        ] {
            if let Some(deviation) = deviation {
                ConfigField::new(name, deviation)
                    .finite_and("finite and positive", |value| value > 0.0)?;
            }
        }
        Ok(())
    }

    /// Why each of `candidates` is left out, in their order, the score's limit named first; `None`
    /// for one that stays, as the one of the light `named` always does.
    pub(super) fn dropped(
        &self,
        candidates: &[ReferenceCandidate],
        named: Option<usize>,
    ) -> Vec<Option<DropReason>> {
        let most = ReferenceCandidate::most_usable(candidates).unwrap_or(0);
        let scores =
            |candidate: &ReferenceCandidate| candidate.score(most).map(|score| score as f32);
        let eccentricities = |candidate: &ReferenceCandidate| {
            candidate.median_fwhm.and(candidate.median_eccentricity)
        };
        let score = self.max_score_deviation.and_then(|deviations| {
            Limit::of(
                candidates,
                scores,
                |median| SCORE_FLOOR * median,
                deviations,
            )
        });
        let eccentricity = self.max_eccentricity_deviation.and_then(|deviations| {
            Limit::of(
                candidates,
                eccentricities,
                |_| ECCENTRICITY_FLOOR,
                deviations,
            )
        });
        candidates
            .iter()
            .map(|candidate| {
                if named == Some(candidate.idx) {
                    return None;
                }
                let over = |measure, limit: Option<Limit>, value: Option<f32>| {
                    let (Limit(limit), value) = (limit?, value?);
                    (value > limit).then_some(DropReason::Filtered {
                        measure,
                        value,
                        limit,
                    })
                };
                over(FilterMeasure::Score, score, scores(candidate)).or_else(|| {
                    over(
                        FilterMeasure::Eccentricity,
                        eccentricity,
                        eccentricities(candidate),
                    )
                })
            })
            .collect()
    }
}

/// The greatest value of a measure a light may have.
#[derive(Debug, Clone, Copy)]
struct Limit(f32);

impl Limit {
    /// `deviations` σ over the median of `measure` among `candidates`, σ at least the `floor` of
    /// that median; `None` where fewer than [`MIN_LIGHTS`] have it.
    fn of(
        candidates: &[ReferenceCandidate],
        measure: impl Fn(&ReferenceCandidate) -> Option<f32>,
        floor: impl Fn(f32) -> f32,
        deviations: f32,
    ) -> Option<Self> {
        let mut values: Vec<f32> = candidates.iter().filter_map(measure).collect();
        if values.len() < MIN_LIGHTS {
            return None;
        }
        let spread = MedianMad::of_mut(&mut values);
        let sigma = spread.sigma().max(floor(spread.median));
        Some(Self(spread.median + deviations * sigma))
    }
}

#[cfg(test)]
mod tests {
    use crate::internals::assertions::assert_close;
    use crate::pipeline::drop_reason::{DropReason, FilterMeasure};
    use crate::pipeline::frame_filter::FrameFilter;
    use crate::pipeline::reference::ReferenceCandidate;

    /// Lights of 100 stars each, the FWHM and the eccentricity of `lights`.
    fn candidates(lights: &[(f32, f32)]) -> Vec<ReferenceCandidate> {
        lights
            .iter()
            .enumerate()
            .map(|(idx, &(fwhm, eccentricity))| ReferenceCandidate {
                idx,
                usable: 100,
                median_fwhm: Some(fwhm),
                median_eccentricity: Some(eccentricity),
            })
            .collect()
    }

    /// The lights left out, and by what.
    fn dropped(
        filter: FrameFilter,
        candidates: &[ReferenceCandidate],
        named: Option<usize>,
    ) -> Vec<(usize, FilterMeasure, f32, f32)> {
        filter
            .dropped(candidates, named)
            .into_iter()
            .enumerate()
            .filter_map(|(idx, reason)| match reason? {
                DropReason::Filtered {
                    measure,
                    value,
                    limit,
                } => Some((idx, measure, value, limit)),
                unregistered @ DropReason::Unregistered(_) => panic!("{unregistered}"),
            })
            .collect()
    }

    /// FWHMs of 3.0, 3.1, 2.9, 3.0 and 6.0 have a median of 3.0 and deviations of 0, 0.1, 0.1, 0
    /// and 3: a MAD of 0.1, in five samples a σ of `1.4826·1.2170·0.1` = 0.18043, and a limit of
    /// 3.5413. The last light goes, and stays when the caller names it. Five equal lights have a σ
    /// of 2 % of their median, 0.06, and a limit of 3.18, so a light of 3.17 beside them stays and
    /// one of 3.19 goes. A sharper light never does, and of four lights none.
    #[test]
    fn a_light_past_the_spread_of_the_others_goes() {
        let filter = FrameFilter::default();
        let of =
            |fwhms: &[f32]| candidates(&fwhms.iter().map(|&fwhm| (fwhm, 0.3)).collect::<Vec<_>>());
        let lights = of(&[3.0, 3.1, 2.9, 3.0, 6.0]);
        let left_out = dropped(filter, &lights, None);
        let &[(4, FilterMeasure::Score, 6.0, limit)] = left_out.as_slice() else {
            panic!("{left_out:?}");
        };
        assert_close!(limit, 3.5413, 1e-4);
        assert_eq!(dropped(filter, &lights, Some(4)), []);
        assert_eq!(
            dropped(
                FrameFilter {
                    max_score_deviation: None,
                    ..filter
                },
                &lights,
                None
            ),
            []
        );

        assert_eq!(dropped(filter, &of(&[3.0; 5]), None), []);
        assert_eq!(
            dropped(filter, &of(&[3.0, 3.0, 3.0, 3.0, 3.0, 3.17]), None),
            []
        );
        let left_out = dropped(filter, &of(&[3.0, 3.0, 3.0, 3.0, 3.0, 3.19]), None);
        assert_eq!(left_out.len(), 1);
        assert_eq!(left_out[0].0, 5);
        assert_close!(left_out[0].3, 3.18, 1e-5);
        assert_eq!(dropped(filter, &of(&[3.0, 3.1, 2.9, 3.0, 1.0]), None), []);
        assert_eq!(dropped(filter, &of(&[3.0, 3.1, 2.9, 6.0]), None), []);
    }

    /// The score raises a FWHM by twice the share of the most stars a light lacks: 3.0 with 50 of
    /// 100 stars reads 6.0. The eccentricity has a limit of its own, `0.3 + 3·0.02` over lights
    /// that agree, and a light over both is named by its score. A light whose stars registration
    /// refuses is neither judged nor counted among the five.
    #[test]
    fn a_light_goes_by_its_star_count_and_its_eccentricity_too() {
        let filter = FrameFilter::default();
        let mut lights = candidates(&[(3.0, 0.3); 6]);
        lights[1].usable = 50;
        lights[3].median_eccentricity = Some(0.5);
        let left_out = dropped(filter, &lights, None);
        assert_eq!(left_out.len(), 2);
        assert_eq!([left_out[0].0, left_out[1].0], [1, 3]);
        assert_eq!((left_out[0].1, left_out[0].2), (FilterMeasure::Score, 6.0));
        assert_eq!(
            (left_out[1].1, left_out[1].2),
            (FilterMeasure::Eccentricity, 0.5)
        );
        assert_close!(left_out[1].3, 0.36, 1e-6);

        lights[3].median_fwhm = Some(9.0);
        assert_eq!(dropped(filter, &lights, None)[1].1, FilterMeasure::Score);

        lights[0].median_fwhm = None;
        lights[0].median_eccentricity = Some(0.9);
        assert_eq!(dropped(filter, &lights, None).len(), 2);
        lights[2].median_fwhm = None;
        assert_eq!(dropped(filter, &lights, None), []);
    }

    #[test]
    fn a_deviation_is_above_zero() {
        assert!(FrameFilter::default().validate().is_ok());
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            for (filter, field) in [
                (
                    FrameFilter {
                        max_score_deviation: Some(bad),
                        ..FrameFilter::default()
                    },
                    "max_score_deviation",
                ),
                (
                    FrameFilter {
                        max_eccentricity_deviation: Some(bad),
                        ..FrameFilter::default()
                    },
                    "max_eccentricity_deviation",
                ),
            ] {
                assert_eq!(filter.validate().unwrap_err().field, field, "{bad}");
            }
        }
    }
}
