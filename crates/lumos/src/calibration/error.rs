//! Why a calibration bundle does not fit the frame it was asked to calibrate.

use crate::calibration::calibration_component::CalibrationComponent;
use crate::calibration::master_role::MasterRole;
use crate::combine::error::StackError;
use crate::error::Cancelled;
use crate::frame::error::{ConditionMismatch, SettingMismatch};
use crate::image::cfa::cfa_color::CfaColor;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::metadata::sample_domain::SampleDomain;
use crate::ingest::error::AdmissionError;
use common::USize2;

/// A calibration master does not describe the same measurement as the light it is applied to.
///
/// Every variant is bad input, not a broken invariant: masters come from user-chosen files.
/// Not `Eq`: [`Self::SampleDomainMismatch`] holds float spans.
#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum CalibrationError {
    /// The light already lost a part to calibration (`LUMCALB`, `LUMCALD`, `LUMCALF`, or this set
    /// calibrated it); a second pass would remove it twice.
    #[error("the light frame is already calibrated")]
    AlreadyCalibrated,
    #[error("calibration-master construction was cancelled")]
    Cancelled,
    /// The flat, after its own bias or flat-dark is subtracted, has no positive mean to normalize
    /// by, in the given color of its mosaic or over the whole frame of a mono sensor (`None`).
    #[error("the subtracted flat has no positive mean{}", color.map_or(String::new(), |color| format!(" in its {color} photosites")))]
    NonPositiveFlat { color: Option<CfaColor> },
    /// A defect map without the dark or the flat it was detected on.
    #[error("a defect map is held without the dark or the flat it was detected on")]
    DefectsWithoutMaster,
    /// A bias beside a dark that still holds it: the bias would be subtracted twice.
    #[error("a bias is held beside a dark that still holds it")]
    UnseparatedDark,
    /// Flat-darks without a flat: a flat-dark calibrates the flats and nothing else.
    #[error("{count} flat-darks were given and no flat for them to calibrate")]
    FlatDarksWithoutFlats { count: usize },
    /// A stored flat divisor holds a sample a prepared flat cannot: not finite, or below the floor
    /// every prepared flat is raised to.
    #[error("the stored flat divisor holds {value} at pixel {idx}, which no prepared flat holds")]
    InvalidFlatDivisor { idx: usize, value: f32 },
    /// The flat still holds an additive offset (pedestal kept or unknown) and the set has no bias
    /// or flat-dark to remove it; dividing would add an inverse-vignetting pattern of the offset.
    #[error("the flat holds an offset, and the set has no bias or flat-dark to subtract it")]
    FlatWithoutSubtractor,
    /// A master lost more to calibration than its role allows: a bias anything, a dark or a
    /// flat-dark more than its bias, a flat its own response.
    #[error("the {component} master lost more to calibration than a {component} master can")]
    OverCalibratedMaster { component: MasterRole },
    /// The flat-dark holds a part the flat already lost when stacked, beside one the flat still
    /// holds, and the set has no bias to separate the two.
    #[error(
        "the flat-dark would remove a part the flat already lost, and the set has no bias to separate it"
    )]
    UnusableFlatDark,
    /// The light still holds an additive offset and the set has a flat but nothing that removes
    /// it: `(S + b)/flat` puts the offset `b` under the flat's vignetting.
    #[error("the light holds an offset, and the set has a flat but no dark or bias to subtract it")]
    LightWithoutSubtractor,
    /// An additive master was taken under other conditions than the frame: another sensor
    /// setting, or a dark of another exposure it cannot be scaled from.
    #[error("the {component} master does not match the frame it calibrates")]
    MasterMismatch {
        component: MasterRole,
        source: MasterMismatch,
    },
    /// The flat was read at another binning than the light: its photosites are not the light's.
    #[error("the {component} master was read at another binning than the light")]
    SettingMismatch {
        component: MasterRole,
        source: SettingMismatch,
    },
    /// A calibration master has a different sensor pattern than the rest of the bundle (at
    /// assembly) or than the light (at calibration).
    #[error("{component} master CFA pattern {master:?} does not match {expected:?}")]
    CfaPatternMismatch {
        component: MasterRole,
        expected: CfaType,
        master: CfaType,
    },
    /// A calibration master was taken with another camera than the light; both state one.
    #[error("{component} master was taken with {master}, the light with {light}")]
    InstrumentMismatch {
        component: MasterRole,
        light: String,
        master: String,
    },
    /// A calibration master's samples cannot be expressed in the frame's domain.
    ///
    /// Subtracting a master divided by one span from a frame divided by another is a silent
    /// no-op: a `[0, 1]` master against an unnormalized light removes ~0.01 from ~3000. Two
    /// declared spans in one unit are converted by their exact ratio; a different unit, or a
    /// span the decoder had to assume, is refused.
    #[error(
        "{component} master was decoded into sample domain {master}, which cannot be converted to \
         the {frame} of the frame it calibrates"
    )]
    SampleDomainMismatch {
        component: MasterRole,
        frame: SampleDomain,
        master: SampleDomain,
    },
    /// A calibration master covers a different sensor area than the frame it lines up with: the
    /// rest of the bundle (at assembly) or the light (at calibration).
    #[error("{component} master is {master}, expected {expected}")]
    DimensionMismatch {
        component: CalibrationComponent,
        expected: USize2,
        master: USize2,
    },
}

/// An additive master cannot be taken from the frame: another sensor setting, or dark signal of
/// another exposure it cannot be scaled from.
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq)]
pub enum MasterMismatch {
    /// The dark's exposure differs from the frame's and it cannot be scaled: it still holds the
    /// bias, which does not grow with exposure, or it was exposed for 0 s.
    #[error(
        "the dark's exposure {dark} s does not match the frame's {frame} s, and the dark cannot be scaled to it"
    )]
    Exposure { frame: f64, dark: f64 },
    #[error(transparent)]
    Setting(#[from] SettingMismatch),
}

/// Why the master a calibration stack subtracts from every frame cannot be taken from them: the
/// master itself, or frame `idx`.
#[derive(Debug, thiserror::Error)]
pub enum SubtractionError {
    /// The master covers another sensor area than frame `idx`.
    #[error("frame {idx} is {frame} on its sensor, but the master it subtracts is {subtractor}")]
    SubtractorShape {
        idx: usize,
        frame: USize2,
        subtractor: USize2,
    },

    /// The master is of another sensor pattern than frame `idx`.
    #[error(
        "frame {idx} has CFA pattern {frame:?}, but the master it subtracts has {subtractor:?}"
    )]
    SubtractorPattern {
        idx: usize,
        frame: CfaType,
        subtractor: CfaType,
    },

    /// The master cannot be expressed in frame `idx`'s domain.
    #[error(
        "frame {idx} was decoded into sample domain {frame}, which the subtracted master's {subtractor} cannot be converted to"
    )]
    SubtractorDomain {
        idx: usize,
        frame: Box<SampleDomain>,
        subtractor: Box<SampleDomain>,
    },

    /// The master lost, when stacked, everything its role holds or more than its role may lose.
    #[error("the {subtractor} master is calibrated past anything it could subtract")]
    OverCalibratedSubtractor { subtractor: MasterRole },

    /// The master holds more than a frame of the stacked role may lose before it is combined.
    #[error(
        "the {subtractor} master holds more than a {target} frame may lose before it is combined"
    )]
    SubtractorForRole {
        target: MasterRole,
        subtractor: MasterRole,
    },

    /// Frame `idx` already lost a part of what the master holds; subtracting removes it twice.
    #[error("frame {idx} already lost part of what the {subtractor} master holds")]
    SubtractedTwice { idx: usize, subtractor: MasterRole },

    /// The master was taken under other conditions than frame `idx`.
    #[error("frame {idx} cannot take the subtracted master")]
    SubtractorConditions { idx: usize, source: MasterMismatch },
}

/// Why one role's master could not be stacked: the stack, the subtracted master, or the
/// conditions the frames had to share.
#[derive(Debug, thiserror::Error)]
pub enum MasterStackError {
    #[error(transparent)]
    Stack(#[from] StackError),
    #[error(transparent)]
    Subtraction(#[from] SubtractionError),
    /// The frames were not all taken under the conditions they must share: one sensor setting,
    /// and for a dark or a flat-dark one exposure.
    #[error("the {role} frames do not share the conditions a master's frames must")]
    Conditions {
        role: MasterRole,
        source: ConditionMismatch,
    },
}

/// A frame the stack refused at admission.
impl From<AdmissionError> for MasterStackError {
    fn from(error: AdmissionError) -> Self {
        Self::Stack(error.into())
    }
}

impl From<Cancelled> for MasterStackError {
    fn from(cancelled: Cancelled) -> Self {
        Self::Stack(cancelled.into())
    }
}

/// Why [`CalibrationMasters::build`](crate::CalibrationMasters::build) could not build the masters.
#[derive(Debug, thiserror::Error)]
pub enum MasterBuildError {
    /// A role's master could not be stacked.
    #[error(transparent)]
    Stack(MasterStackError),
    /// The stacked masters do not make a set.
    #[error(transparent)]
    Calibration(CalibrationError),
    /// The build was cancelled: between roles, inside a role's stack, or while the set was
    /// assembled.
    #[error("calibration master build cancelled")]
    Cancelled,
}

/// A cancel inside a role's stack is the build's cancel.
impl From<MasterStackError> for MasterBuildError {
    fn from(error: MasterStackError) -> Self {
        match error {
            MasterStackError::Stack(StackError::Cancelled) => Self::Cancelled,
            error => Self::Stack(error),
        }
    }
}

/// A role's stack that fails before its master's own checks.
impl From<StackError> for MasterBuildError {
    fn from(error: StackError) -> Self {
        MasterStackError::Stack(error).into()
    }
}

impl From<Cancelled> for MasterBuildError {
    fn from(Cancelled: Cancelled) -> Self {
        Self::Cancelled
    }
}

impl From<Cancelled> for CalibrationError {
    fn from(Cancelled: Cancelled) -> Self {
        Self::Cancelled
    }
}

/// A cancel while the set is assembled is the build's cancel.
impl From<CalibrationError> for MasterBuildError {
    fn from(error: CalibrationError) -> Self {
        match error {
            CalibrationError::Cancelled => Self::Cancelled,
            error => Self::Calibration(error),
        }
    }
}

/// Why an additive master cannot be taken from a frame, as each caller's error names it.
#[derive(Debug)]
pub(crate) enum SubtractionFault {
    /// The master was taken under other conditions than the frame.
    Conditions {
        role: MasterRole,
        source: MasterMismatch,
    },
    /// The master's domain cannot be expressed in the frame's.
    Domain {
        role: MasterRole,
        frame: SampleDomain,
        master: SampleDomain,
    },
}

impl From<SubtractionFault> for CalibrationError {
    fn from(fault: SubtractionFault) -> Self {
        match fault {
            SubtractionFault::Conditions { role, source } => Self::MasterMismatch {
                component: role,
                source,
            },
            SubtractionFault::Domain {
                role,
                frame,
                master,
            } => Self::SampleDomainMismatch {
                component: role,
                frame,
                master,
            },
        }
    }
}

impl SubtractionError {
    /// The `fault` of taking a master from frame `idx` of a calibration stack.
    pub(super) fn of_frame(idx: usize, fault: SubtractionFault) -> Self {
        match fault {
            SubtractionFault::Conditions { source, .. } => {
                Self::SubtractorConditions { idx, source }
            }
            SubtractionFault::Domain { frame, master, .. } => Self::SubtractorDomain {
                idx,
                frame: Box::new(frame),
                subtractor: Box::new(master),
            },
        }
    }
}
