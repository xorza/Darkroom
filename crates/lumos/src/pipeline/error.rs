//! [`AlignStackError`]: the failures of calibrated-image and RAW registered stacking.

use std::path::PathBuf;

use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::calibration::error::CalibrationError;
use crate::combine::error::StackError;
use crate::error::{Cancelled, InvalidConfigField};
use crate::frame_store::error::FrameStoreError;
use crate::image::error::FrameDescError;
use crate::ingest::error::{AdmissionError, FrameLoadError};
use crate::io::error::{ImageError, LoadError};
use crate::pipeline::drop_reason::DropReason;
use crate::registration::error::RegistrationError;

#[derive(Debug, thiserror::Error)]
pub enum AlignStackError {
    #[error("no light frames provided")]
    NoFrames,
    #[error("stacking cancelled")]
    Cancelled,
    /// A light that could not be decoded, which [`ImageError`] names. Boxed because an inline
    /// [`ImageError`] is 96 bytes and would size the whole enum, and with it every success the
    /// pipeline returns.
    #[error(transparent)]
    Load(Box<ImageError>),
    /// The configuration cannot run over these lights, found before any light is worked.
    #[error("invalid configuration")]
    Config(#[from] AlignStackConfigError),
    /// The reference's stars, which no light could register to.
    #[error("reference frame {idx} cannot be registered to")]
    Reference {
        idx: usize,
        #[source]
        source: RegistrationError,
    },
    /// The anchor's stars, which no light registers to.
    #[error("no light registers to the anchor")]
    Anchor(#[source] RegistrationError),
    #[error("all {count} lights beside the reference were left out")]
    AllFramesDropped {
        count: usize,
        /// Why the first of them was. Boxed for the reason [`Self::Load`] is.
        #[source]
        first: Box<DropReason>,
    },
    /// [`Framing::Common`](crate::Framing::Common) over lights no one pixel is in all of.
    #[error("the lights have no area in common")]
    NoCommonArea,
    #[error("the frame around every light")]
    FramedSize(#[source] FrameDescError),
    #[error("cannot calibrate light frame '{path}'")]
    Calibration {
        path: PathBuf,
        /// Boxed for the reason [`Self::Load`] is.
        #[source]
        source: Box<CalibrationError>,
    },
    #[error("cannot reject cosmic rays in light frame '{path}'")]
    CosmicRay {
        path: PathBuf,
        #[source]
        source: CosmicRayError,
    },
    #[error(transparent)]
    FrameStore(#[from] FrameStoreError),
    /// A light failed the checks every frame of the set passes, whether as it was decoded or when
    /// the survivors were combined.
    #[error(transparent)]
    Admission(AdmissionError),
    #[error(transparent)]
    Stack(StackError),
    #[error("drizzle output grid")]
    DrizzledSize(#[from] FrameDescError),
}

/// Why an [`AlignStackConfig`](crate::AlignStackConfig) cannot run over its lights: a stage's
/// configuration, named by the stage — the stages' fields share names — or a rule across them.
#[derive(Debug, thiserror::Error)]
pub enum AlignStackConfigError {
    #[error("star detection")]
    Detection(#[source] InvalidConfigField),
    #[error("registration")]
    Registration(#[source] InvalidConfigField),
    #[error("cosmic-ray rejection")]
    CosmicRay(#[source] InvalidConfigField),
    #[error("combine")]
    Stack(#[source] InvalidConfigField),
    #[error("drizzle")]
    Drizzle(#[source] InvalidConfigField),
    #[error("frame filter")]
    Filter(#[source] InvalidConfigField),
    #[error("the anchor's size")]
    AnchorSize(#[source] FrameDescError),
    #[error("reference index {idx} out of range ({count} frames)")]
    ReferenceOutOfRange { idx: usize, count: usize },
}

impl From<Cancelled> for AlignStackError {
    fn from(Cancelled: Cancelled) -> Self {
        Self::Cancelled
    }
}

/// A decode stopped by the run's cancel token arrives as the run's own cancel, every other failure
/// as the file's.
impl From<ImageError> for AlignStackError {
    fn from(error: ImageError) -> Self {
        match error.kind {
            LoadError::Cancelled => Self::Cancelled,
            _ => Self::Load(Box::new(error)),
        }
    }
}

impl From<FrameLoadError> for AlignStackError {
    fn from(error: FrameLoadError) -> Self {
        match error {
            FrameLoadError::Decode(error) => error.into(),
            FrameLoadError::Store(error) => error.into(),
        }
    }
}

impl From<AdmissionError> for AlignStackError {
    fn from(error: AdmissionError) -> Self {
        match error {
            AdmissionError::Cancelled => Self::Cancelled,
            error => Self::Admission(error),
        }
    }
}

/// A combine failure arrives at the one path a caller matches it on: a cancel, an empty set or a
/// frame-store failure as the pipeline's own, everything else as the combine's.
impl From<StackError> for AlignStackError {
    fn from(error: StackError) -> Self {
        match error {
            StackError::Cancelled => Self::Cancelled,
            StackError::NoFrames => Self::NoFrames,
            StackError::FrameStore(error) => Self::FrameStore(error),
            StackError::Admission(error) => Self::Admission(error),
            StackError::Config(error) => Self::Config(AlignStackConfigError::Stack(error)),
            error => Self::Stack(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use crate::io::error::{ImageError, LoadError};
    use crate::pipeline::error::AlignStackError;

    /// A decode the run's token stopped is the run's cancel, and a file failure names its path
    /// once, as the decoder's error already does.
    #[test]
    fn a_decode_error_converts_by_its_case() {
        let path = PathBuf::from("/lights/l1.fits");
        let cancelled = AlignStackError::from(ImageError::new(&path, LoadError::Cancelled));
        assert!(
            matches!(cancelled, AlignStackError::Cancelled),
            "{cancelled:?}"
        );

        let missing = AlignStackError::from(ImageError::new(
            &path,
            io::Error::from(io::ErrorKind::NotFound),
        ));
        assert!(matches!(missing, AlignStackError::Load(_)), "{missing:?}");
        assert_eq!(missing.to_string().matches("/lights/l1.fits").count(), 1);
    }
}
