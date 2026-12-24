//! [`LinearModel`]: a transform model a SIP correction can sit under.

use crate::registration::transform::TransformType;

/// A [`TransformType`] up to affine: the linear map a SIP correction sits under. A homography's
/// perspective terms are the correction's quadratic ones, so the two are not determined together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearModel {
    Translation,
    Euclidean,
    Similarity,
    Affine,
}

impl LinearModel {
    /// The models `Auto` chooses among under a SIP correction, fewest degrees of freedom first.
    pub(crate) const AUTO: [Self; 3] = [Self::Euclidean, Self::Similarity, Self::Affine];

    /// The same model among all the transforms.
    pub const fn transform_type(self) -> TransformType {
        match self {
            Self::Translation => TransformType::Translation,
            Self::Euclidean => TransformType::Euclidean,
            Self::Similarity => TransformType::Similarity,
            Self::Affine => TransformType::Affine,
        }
    }
}

impl From<LinearModel> for TransformType {
    fn from(model: LinearModel) -> Self {
        model.transform_type()
    }
}

impl TryFrom<TransformType> for LinearModel {
    /// A homography, which no SIP correction sits under.
    type Error = TransformType;

    fn try_from(model: TransformType) -> Result<Self, TransformType> {
        match model {
            TransformType::Translation => Ok(Self::Translation),
            TransformType::Euclidean => Ok(Self::Euclidean),
            TransformType::Similarity => Ok(Self::Similarity),
            TransformType::Affine => Ok(Self::Affine),
            TransformType::Homography => Err(model),
        }
    }
}
