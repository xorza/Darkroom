//! The raster formats imaginarium reads (TIFF, PNG, JPEG), decoded into a linear image for science
//! or a preview, and a linear image written back as one. FITS and RAW have their own decoders.

use std::io::{BufRead, Seek};
use std::path::Path;

use arrayvec::ArrayVec;
use common::{USize2, fs, par};
use imaginarium::{
    ChannelCount, InterleavedImage, JpegQuality, PlanarDesc, PlanarImage, RasterFormat,
};
use rayon::iter::ParallelIterator;

use crate::error::Cancelled;
use crate::frame::frame_info::DecoderBytes;
use crate::image::frame_desc::MAX_SIDE;
use crate::image::linear_image::LinearImage;
use crate::image::metadata::derived_facts::{DerivedFacts, Edit};
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RasterTransfer, RowOrder,
    SourceProvenance,
};
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain};
use crate::io::error::{RasterLoadError, ScientificRefusal, WriteError};
use crate::io::load_ctx::LoadCtx;
use crate::io::null_policy::CountedPlane;
use crate::io::sample_scale::FloatHeader;

/// Samples per parallel work item in the passes below.
const CHUNK_SAMPLES: usize = 64 * 1024;

/// Decode the `format` image `source` holds, whatever its size.
pub(crate) fn read(
    source: impl BufRead + Seek,
    format: RasterFormat,
) -> Result<InterleavedImage, RasterLoadError> {
    Ok(format.decode(source, u64::MAX)?)
}

/// What a raster decode of a frame of `desc` holds beside the planes it makes: the interleaved
/// samples, which a color frame's planes are copied from and a quarter turn moves to a second
/// buffer.
pub(crate) const fn decoded_beside(desc: PlanarDesc) -> DecoderBytes {
    DecoderBytes {
        source: 0,
        beside: desc.byte_len(),
    }
}

/// What a raster decode of a `format` file records.
const fn provenance(
    format: RasterFormat,
    transfer: RasterTransfer,
    color: ColorProvenance,
) -> ImageProvenance {
    ImageProvenance {
        source: SourceProvenance::Raster { format, transfer },
        color,
        clipped: false,
        demosaic: DemosaicProvenance::None,
        row_order: Some(RowOrder::TopDown),
    }
}

/// The `format` raster `source` as a linear image: a floating-point TIFF with no alpha and sides a
/// frame may have, its samples scaled and its nulls resolved by the context's rules. Every other
/// raster is refused, integer ones because their samples are display-encoded.
pub(crate) fn linear(
    source: impl BufRead + Seek,
    format: RasterFormat,
    ctx: &LoadCtx,
) -> Result<LinearImage, RasterLoadError> {
    if format != RasterFormat::Tiff {
        return Err(RasterLoadError::Refused(
            ScientificRefusal::PreviewOnlyRaster { format },
        ));
    }
    let decoded = read(source, format)?;
    Cancelled::check(&ctx.cancel)?;
    let desc = decoded.desc();
    check_side(desc.size())?;
    if !desc.color_format().sample_type.is_float() {
        return Err(RasterLoadError::Refused(ScientificRefusal::IntegerRaster));
    }
    if desc.color_format().channel_count == ChannelCount::Rgba {
        return Err(RasterLoadError::Refused(ScientificRefusal::AlphaChannel));
    }

    let color = if desc.color_format().channel_count == ChannelCount::Mono {
        ColorProvenance::Monochrome
    } else {
        ColorProvenance::Unspecified
    };
    let mut planes = PlanarImage::try_from(decoded).expect("a float mono or RGB raster has planes");
    let domain = normalize(&mut planes, ctx)?;
    let mut image = LinearImage::from(planes);
    resolve_nulls(&mut image, ctx)?;
    image.metadata.derived = DerivedFacts::builder()
        .provenance(provenance(format, RasterTransfer::Float, color))
        .domain(domain)
        .build();
    Ok(image)
}

/// Bring the samples of a float raster to the domain the context's
/// [`FloatScale`](crate::FloatScale) gives them, by FITS's rule: a raster states neither a span nor
/// a zero point.
fn normalize(planes: &mut PlanarImage, ctx: &LoadCtx) -> Result<SampleDomain, RasterLoadError> {
    let maximum = planes
        .planes()
        .iter()
        .map(|plane| {
            par::chunks(plane.pixels(), CHUNK_SAMPLES)
                .map(largest_finite)
                .reduce(|| f32::NEG_INFINITY, f32::max)
        })
        .fold(f32::NEG_INFINITY, f32::max);
    let scale = ctx
        .decode
        .float_scale
        .resolve(FloatHeader::default())?
        .settle(f64::from(maximum))?;
    if scale.divisor != 1.0 {
        for plane in planes.planes_mut() {
            par::chunks_mut(plane.into_pixels(), CHUNK_SAMPLES).for_each(|samples| {
                for sample in samples {
                    *sample = (f64::from(*sample) / scale.divisor) as f32;
                }
            });
        }
    }
    Ok(SampleDomain {
        scale: scale.scale,
        origin: scale.origin,
        pedestal: Pedestal::Unknown,
        unit: None,
    })
}

fn largest_finite(samples: &[f32]) -> f32 {
    samples.iter().fold(f32::NEG_INFINITY, |largest, &sample| {
        largest.max(if sample.is_finite() {
            sample
        } else {
            f32::NEG_INFINITY
        })
    })
}

/// Fill the non-finite samples of `image`, decoded from a float raster, and flag their pixels
/// `NO_DATA`, by the context's policy.
fn resolve_nulls(image: &mut LinearImage, ctx: &LoadCtx) -> Result<(), RasterLoadError> {
    let size = image.desc().size();
    let flags = {
        let mut planes = image
            .planes_mut(Edit::KeepsScale)
            .map(|plane| CountedPlane::count(plane.into_pixels()))
            .collect::<ArrayVec<CountedPlane<'_>, 3>>();
        ctx.decode.nulls.resolve(&mut planes, size, None)?
    };
    image.set_flags(flags);
    Ok(())
}

/// The `format` raster `source` as a preview, in `f32` planes, with the alpha channel dropped and
/// the samples of a floating-point one scaled and its nulls resolved as [`linear`] does.
pub(crate) fn preview(
    source: impl BufRead + Seek,
    format: RasterFormat,
    ctx: &LoadCtx,
) -> Result<LinearImage, RasterLoadError> {
    let decoded = read(source, format)?;
    Cancelled::check(&ctx.cancel)?;
    check_side(decoded.desc().size())?;
    let color_format = decoded.desc().color_format();
    let alpha_dropped = color_format.has_alpha();
    let mut planes = PlanarImage::without_alpha(&decoded);
    let mut derived = DerivedFacts::builder().provenance(provenance(
        format,
        RasterTransfer::Unspecified,
        ColorProvenance::UnmanagedRaster { alpha_dropped },
    ));
    let is_float = color_format.sample_type.is_float();
    if is_float {
        derived = derived.domain(normalize(&mut planes, ctx)?);
    }
    let mut image = LinearImage::from(planes);
    if is_float {
        resolve_nulls(&mut image, ctx)?;
    }
    image.metadata = ImageMetadata {
        header: ObservationHeader::default(),
        derived: derived.build(),
    };
    Ok(image)
}

/// A raster of `size` is refused when a side is past [`MAX_SIDE`], the longest a frame has.
const fn check_side(size: USize2) -> Result<(), RasterLoadError> {
    if size.width > MAX_SIDE || size.height > MAX_SIDE {
        return Err(RasterLoadError::SideTooLong(size));
    }
    Ok(())
}

/// Write `image` to `path` as the raster format its extension names, published durably as the FITS
/// writers publish, so a reader sees the old file or the new one.
pub(crate) fn save(path: &Path, image: &LinearImage) -> Result<(), WriteError> {
    write_image(path, &image.to_interleaved_samples())
}

pub(crate) fn write_image(path: &Path, image: &InterleavedImage) -> Result<(), WriteError> {
    let format = RasterFormat::from_path(path).ok_or_else(|| WriteError::RasterExtension {
        path: path.to_path_buf(),
    })?;
    fs::publish(path, fs::PublicationMode::Durable, |file| {
        Ok::<_, WriteError>(format.encode(image, JpegQuality::default(), file)?)
    })
}

#[cfg(test)]
mod tests {
    use common::USize2;

    use crate::frame::frame_info::DecoderBytes;
    use crate::image::frame_desc::MAX_SIDE;
    use crate::io::error::RasterLoadError;
    use crate::io::raster::{check_side, decoded_beside};
    use imaginarium::{ChannelLayout, PlanarDesc};

    /// A side of `MAX_SIDE` is a frame's, one more on either side is not, and the error names it.
    #[test]
    fn a_raster_side_past_the_frame_limit_is_refused() {
        assert!(check_side(USize2::new(MAX_SIDE, MAX_SIDE)).is_ok());
        for size in [USize2::new(MAX_SIDE + 1, 1), USize2::new(1, MAX_SIDE + 1)] {
            let error = check_side(size).unwrap_err();
            assert!(
                matches!(&error, RasterLoadError::SideTooLong(refused) if *refused == size),
                "{error:?}"
            );
        }
    }

    /// A raster's decode holds its samples a second time beside the planes: 4·3·6 = 72 bytes for a
    /// 3×2 RGB frame, 4·6 = 24 for a mono one.
    #[test]
    fn a_raster_holds_its_samples_beside_the_planes() {
        let rgb = PlanarDesc::new((3, 2), ChannelLayout::Rgb);
        assert_eq!(
            decoded_beside(rgb),
            DecoderBytes {
                source: 0,
                beside: 72
            }
        );
        let mono = PlanarDesc::new((3, 2), ChannelLayout::Mono);
        assert_eq!(
            decoded_beside(mono),
            DecoderBytes {
                source: 0,
                beside: 24
            }
        );
    }
}
