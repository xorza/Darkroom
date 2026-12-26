//! [`FloatScale`]: what a caller says of the samples of a floating-point file, and [`SampleScale`]:
//! how a file's stored samples reach `[0, 1]`.

use serde::Serialize;

use crate::image::metadata::sample_domain::ScaleOrigin;
use crate::io::error::ScaleRefusal;

/// What samples in the source's units are divided by where only a `DATAMAX` says they are: the
/// 16-bit full scale, the depth essentially every camera that writes ADU into a float FITS
/// digitizes at. Siril and PixInsight both use it.
const FLOAT_ADU_DIVISOR: f64 = 65_535.0;

/// How the sample scale of a floating-point file, a FITS or a TIFF, is decided.
///
/// An integer `BITPIX` fixes what one sample is worth, but `BITPIX = -32` and `-64` declare no
/// span and a float TIFF states nothing, so these are the inputs whose scale the file may not
/// settle, and the caller knows.
///
/// The reference readers split three ways: PixInsight assumes `[0, 1]` with a configurable input
/// range, Siril scans the pixel data, and astropy does not normalize. Scanning is ruled out here:
/// a divisor read off each frame's own extrema differs frame to frame, which
/// [`crate::AdmissionError::SampleDomainMismatch`] exists to reject.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub enum FloatScale {
    /// Decide from `DATAMAX`: a maximum past [`Self::NORMALIZED_MAX`] means the samples are ADU and
    /// they are divided by the 16-bit full scale; anything else, a `DATAMAX` of about 1 or none at
    /// all, is taken as already normalized. Samples that show otherwise are refused.
    #[default]
    Auto,
    /// Take the samples as already normalized, whatever `DATAMAX` says: for a file whose
    /// `DATAMAX` describes the sensor rather than the samples, or one another program normalized.
    Normalized {
        /// What one unit of the samples is worth in the source's own units, as 65535 for a master
        /// Siril or DeepSkyStacker wrote from 16-bit frames. It relates the file to frames of a
        /// declared scale; with `None` it relates only to others read as normalized.
        unit: Option<f64>,
    },
    /// What one normalized unit is worth in the source's own units, past [`Self::NORMALIZED_MAX`]:
    /// samples in those units are divided by it, and samples normalized already are read as
    /// [`Self::Normalized`] with it as their unit. So one setting reads the integer lights of a
    /// set, which take no scale of a caller, its masters in ADU and those a program normalized.
    FullScale(f64),
}

impl FloatScale {
    /// The most the samples of a normalized image reach; past it they are in the source's units.
    /// Siril's threshold for `DATAMAX`, and well clear of both the `[0, 1]` convention and the
    /// slight overshoot an interpolated or stacked frame can carry past unity.
    pub const NORMALIZED_MAX: f64 = 10.0;

    /// The scale of float samples beside `header`, one rule for FITS and TIFF.
    pub(crate) fn resolve(self, header: FloatHeader) -> Result<SampleScale, ScaleRefusal> {
        let FloatHeader { data_max, pedestal } = header;
        Ok(match self {
            Self::Auto => match data_max {
                Some(data_max) if data_max > Self::NORMALIZED_MAX => SampleScale {
                    maximum: MaximumRule::DataMax { data_max },
                    ..SampleScale::in_source_units(FLOAT_ADU_DIVISOR, pedestal)
                },
                _ => SampleScale {
                    maximum: MaximumRule::Normalized,
                    ..SampleScale::normalized(None, pedestal)
                },
            },
            Self::Normalized { unit } => {
                SampleScale::normalized(unit.map(full_scale).transpose()?, pedestal)
            }
            Self::FullScale(scale) => SampleScale {
                maximum: MaximumRule::SourceUnits,
                ..SampleScale::in_source_units(full_scale(scale)?, pedestal)
            },
        })
    }
}

/// What a floating-point file's header says of its samples; a TIFF says nothing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct FloatHeader {
    pub(crate) data_max: Option<f64>,
    /// The constant the file's writer added to its samples, in the source's units.
    pub(crate) pedestal: f64,
}

/// How a file's stored samples reach the pipeline's `[0, 1]` domain, and what a decoded unit is
/// worth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleScale {
    /// The decoder divides every physical sample by this.
    pub(crate) divisor: f64,
    /// What one decoded unit is worth in the source's own units: the divisor, but for a file whose
    /// samples were divided before.
    pub(crate) scale: f64,
    pub(crate) origin: ScaleOrigin,
    /// What the decoder takes off every physical sample before it divides: the constant the file's
    /// writer added. 0 for a lumos-written file.
    pub(crate) pedestal: f64,
    /// What a level of the header past [`FloatScale::NORMALIZED_MAX`] is divided by to be in the
    /// samples' units: 1 but beside samples divided before.
    pub(crate) level_unit: f64,
    pub(crate) maximum: MaximumRule,
}

/// What a frame's largest sample has to be for its [`SampleScale`] to hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MaximumRule {
    /// The scale rests on a statement that needs no check.
    Any,
    /// The samples were taken as already normalized because nothing declared otherwise: a maximum
    /// past [`FloatScale::NORMALIZED_MAX`] is ADU, and loading it as normalized would put the
    /// saturation level at 0.95 ADU.
    Normalized,
    /// The caller gave a full scale and not which side of it the samples are on: within
    /// [`FloatScale::NORMALIZED_MAX`] they were divided before, and dividing them again would leave
    /// a master that subtracts nothing.
    SourceUnits,
    /// The samples were taken to be in the source's units for the file's `DATAMAX`, which describes
    /// the sensor and not the samples where these are within [`FloatScale::NORMALIZED_MAX`].
    DataMax { data_max: f64 },
}

impl SampleScale {
    /// Samples in the source's units, of which `full_scale` make one, the `pedestal` its writer
    /// added among them.
    pub(crate) const fn in_source_units(full_scale: f64, pedestal: f64) -> Self {
        Self {
            divisor: full_scale,
            scale: full_scale,
            origin: ScaleOrigin::Declared,
            pedestal,
            level_unit: 1.0,
            maximum: MaximumRule::Any,
        }
    }

    /// Samples normalized before, from units of which `unit` make one of theirs. "Already
    /// normalized" says where the samples sit, not what one is worth in the source's own terms, so
    /// without a unit the scale stays a guess. The header's levels and its `pedestal` are in the
    /// source's units even so, 16-bit ones where no unit is given.
    fn normalized(unit: Option<f64>, pedestal: f64) -> Self {
        let level_unit = unit.unwrap_or(FLOAT_ADU_DIVISOR);
        Self {
            divisor: 1.0,
            scale: unit.unwrap_or(1.0),
            origin: match unit {
                Some(_) => ScaleOrigin::Declared,
                None => ScaleOrigin::Assumed,
            },
            pedestal: pedestal / level_unit,
            level_unit,
            maximum: MaximumRule::Any,
        }
    }

    /// The scale of a frame whose largest sample, as the file holds it, is `maximum`: this one, or,
    /// where the caller's full scale meets samples divided by it before, the one that divides them
    /// no more, which the decoder reads the samples again by. Refused where the samples are not
    /// what the file or its silence says. A frame of no positive sample is no evidence.
    pub(crate) fn settle(self, maximum: f64) -> Result<Self, ScaleRefusal> {
        let normalized = maximum > 0.0 && maximum <= FloatScale::NORMALIZED_MAX;
        match self.maximum {
            MaximumRule::Normalized if maximum > FloatScale::NORMALIZED_MAX => {
                Err(ScaleRefusal::Undeclared {
                    maximum: maximum as f32,
                })
            }
            MaximumRule::DataMax { data_max } if normalized => Err(ScaleRefusal::DataMax {
                maximum: maximum as f32,
                data_max,
            }),
            MaximumRule::SourceUnits if normalized => {
                Ok(Self::normalized(Some(self.scale), self.pedestal))
            }
            _ => Ok(self),
        }
    }

    /// The physical sample, as the file holds it, that decodes to `sample`.
    pub(crate) fn physical(&self, sample: f32) -> f64 {
        f64::from(sample) * self.divisor + self.pedestal
    }

    /// `level`, which the file's header states, as a decoded sample.
    pub(crate) fn decoded(&self, level: f64) -> f32 {
        let level = if level > FloatScale::NORMALIZED_MAX {
            level / self.level_unit
        } else {
            level
        };
        ((level - self.pedestal) / self.divisor) as f32
    }
}

/// `scale`, a caller's figure for a full scale, checked rather than trusted: one that is no number
/// or not positive would erase or invert the samples, and one a normalized image reaches says
/// nothing of the units.
fn full_scale(scale: f64) -> Result<f64, ScaleRefusal> {
    if scale.is_finite() && scale > FloatScale::NORMALIZED_MAX {
        Ok(scale)
    } else {
        Err(ScaleRefusal::FullScale { scale })
    }
}
