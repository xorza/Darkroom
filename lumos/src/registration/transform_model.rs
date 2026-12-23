//! [`TransformModel`]: which model a registration fits.

use crate::registration::distortion::sip::SipConfig;
use crate::registration::transform::TransformType;
use crate::registration::transform::linear_model::LinearModel;

/// A model fixed by the caller, or the one registration chooses.
///
/// Kept apart from [`TransformType`] so that "pick a model for me" cannot reach the places that can
/// only act on a chosen one: RANSAC, transform estimation and [`Transform`](crate::Transform).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelChoice<M> {
    Fixed(M),
    /// Fit every model the choice spans and take the one of lowest geometric robust information
    /// criterion (Torr 1998): the residuals over every pair any model matched best repay its
    /// degrees of freedom.
    #[default]
    Auto,
}

/// Which model a registration fits: a linear transform alone, or one under a SIP correction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransformModel {
    /// No distortion correction: `Auto` chooses from Euclidean to Homography.
    Plain(ModelChoice<TransformType>),
    /// A SIP correction under the linear model: `Auto` chooses among the plain models and Euclidean
    /// to Affine under a correction of every order up to the configured one, so a frame with no lens
    /// distortion, or too sparse to show it, registers by a plain model.
    WithSip(ModelChoice<LinearModel>, SipConfig),
}

impl Default for TransformModel {
    fn default() -> Self {
        Self::WithSip(ModelChoice::Auto, SipConfig::default())
    }
}

impl TransformModel {
    /// The most general model this could resolve to: `Auto`'s ceiling, or the fixed choice. The
    /// star-count and match-count gates size against it.
    pub const fn most_general(self) -> TransformType {
        match self {
            Self::Plain(ModelChoice::Fixed(transform_type)) => transform_type,
            Self::Plain(ModelChoice::Auto) | Self::WithSip(ModelChoice::Auto, _) => {
                TransformType::Homography
            }
            Self::WithSip(ModelChoice::Fixed(LinearModel::Translation), _) => {
                TransformType::Translation
            }
            Self::WithSip(ModelChoice::Fixed(LinearModel::Euclidean), _) => {
                TransformType::Euclidean
            }
            Self::WithSip(ModelChoice::Fixed(LinearModel::Similarity), _) => {
                TransformType::Similarity
            }
            Self::WithSip(ModelChoice::Fixed(LinearModel::Affine), _) => TransformType::Affine,
        }
    }

    /// The stars each catalog needs: twice the minimal sample of the most general model this could
    /// resolve to, floored at three for triangle matching.
    pub const fn required_stars(self) -> usize {
        let required = 2 * self.most_general().min_points();
        if required > 3 { required } else { 3 }
    }

    pub const fn sip(&self) -> Option<&SipConfig> {
        match self {
            Self::WithSip(_, sip) => Some(sip),
            Self::Plain(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::registration::distortion::sip::SipConfig;
    use crate::registration::transform::TransformType;
    use crate::registration::transform_model::{ModelChoice, TransformModel};

    #[test]
    fn auto_sizes_its_gates_against_the_most_general_model_it_fits() {
        // `Auto` fits up to Homography, so every count is Homography's; anything smaller would let
        // through a pair the most general model cannot fit.
        for auto in [
            TransformModel::Plain(ModelChoice::Auto),
            TransformModel::WithSip(ModelChoice::Auto, SipConfig::default()),
        ] {
            assert_eq!(auto.most_general(), TransformType::Homography);
            assert_eq!(auto.most_general().min_points(), 4);
        }
        // A fixed choice is its own ceiling.
        for transform_type in [
            TransformType::Translation,
            TransformType::Euclidean,
            TransformType::Similarity,
            TransformType::Affine,
            TransformType::Homography,
        ] {
            assert_eq!(
                TransformModel::Plain(ModelChoice::Fixed(transform_type)).most_general(),
                transform_type
            );
        }
    }
}
