//! Why a frame did not reach its set: [`FrameLoadError`], as it is read, and [`AdmissionError`], at
//! the checks every frame of a set passes.

use thiserror::Error;

use crate::error::Cancelled;
use crate::frame::frame_plane::FramePlane;
use crate::frame_store::error::FrameStoreError;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::error::FrameDescMismatch;
use crate::image::metadata::image_provenance::RowOrder;
use crate::image::metadata::sample_domain::SampleDomain;
use crate::io::error::ImageError;

/// Why a frame could not be read through a run's storage: its decode, or the decode cache.
#[derive(Debug, Error)]
pub(crate) enum FrameLoadError {
    #[error(transparent)]
    Decode(#[from] ImageError),
    #[error(transparent)]
    Store(#[from] FrameStoreError),
}

/// Why frame `idx` of a set failed the checks before it is combined: geometry, shared facts,
/// samples or quality planes.
#[derive(Debug, Error)]
pub enum AdmissionError {
    #[error(transparent)]
    FrameDesc(#[from] FrameDescMismatch),

    /// A frame already in the frame store does not match the geometry of its set.
    /// Reported as counts, not a [`PlanarDesc`](imaginarium::PlanarDesc), as a stored plane has no
    /// width or height.
    #[error("stored frame {idx} has {actual} channel planes, expected {expected}")]
    StoredFrameChannels {
        idx: usize,
        expected: usize,
        actual: usize,
    },

    #[error("stored frame {idx} {plane} holds {actual} samples, expected {expected}")]
    StoredFramePlaneSamples {
        idx: usize,
        plane: FramePlane,
        expected: usize,
        actual: usize,
    },

    /// Two frames were decoded into different sample domains, so combining them would average
    /// values of different meaning.
    ///
    /// Reached when one domain cannot be expressed in the other's: a different stated unit, or an
    /// assumed span (a `float32` FITS taken as normalized against a `uint16` one divided by
    /// 65535). Two declared spans in one unit (two RAWs whose `maximum − black` differ) are
    /// converted, not refused.
    #[error(
        "frame {idx} was decoded into sample domain {actual}, but frame {reference_idx} used \
         {expected}; neither can be expressed in the other"
    )]
    SampleDomainMismatch {
        idx: usize,
        actual: Box<SampleDomain>,
        reference_idx: usize,
        expected: Box<SampleDomain>,
    },

    /// Two frames store their rows from opposite ends, so they are mirrored views of one field.
    ///
    /// Rows are never reordered on decode, so a `BOTTOM-UP` and a `TOP-DOWN` frame of one target
    /// are upside-down relative to each other. Named here rather than surfacing as an unexplained
    /// registration failure.
    #[error(
        "frame {idx} stores its rows {actual}, but frame {reference_idx} stores them \
         {expected}; the two are mirrored views and cannot be combined"
    )]
    RowOrderMismatch {
        idx: usize,
        actual: RowOrder,
        reference_idx: usize,
        expected: RowOrder,
    },

    /// Two frames carry different sensor patterns, or one carries a pattern and the other none,
    /// so the same pixel is a different color in each.
    #[error("frame {idx} has CFA pattern {actual:?}, but frame {reference_idx} has {expected:?}")]
    CfaPatternMismatch {
        idx: usize,
        actual: Option<CfaType>,
        reference_idx: usize,
        expected: Option<CfaType>,
    },

    #[error("frame {idx}, channel {channel}, pixel {pixel} has non-finite image value {value}")]
    NonFiniteImageSample {
        idx: usize,
        channel: usize,
        pixel: usize,
        value: f32,
    },

    #[error("{plane} for frame {idx} has invalid value {value} at pixel {pixel}")]
    InvalidQualityPlaneValue {
        idx: usize,
        plane: FramePlane,
        pixel: usize,
        value: f32,
    },

    /// The two frame-quality planes disagree about whether the frame has support at a pixel. The
    /// combine gates on coverage and divides the noise by confidence, so a pixel supported at zero confidence would have no finite noise and one
    /// confident at zero support would be dropped despite having data.
    #[error(
        "frame {idx} has coverage {coverage} with confidence {confidence} at pixel {pixel}: a pixel has support and confidence together or neither"
    )]
    FrameQualityPairMismatch {
        idx: usize,
        pixel: usize,
        coverage: f32,
        confidence: f32,
    },

    /// The run was cancelled while a frame was being checked.
    #[error("cancelled while checking a frame")]
    Cancelled,
}

/// The lights an error names, by their places in the list it was raised over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LightIdxs {
    pub(crate) idx: usize,
    /// The light it was compared with, where it was with one.
    pub(crate) against: Option<usize>,
}

impl LightIdxs {
    pub(crate) const fn one(idx: usize) -> Self {
        Self { idx, against: None }
    }
}

impl AdmissionError {
    /// The lights the error names; `None` for one of no light.
    pub(crate) const fn light_idxs(&self) -> Option<LightIdxs> {
        match self {
            Self::FrameDesc(FrameDescMismatch { idx, .. })
            | Self::StoredFrameChannels { idx, .. }
            | Self::StoredFramePlaneSamples { idx, .. }
            | Self::NonFiniteImageSample { idx, .. }
            | Self::InvalidQualityPlaneValue { idx, .. }
            | Self::FrameQualityPairMismatch { idx, .. } => Some(LightIdxs::one(*idx)),
            Self::SampleDomainMismatch {
                idx, reference_idx, ..
            }
            | Self::RowOrderMismatch {
                idx, reference_idx, ..
            }
            | Self::CfaPatternMismatch {
                idx, reference_idx, ..
            } => Some(LightIdxs {
                idx: *idx,
                against: Some(*reference_idx),
            }),
            Self::Cancelled => None,
        }
    }

    /// The error with each frame index, a position in the list it was raised over, mapped through
    /// `inputs` into the caller's numbering.
    pub(crate) fn renumbered(self, inputs: &[usize]) -> Self {
        match self {
            Self::FrameDesc(mismatch) => Self::FrameDesc(mismatch.renumbered(inputs)),
            Self::StoredFrameChannels {
                idx,
                expected,
                actual,
            } => Self::StoredFrameChannels {
                idx: inputs[idx],
                expected,
                actual,
            },
            Self::StoredFramePlaneSamples {
                idx,
                plane,
                expected,
                actual,
            } => Self::StoredFramePlaneSamples {
                idx: inputs[idx],
                plane,
                expected,
                actual,
            },
            Self::SampleDomainMismatch {
                idx,
                actual,
                reference_idx,
                expected,
            } => Self::SampleDomainMismatch {
                idx: inputs[idx],
                actual,
                reference_idx: inputs[reference_idx],
                expected,
            },
            Self::RowOrderMismatch {
                idx,
                actual,
                reference_idx,
                expected,
            } => Self::RowOrderMismatch {
                idx: inputs[idx],
                actual,
                reference_idx: inputs[reference_idx],
                expected,
            },
            Self::CfaPatternMismatch {
                idx,
                actual,
                reference_idx,
                expected,
            } => Self::CfaPatternMismatch {
                idx: inputs[idx],
                actual,
                reference_idx: inputs[reference_idx],
                expected,
            },
            Self::NonFiniteImageSample {
                idx,
                channel,
                pixel,
                value,
            } => Self::NonFiniteImageSample {
                idx: inputs[idx],
                channel,
                pixel,
                value,
            },
            Self::InvalidQualityPlaneValue {
                idx,
                plane,
                pixel,
                value,
            } => Self::InvalidQualityPlaneValue {
                idx: inputs[idx],
                plane,
                pixel,
                value,
            },
            Self::FrameQualityPairMismatch {
                idx,
                pixel,
                coverage,
                confidence,
            } => Self::FrameQualityPairMismatch {
                idx: inputs[idx],
                pixel,
                coverage,
                confidence,
            },
            Self::Cancelled => Self::Cancelled,
        }
    }
}

impl From<Cancelled> for AdmissionError {
    fn from(Cancelled: Cancelled) -> Self {
        Self::Cancelled
    }
}
