//! The errors of a stack: its configuration's and its run's.

use std::convert::Infallible;

use thiserror::Error;

use crate::error::{Cancelled, InvalidConfigField};
use crate::frame::frame_plane::FramePlane;
use crate::frame_store::error::FrameStoreError;
use crate::image::error::FrameDimensionMismatch;
use crate::ingest::error::{AdmissionError, FrameLoadError};
use crate::io::error::{ImageError, LoadError};
use common::USize2;

#[derive(Debug, Error)]
pub enum StackError {
    /// A [`crate::StackConfig`] parameter outside its range.
    #[error(transparent)]
    Config(#[from] InvalidConfigField),

    #[error(transparent)]
    FrameStore(#[from] FrameStoreError),

    #[error("no frames provided")]
    NoFrames,

    #[error("cancelled")]
    Cancelled,

    /// A normalization fits each frame to the set's reference over the pixels both measured.
    #[error("frame {idx} shares no measured pixel with the reference frame")]
    NoCommonCoverage { idx: usize },

    /// Multiplicative normalization divides by each frame's median, and this one is not positive.
    #[error(
        "frame {idx} has median {median} in slot {slot}; a multiplicative normalization needs a positive one"
    )]
    NonPositiveMedian {
        idx: usize,
        /// A channel, or a color of a mosaic.
        slot: usize,
        median: f32,
    },

    /// A normalization that scales each frame by its own spread found this one's spread no larger
    /// than its white noise: the slot holds no signal structure to scale by.
    #[error(
        "frame {idx} has spread {spread} in slot {slot}, no larger than its white noise {noise}; \
         it holds no signal to scale a normalization by"
    )]
    NoSignalScale {
        idx: usize,
        /// A channel, or a color of a mosaic.
        slot: usize,
        spread: f32,
        noise: f32,
    },

    /// `Weighting::Noise` weighs each frame by its inverse noise variance, and this frame measured
    /// none: only synthetic data has no noise at all.
    #[error("frame {idx} has no measured noise to weight by; use Equal weighting")]
    NoNoiseToWeigh { idx: usize },

    /// `Weighting::PointSource` weighs each frame by the width of its stars, and nothing measured
    /// this one's: it was not registered, or has no star wider than a pixel.
    #[error("frame {idx} has no measured star width, which PointSource weighting needs")]
    UnknownFwhm { idx: usize },

    /// [`RejectionScale::CcdModel`](crate::RejectionScale::CcdModel) needs the frame's gain for its
    /// photon term, and the first frame of the set states none.
    #[error(
        "frame {idx} states no gain, which CCD-model rejection needs; use Robust rejection or \
         give every frame its gain"
    )]
    UnknownGain { idx: usize },

    /// A file that could not be decoded, held as the decoder's own error, which names the path and
    /// stays matchable on which decode failed. Refused: a variant around an `io::Error`, which
    /// printed the path twice and flattened the cause. A cancelled decode arrives as
    /// [`Self::Cancelled`].
    #[error(transparent)]
    ImageLoad(ImageError),

    #[error("{plane} dimensions for frame {idx} do not match: expected {expected}, got {actual}")]
    PlaneDimensionMismatch {
        idx: usize,
        plane: FramePlane,
        expected: USize2,
        actual: USize2,
    },

    /// A frame failed the checks every frame of a set passes before it is combined.
    #[error(transparent)]
    Admission(AdmissionError),
}

impl StackError {
    /// The error with each frame index it holds, a position in the list it was raised over, read
    /// through `inputs` into the caller's own numbering of those frames.
    pub(crate) fn renumbered(self, inputs: &[usize]) -> Self {
        match self {
            Self::NonPositiveMedian { idx, slot, median } => Self::NonPositiveMedian {
                idx: inputs[idx],
                slot,
                median,
            },
            Self::NoSignalScale {
                idx,
                slot,
                spread,
                noise,
            } => Self::NoSignalScale {
                idx: inputs[idx],
                slot,
                spread,
                noise,
            },
            Self::NoCommonCoverage { idx } => Self::NoCommonCoverage { idx: inputs[idx] },
            Self::NoNoiseToWeigh { idx } => Self::NoNoiseToWeigh { idx: inputs[idx] },
            Self::UnknownFwhm { idx } => Self::UnknownFwhm { idx: inputs[idx] },
            Self::UnknownGain { idx } => Self::UnknownGain { idx: inputs[idx] },
            Self::PlaneDimensionMismatch {
                idx,
                plane,
                expected,
                actual,
            } => Self::PlaneDimensionMismatch {
                idx: inputs[idx],
                plane,
                expected,
                actual,
            },
            Self::Admission(error) => Self::Admission(error.renumbered(inputs)),
            error @ (Self::Config(_)
            | Self::FrameStore(_)
            | Self::NoFrames
            | Self::Cancelled
            | Self::ImageLoad(_)) => error,
        }
    }
}

impl From<FrameDimensionMismatch> for StackError {
    fn from(mismatch: FrameDimensionMismatch) -> Self {
        Self::Admission(AdmissionError::DimensionMismatch(mismatch))
    }
}

/// A frame refused at admission is the run's refusal, a cancel inside the checks the run's cancel.
impl From<AdmissionError> for StackError {
    fn from(error: AdmissionError) -> Self {
        match error {
            AdmissionError::Cancelled => Self::Cancelled,
            error => Self::Admission(error),
        }
    }
}

/// Cancellation is the run stopping, not a file failing, so a cancelled decode leaves the load
/// error behind and reports as the stack's own.
impl From<ImageError> for StackError {
    fn from(error: ImageError) -> Self {
        match error.kind {
            LoadError::Cancelled => Self::Cancelled,
            _ => Self::ImageLoad(error),
        }
    }
}

impl From<FrameLoadError> for StackError {
    fn from(error: FrameLoadError) -> Self {
        match error {
            FrameLoadError::Decode(error) => error.into(),
            FrameLoadError::Store(error) => error.into(),
        }
    }
}

/// The error of a step no run takes.
impl From<Infallible> for StackError {
    fn from(never: Infallible) -> Self {
        match never {}
    }
}

impl From<Cancelled> for StackError {
    fn from(Cancelled: Cancelled) -> Self {
        Self::Cancelled
    }
}

#[cfg(test)]
mod tests {
    use common::ErrorChain;
    use imaginarium::{ChannelLayout, PlanarDesc};
    use std::error::Error as _;
    use std::io;
    use std::path::PathBuf;

    use crate::combine::error::*;
    use crate::image::metadata::image_provenance::RowOrder;

    /// Survivors 0, 1 and 2 are inputs 0, 3 and 5: a frame index and a reference index both read
    /// through the list, and an error that names no frame comes back as it was.
    #[test]
    fn a_renumbered_error_names_the_callers_frames() {
        let inputs = [0, 3, 5];
        let error = StackError::Admission(AdmissionError::RowOrderMismatch {
            idx: 2,
            actual: RowOrder::BottomUp,
            reference_idx: 1,
            expected: RowOrder::TopDown,
        })
        .renumbered(&inputs);
        assert!(
            matches!(
                error,
                StackError::Admission(AdmissionError::RowOrderMismatch {
                    idx: 5,
                    reference_idx: 3,
                    ..
                })
            ),
            "{error:?}"
        );
        assert!(matches!(
            StackError::NoNoiseToWeigh { idx: 1 }.renumbered(&inputs),
            StackError::NoNoiseToWeigh { idx: 3 }
        ));
        assert!(matches!(
            StackError::UnknownFwhm { idx: 2 }.renumbered(&inputs),
            StackError::UnknownFwhm { idx } if idx == inputs[2]
        ));
        assert!(matches!(
            StackError::NoCommonCoverage { idx: 2 }.renumbered(&inputs),
            StackError::NoCommonCoverage { idx: 5 }
        ));
        assert!(matches!(
            StackError::NoFrames.renumbered(&inputs),
            StackError::NoFrames
        ));
    }

    #[test]
    fn each_plane_carries_its_own_range_and_label() {
        for (plane, value, accepted) in [
            // Coverage is the fraction of the pixel that had support.
            (FramePlane::Coverage, 0.0, true),
            (FramePlane::Coverage, 1.0, true),
            (FramePlane::Coverage, -0.001, false),
            (FramePlane::Coverage, 1.001, false),
            // Confidence is an interpolation weight — non-negative, no upper bound.
            (FramePlane::Confidence, 0.0, true),
            (FramePlane::Confidence, 5.0, true),
            (FramePlane::Confidence, -0.001, false),
            // A calibrated channel may sit below zero once the dark is subtracted.
            (FramePlane::Channel, -1000.0, true),
            (FramePlane::Channel, 1000.0, true),
        ] {
            assert_eq!(plane.accepts(value), accepted, "{plane} accepting {value}");
        }

        for plane in [
            FramePlane::Channel,
            FramePlane::Coverage,
            FramePlane::Confidence,
        ] {
            assert!(!plane.accepts(f32::NAN), "{plane} accepted NaN");
            assert!(!plane.accepts(f32::INFINITY), "{plane} accepted infinity");
        }

        // The labels reach users through the error messages below.
        assert_eq!(FramePlane::Channel.to_string(), "a channel");
        assert_eq!(FramePlane::Coverage.to_string(), "coverage");
        assert_eq!(FramePlane::Confidence.to_string(), "confidence");
    }

    #[test]
    fn no_frames_error_message() {
        let err = StackError::NoFrames;
        assert_eq!(err.to_string(), "no frames provided");
        assert_eq!(
            StackError::NoCommonCoverage { idx: 3 }.to_string(),
            "frame 3 shares no measured pixel with the reference frame"
        );
    }

    /// A load failure travels as the decoder's own error: the path appears once, the variant stays
    /// matchable, and `source()` reaches the cause.
    #[test]
    fn a_load_failure_states_the_path_once_and_stays_typed() {
        let path = PathBuf::from("/path/to/image.fits");
        let error = StackError::from(ImageError::new(
            &path,
            io::Error::new(io::ErrorKind::NotFound, "file not found"),
        ));

        assert_eq!(error.to_string(), "failed to load '/path/to/image.fits'");
        let message = ErrorChain::new(&error).to_string();
        assert_eq!(
            message,
            "failed to load '/path/to/image.fits': failed to read the file: file not found"
        );
        assert_eq!(message.matches("/path/to/image.fits").count(), 1);
        assert!(matches!(
            error,
            StackError::ImageLoad(ImageError {
                kind: LoadError::Io(_),
                ..
            })
        ));

        let source = error.source().expect("the decode's own cause");
        assert!(source.downcast_ref::<LoadError>().is_some(), "{source}");

        let cancelled = StackError::from(ImageError::new(&path, LoadError::Cancelled));
        assert!(matches!(cancelled, StackError::Cancelled), "{cancelled:?}");
    }

    /// Variants carrying a shared payload print what the payload prints; the wording lives with the
    /// type that owns it.
    #[test]
    fn shared_payloads_are_reported_transparently() {
        let store = StackError::from(FrameStoreError::WriteFile {
            path: PathBuf::from("/tmp/cache/frame.bin"),
            source: io::Error::other("disk full"),
        });
        assert_eq!(
            store.to_string(),
            "failed to write frame-store file '/tmp/cache/frame.bin'"
        );
        assert_eq!(
            ErrorChain::new(&store).to_string(),
            "failed to write frame-store file '/tmp/cache/frame.bin': disk full"
        );

        let mismatch = FrameDimensionMismatch::check(
            5,
            PlanarDesc::new((100, 100), ChannelLayout::Rgb),
            PlanarDesc::new((200, 100), ChannelLayout::Rgb),
        )
        .unwrap_err();
        assert_eq!(
            StackError::from(mismatch).to_string(),
            "frame 5 is 200x100x3, expected 100x100x3"
        );
    }
}
