//! Decoding a FITS image HDU into the pipeline's linear `[0, 1]` domain.
//!
//! FITS stores physical values, so an integer HDU is divided by the span its own header declares
//! (see [`plan::FitsDecodePlan::sample_scale`]). That puts a FITS frame in the same numeric domain
//! as a RAW one, which every stage after `load` assumes. A floating-point HDU declares no span, so
//! [`FloatScale`](crate::FloatScale) decides, one rule with a floating-point TIFF.
//!
//! Everything in the file's sample units follows the samples through that division: the
//! `SATURATE` level and the ADC step read off the stored integers. A constant the file's writer
//! added and stated as `PEDESTAL` is taken off first. What a unit is worth is recorded in the
//! image's [`crate::SampleDomain`] so the physical value stays recoverable.
//!
//! The division does not make two frames mean the same thing: `BUNIT` says what they measure. It
//! is carried into [`crate::SampleDomain`] rather than checked here, since a single frame in any
//! unit is a legitimate load; combining frames of two units is not.

use imaginarium::PlanarImage;

use crate::image::cfa::cfa_image::CfaImage;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flat_gain::FlatGain;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::ColorProvenance;
use crate::io::fits::decode::phase_levels::PhaseLevels;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::metadata::stated_cfa::{CfaOrigin, SensorCfa};

mod extension_chunks;
pub(crate) mod fits_file;
mod phase_levels;
mod pixels;
mod plan;
pub(crate) mod selected_fits;
mod selection;

#[derive(Debug)]
pub(crate) struct DecodedFitsImage {
    metadata: ImageMetadata,
    pixels: PlanarImage,
    /// Where the HDU declared no measurement, or `None` when it declared none anywhere. Absent
    /// whenever [`NullPolicy::Reject`](crate::NullPolicy::Reject) is in force, which fails the load
    /// instead of reaching here.
    flags: Option<PixelFlags>,
    /// The gain the file's `LUMGAIN` extension stores, when it has one.
    flat_gain: Option<FrameGain>,
}

impl DecodedFitsImage {
    pub(crate) fn into_linear(self) -> Result<LinearImage, FitsLoadError> {
        check_gain_channels(
            self.flat_gain.as_deref(),
            self.pixels.desc().channel_count(),
        )?;
        let mut image = LinearImage::new(self.pixels, self.flags, self.metadata);
        image.set_flat_gain(self.flat_gain);
        Ok(image)
    }

    /// The sensor frame of `cfa`'s pattern, refused where that is a guess the pixels contradict.
    pub(crate) fn into_cfa(self, cfa: SensorCfa) -> Result<CfaImage, FitsLoadError> {
        if cfa.origin == CfaOrigin::Inferred {
            self.refuse_mosaic()?;
        }
        let SensorCfa { cfa_type, origin } = cfa;
        check_gain_channels(self.flat_gain.as_deref(), cfa_type.color_count())?;
        let Self {
            mut metadata,
            pixels,
            flags,
            flat_gain,
        } = self;
        if let Some(provenance) = metadata.derived.provenance_mut() {
            provenance.color = ColorProvenance::SensorCfa;
        }
        let mut image = CfaImage::from_plane(pixels.into_mono(), cfa_type, metadata);
        image.set_flags(flags);
        image.set_flat_gain(flat_gain);
        if origin == CfaOrigin::Inferred {
            image.metadata.derived.mark_pattern_inferred();
        }
        Ok(image)
    }

    /// Refuse this one plane, taken as mono as its file names no pattern, where its pixels show a
    /// mosaic.
    pub(super) fn refuse_mosaic(&self) -> Result<(), FitsLoadError> {
        let Some(levels) = PhaseLevels::measure(self.pixels.channel(0), self.flags.as_ref())
            .filter(PhaseLevels::shows_mosaic)
        else {
            return Ok(());
        };
        let unit = self
            .metadata
            .derived
            .domain()
            .map_or(1.0, |domain| domain.scale);
        Err(FitsRefusal::LooksMosaic {
            medians: levels.medians.map(|median| f64::from(median) * unit),
            sigma: f64::from(levels.sigma) * unit,
        }
        .into())
    }
}

/// Refuse a stored flat gain whose grids are not one per color of the mosaic, or per channel of
/// the image: `channels` of them.
fn check_gain_channels(flat_gain: Option<&FlatGain>, channels: usize) -> Result<(), FitsLoadError> {
    match flat_gain {
        Some(gain) if gain.channels() != channels => Err(FitsRefusal::GainChannels {
            grids: gain.channels(),
            channels,
        }
        .into()),
        _ => Ok(()),
    }
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
