//! [`AlignStackError`]: the failures of calibrated-image and RAW registered stacking.

use std::fmt;
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};

use crate::calibration::cosmic_ray::error::CosmicRayError;
use crate::calibration::error::CalibrationError;
use crate::combine::error::StackError;
use crate::error::{Cancelled, InvalidConfigField};
use crate::frame_store::error::FrameStoreError;
use crate::image::error::FrameDescError;
use crate::ingest::error::{AdmissionError, FrameLoadError, LightIdxs};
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
        /// Why the first that did not register was, or the first of all where a filter left out
        /// every one. Boxed for the reason [`Self::Load`] is.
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
    /// A failure `source` states by a light's index, with that light's file and, where it was
    /// compared with another light, that one's: from a run over files alone.
    #[error("light frame '{}'{}", path.display(), Against(against.as_deref()))]
    Light {
        path: PathBuf,
        against: Option<PathBuf>,
        #[source]
        source: Box<Self>,
    },
}

/// The end of a message about one light compared with another's file, empty for a light alone.
struct Against<'a>(Option<&'a Path>);

impl Display for Against<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.0
            .map_or(Ok(()), |path| write!(f, " against '{}'", path.display()))
    }
}

impl AlignStackError {
    /// The error with the files of the lights it names by index in `lights`; any other as it is.
    pub(super) fn with_paths(self, lights: &[&Path]) -> Self {
        let named = match &self {
            Self::Reference { idx, .. } => Some(LightIdxs::one(*idx)),
            Self::Admission(error) => error.light_idxs(),
            Self::Stack(error) => error.light_idxs(),
            Self::NoFrames
            | Self::Cancelled
            | Self::Load(_)
            | Self::Config(_)
            | Self::Anchor(_)
            | Self::AllFramesDropped { .. }
            | Self::NoCommonArea
            | Self::FramedSize(_)
            | Self::Calibration { .. }
            | Self::CosmicRay { .. }
            | Self::FrameStore(_)
            | Self::DrizzledSize(_)
            | Self::Light { .. } => None,
        };
        match named {
            None => self,
            Some(LightIdxs { idx, against }) => Self::Light {
                path: lights[idx].to_path_buf(),
                against: against.map(|idx| lights[idx].to_path_buf()),
                source: Box::new(self),
            },
        }
    }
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
    use std::path::{Path, PathBuf};

    use crate::image::metadata::image_provenance::RowOrder;
    use crate::ingest::error::AdmissionError;
    use crate::io::error::{ImageError, LoadError};
    use crate::pipeline::error::{AlignStackConfigError, AlignStackError};

    /// A failure that names lights by index gets their files, the second one where it compares
    /// two; one of no light, or of a light the run does not have, comes back as it is.
    #[test]
    fn a_failure_of_a_light_names_its_file() {
        let lights = [Path::new("a.fits"), Path::new("b.fits")];
        let mirrored = AlignStackError::Admission(AdmissionError::RowOrderMismatch {
            idx: 1,
            actual: RowOrder::BottomUp,
            reference_idx: 0,
            expected: RowOrder::TopDown,
        })
        .with_paths(&lights);
        assert_eq!(
            mirrored.to_string(),
            "light frame 'b.fits' against 'a.fits'"
        );
        let AlignStackError::Light { source, .. } = mirrored else {
            unreachable!("the light is named");
        };
        assert!(matches!(
            *source,
            AlignStackError::Admission(AdmissionError::RowOrderMismatch { .. })
        ));

        let alone = AlignStackError::Admission(AdmissionError::NonFiniteImageSample {
            idx: 0,
            channel: 0,
            pixel: 0,
            value: f32::NAN,
        });
        assert_eq!(
            alone.with_paths(&lights).to_string(),
            "light frame 'a.fits'"
        );

        assert!(matches!(
            AlignStackError::Cancelled.with_paths(&lights),
            AlignStackError::Cancelled
        ));
        let out_of_range =
            AlignStackError::from(AlignStackConfigError::ReferenceOutOfRange { idx: 2, count: 2 });
        assert!(matches!(
            out_of_range.with_paths(&lights),
            AlignStackError::Config(AlignStackConfigError::ReferenceOutOfRange { idx: 2, .. })
        ));
    }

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
