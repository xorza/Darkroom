use fits_well::io::{ChecksumReport, ChecksumStatus};
use serde::Serialize;

use crate::image::cfa::mosaic::Mosaic;
use crate::image::metadata::fits_checksum_provenance::{FitsChecksumProvenance, FitsChecksumState};
use crate::image::metadata::sample_domain::Pedestal;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};

/// Selects the image HDU decoded from a FITS container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum FitsHduSelector {
    /// Accept the file only when it contains exactly one image-bearing HDU.
    Auto,
    /// Select a zero-based HDU index.
    Idx(usize),
    /// Select an image extension by case-insensitive `EXTNAME` and optional `EXTVER`.
    Name {
        /// Extension name to match.
        extname: String,
        /// Extension version to match; a missing FITS `EXTVER` is version 1.
        extver: Option<i64>,
    },
}

/// Declares how a three-plane FITS image is interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FitsCubeInterpretation {
    /// Reject three-plane data because shape alone does not establish color semantics.
    Reject,
    /// Interpret planes 0, 1, and 2 as red, green, and blue.
    Rgb,
}

/// The sensor of a file that names no color pattern, as a mono camera's files do: no capture
/// program writes a keyword that says mono.
///
/// `BAYERPAT = 'TRUE'` names a mosaic without its phase, so it takes [`Self::Pattern`] or is
/// refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum UndeclaredCfa {
    /// Mono, unless the pixels of a sensor frame show a mosaic, which is refused.
    #[default]
    Infer,
    /// Mono, whatever the pixels show.
    Mono,
    /// This mosaic, in the convention `BAYERPAT` gives one.
    Pattern(Mosaic),
}

/// What a FITS `DATAMAX` states.
///
/// The FITS standard (4.0, §4.4.2.5) defines it as "the maximum valid physical value represented by
/// the array", which is what INDI writes. MaxIm DL and SBIG's extension read it as a saturation
/// level instead: "pixel values above this level are considered saturated" ([header
/// definitions](https://cdn.diffractionlimited.com/help/maximdl/FITS_File_Header_Definitions.htm)).
/// Either way it decides a floating-point HDU's scale under
/// [`FloatScale::Auto`](crate::FloatScale::Auto); a saturation level is stated unambiguously by
/// `SATURATE`, SExtractor's `SATUR_KEY`, which every load reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum FitsDataMax {
    /// The array's own maximum, the standard's meaning: it flags nothing.
    #[default]
    DataMaximum,
    /// A saturation level, MaxIm DL's and SBIG's meaning: every sample at or above 0.95 of it is
    /// flagged saturated, where no `SATURATE` states the level itself.
    SaturationLevel,
}

/// Controls checksum validation for the selected FITS HDU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FitsChecksumPolicy {
    Ignore,
    /// Verify either checksum when present and reject invalid values.
    VerifyIfPresent,
    /// Require both `DATASUM` and `CHECKSUM` to be present and valid.
    RequireValid,
}

impl FitsChecksumPolicy {
    /// HDU `idx`'s checksum `report` under this policy: an error where the policy refuses it, else
    /// the provenance it gives. Not for [`Self::Ignore`], which reads nothing.
    pub(crate) fn judge(
        self,
        report: ChecksumReport,
        idx: usize,
    ) -> Result<FitsChecksumProvenance, FitsLoadError> {
        match self {
            Self::Ignore => unreachable!("ignore policy returned before verification"),
            Self::VerifyIfPresent => {
                if report.has_invalid() {
                    return Err(FitsLoadError::from(FitsRefusal::InvalidChecksum {
                        hdu: idx,
                        report,
                    }));
                }
            }
            Self::RequireValid => {
                if !report.is_valid() {
                    return Err(FitsLoadError::from(FitsRefusal::ChecksumRequired {
                        hdu: idx,
                        report,
                    }));
                }
            }
        }
        Ok(checksum_provenance(report))
    }
}

fn checksum_state(status: ChecksumStatus) -> FitsChecksumState {
    match status {
        ChecksumStatus::Absent => FitsChecksumState::Absent,
        ChecksumStatus::Unknown => FitsChecksumState::Unknown,
        ChecksumStatus::Valid => FitsChecksumState::Valid,
        ChecksumStatus::Invalid => {
            unreachable!("invalid FITS checksum is rejected before provenance is constructed")
        }
    }
}

fn checksum_provenance(report: ChecksumReport) -> FitsChecksumProvenance {
    FitsChecksumProvenance {
        datasum: checksum_state(report.datasum),
        checksum: checksum_state(report.checksum),
    }
}

/// FITS-specific selection and validation policy.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FitsLoadConfig {
    pub hdu: FitsHduSelector,
    pub cube: FitsCubeInterpretation,
    pub checksum: FitsChecksumPolicy,
    /// What `DATAMAX` states: the array's maximum by default.
    pub data_max: FitsDataMax,
    /// The sensor of a file that names no pattern, or a mosaic of no stated phase.
    pub undeclared_cfa: UndeclaredCfa,
    /// The pedestal a frame's values carry, in its physical units, when the header records none.
    /// Only a lumos-written file records one; a third-party file usually keeps the camera offset in
    /// the data and says nothing, so the default is [`Pedestal::Unknown`], which calibration then
    /// refuses to relate to a frame whose pedestal is known.
    pub pedestal: Pedestal,
}

impl Default for FitsLoadConfig {
    fn default() -> Self {
        Self {
            hdu: FitsHduSelector::Auto,
            cube: FitsCubeInterpretation::Reject,
            checksum: FitsChecksumPolicy::VerifyIfPresent,
            data_max: FitsDataMax::DataMaximum,
            undeclared_cfa: UndeclaredCfa::Infer,
            pedestal: Pedestal::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::io::fits::fits_load_config::{
        FitsChecksumPolicy, FitsCubeInterpretation, FitsHduSelector, FitsLoadConfig,
    };

    #[test]
    fn scientific_fits_defaults_require_unambiguous_image_semantics() {
        let options = FitsLoadConfig::default();
        assert_eq!(options.hdu, FitsHduSelector::Auto);
        assert_eq!(options.cube, FitsCubeInterpretation::Reject);
        assert_eq!(options.checksum, FitsChecksumPolicy::VerifyIfPresent);
    }
}
