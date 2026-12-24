//! The keywords that carry an image's [`SampleDomain`](crate::SampleDomain), quantization σ and
//! saturation record through a lumos-written FITS file.
//!
//! Normalized samples carry their divisor as `BSCALE`, so FITS readers recover source values in the
//! stated `BUNIT`. The rest of the domain cannot be recovered from the data, so every field,
//! including the origin of an assumed scale, is written to keep a reloaded master commensurate
//! with its source frames.

use fits_well::header::{Header, Keyword, keywords};
use fits_well::image::{Bitpix, Metadata as FitsMetadata, Scaling};

use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::sample_domain::{Pedestal, ScaleOrigin};
use crate::io::fits::error::{FitsLoadError, FitsRefusal};

/// The scale the samples were divided by when lumos wrote them, beside the `BSCALE` any program may
/// rewrite.
const RECORDED_SCALE: Keyword = Keyword::new("LUMSCALE");
/// Whether [`RECORDED_SCALE`] was declared or assumed: present exactly when it is.
pub(crate) const SCALE_ORIGIN: Keyword = Keyword::new("LUMSORIG");
pub(crate) const PEDESTAL: Keyword = Keyword::new("LUMPED");
pub(crate) const PEDESTAL_LEVEL: Keyword = Keyword::new("LUMPEDLV");
/// In the samples' own (normalized) units, so a reader takes it as it stands.
const QUANTIZATION_SIGMA: Keyword = Keyword::new("LUMQSIG");
/// That every saturated pixel is flagged in the image's flags extension. A calibrated frame has no
/// level left to mark them by, so a reload learns it here; `SATURATE` says it for a frame as
/// decoded.
const SATURATION_FLAGGED: Keyword = Keyword::new("LUMSATF");

const DECLARED: &str = "DECLARED";
const ASSUMED: &str = "ASSUMED";
const REMOVED: &str = "REMOVED";
const KEPT: &str = "KEPT";

/// The scaling normalized samples are written with: `BSCALE` the domain's scale, so the physical
/// values are the source's own, in its `BUNIT`.
pub(crate) fn scaling(metadata: &ImageMetadata) -> Scaling {
    metadata
        .derived
        .domain()
        .map_or(Scaling::IDENTITY, |domain| Scaling {
            bscale: domain.scale,
            ..Scaling::IDENTITY
        })
}

/// Write what `metadata` says its samples are worth beside the `BSCALE` of [`scaling`]: the domain,
/// the quantization σ, and whether every saturated pixel is flagged.
pub(super) fn write(header: &mut Header, metadata: &ImageMetadata) -> fits_well::Result<()> {
    if let Some(domain) = metadata.derived.domain() {
        header.set(RECORDED_SCALE, domain.scale)?;
        header.set(
            SCALE_ORIGIN,
            match domain.origin {
                ScaleOrigin::Declared => DECLARED,
                ScaleOrigin::Assumed => ASSUMED,
            },
        )?;
        match domain.pedestal {
            Pedestal::Removed => {
                header.set(PEDESTAL, REMOVED)?;
            }
            Pedestal::Kept(level) => {
                header.set(PEDESTAL, KEPT)?;
                header.set(PEDESTAL_LEVEL, level)?;
            }
            // Absent is how a reader learns that nothing is known.
            Pedestal::Unknown => {}
        }
        if let Some(unit) = &domain.unit {
            header.set("BUNIT", unit.as_str())?;
        }
    }
    if let Some(sigma) = metadata.derived.quantization_sigma() {
        debug_assert!(
            sigma.is_finite(),
            "a quantization sigma is a finite step: {sigma}"
        );
        debug_assert!(
            sigma >= 0.0,
            "a quantization sigma is a finite step: {sigma}"
        );
        header.set(QUANTIZATION_SIGMA, f64::from(sigma))?;
    }
    if metadata.derived.saturation_flagged() {
        header.set(SATURATION_FLAGGED, true)?;
    }
    Ok(())
}

/// The scale a lumos-written file states of its samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RecordedScale {
    /// What one stored sample is worth in the source's own units.
    pub(crate) scale: f64,
    pub(crate) origin: ScaleOrigin,
}

/// What a lumos-written header records of its samples, while the file is still as lumos wrote it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DomainRecord {
    /// `None` for an image of no domain, as a stretched one.
    pub(crate) scale: Option<RecordedScale>,
    pub(crate) pedestal: Option<Pedestal>,
    pub(crate) quantization_sigma: Option<f32>,
    /// Whether every saturated pixel is flagged.
    pub(crate) saturation_flagged: bool,
}

/// The record of `header`, one that lumos stamped as an image of its own, whose samples are stored
/// as `stored`; `None`, logged, when another program wrote the HDU since.
///
/// A program that saves the file again keeps the cards it does not know and restates the scaling:
/// Siril writes `BSCALE = 1` beside samples it left as they were. So the record holds only while the
/// HDU keeps both checksums, which lumos always writes and such a program drops unless told
/// otherwise, and is scaled as the record says. The scales compare exactly, as a header states the
/// shortest text that reads back as the same number.
pub(crate) fn read(
    header: &Header,
    stored: &FitsMetadata<'_>,
) -> Result<Option<DomainRecord>, FitsLoadError> {
    let scale = match (read_origin(header)?, header.get_real(RECORDED_SCALE)?) {
        (Some(origin), Some(scale)) if scale.is_finite() && scale > 0.0 => {
            Some(Some(RecordedScale { scale, origin }))
        }
        (None, None) => Some(None),
        _ => None,
    };
    let written = scale.filter(|scale| {
        stored.bitpix == Bitpix::F32
            && stored.scaling.bzero == 0.0
            && stored.scaling.bscale == scale.map_or(1.0, |recorded| recorded.scale)
    });
    let summed = header.contains(keywords::CHECKSUM)? && header.contains(keywords::DATASUM)?;
    let Some(scale) = written.filter(|_| summed) else {
        tracing::warn!(
            bscale = stored.scaling.bscale,
            bzero = stored.scaling.bzero,
            "another program wrote this image since lumos did; what lumos recorded of its samples \
             is not read"
        );
        return Ok(None);
    };
    Ok(Some(DomainRecord {
        scale,
        pedestal: read_pedestal(header)?,
        quantization_sigma: read_quantization_sigma(header)?,
        saturation_flagged: header.get_logical(SATURATION_FLAGGED)?.unwrap_or(false),
    }))
}

fn read_origin(header: &Header) -> Result<Option<ScaleOrigin>, FitsLoadError> {
    match header.get_text(SCALE_ORIGIN)?.map(str::trim) {
        None => Ok(None),
        Some(DECLARED) => Ok(Some(ScaleOrigin::Declared)),
        Some(ASSUMED) => Ok(Some(ScaleOrigin::Assumed)),
        Some(value) => Err(FitsRefusal::ScaleOrigin {
            value: value.to_owned(),
        }
        .into()),
    }
}

fn read_pedestal(header: &Header) -> Result<Option<Pedestal>, FitsLoadError> {
    match header.get_text(PEDESTAL)?.map(str::trim) {
        None => Ok(None),
        Some(REMOVED) => Ok(Some(Pedestal::Removed)),
        Some(KEPT) => match header.get_real(PEDESTAL_LEVEL)? {
            Some(level) if level.is_finite() => Ok(Some(Pedestal::Kept(level))),
            _ => Err(FitsRefusal::PedestalLevel.into()),
        },
        Some(value) => Err(FitsRefusal::Pedestal {
            value: value.to_owned(),
        }
        .into()),
    }
}

fn read_quantization_sigma(header: &Header) -> Result<Option<f32>, FitsLoadError> {
    header
        .get_real(QUANTIZATION_SIGMA)?
        .map(|value| {
            let value = value as f32;
            if value.is_finite() && value >= 0.0 {
                Ok(value)
            } else {
                Err(FitsRefusal::KeywordOutOfRange {
                    keyword: QUANTIZATION_SIGMA.to_string(),
                }
                .into())
            }
        })
        .transpose()
}
