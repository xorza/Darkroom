//! The raster formats: decoding a file's bytes into an [`InterleavedImage`] and encoding one back.

pub(crate) mod jpeg_quality;
mod orient;
pub(crate) mod raster_format;

use std::io::{BufRead, Seek, Write};

use bytemuck::Pod;
use image as image_lib;
use image_lib::codecs::jpeg::JpegEncoder;
use image_lib::codecs::png::PngDecoder;
use image_lib::metadata::Orientation;
use image_lib::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder};
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::encoder::colortype::{
    ColorType, Gray8, Gray16, Gray32Float, RGB8, RGB16, RGB32Float, RGBA8, RGBA16, RGBA32Float,
};
use tiff::encoder::{TiffEncoder, TiffKind, TiffValue};
use tiff::tags::{ExtraSamples, Tag};
use zune_jpeg::JpegDecoder;
use zune_jpeg::errors::DecodeErrors;
use zune_jpeg::zune_core::bytestream::{ZByteIoError, ZCursor};
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use common::USize2;

use crate::codec::jpeg_quality::JpegQuality;
use crate::codec::orient::oriented;
use crate::codec::raster_format::RasterFormat;
use crate::color::color_format::{ChannelCount, ColorFormat, SampleType};
use crate::color::sample::Sample;
use crate::error::{CodecError, TiffSampleType};
use crate::interleaved::interleaved_desc::InterleavedDesc;
use crate::interleaved::interleaved_image::InterleavedImage;

pub(crate) trait WriteSeek: Write + Seek {}

impl<T: Write + Seek> WriteSeek for T {}

pub(crate) trait BufReadSeek: BufRead + Seek {}

impl<T: BufRead + Seek> BufReadSeek for T {}

/// The image `input` holds in `format`, refused before allocating its samples when its
/// header states more than `max_bytes` of them: straight alpha, and turned the way the file says
/// it is seen.
pub(crate) fn decode(
    input: &mut dyn BufReadSeek,
    format: RasterFormat,
    max_bytes: u64,
) -> Result<InterleavedImage, CodecError> {
    match format {
        RasterFormat::Png => load_png(input, max_bytes),
        RasterFormat::Jpeg => load_jpeg(input, max_bytes),
        RasterFormat::Tiff => load_tiff(input, max_bytes),
    }
}

const fn check_stated(stated: u64, max_bytes: u64) -> Result<(), CodecError> {
    if stated > max_bytes {
        return Err(CodecError::Oversized { stated, max_bytes });
    }
    Ok(())
}

pub(crate) fn encode(
    image: &InterleavedImage,
    format: RasterFormat,
    quality: JpegQuality,
    out: &mut dyn WriteSeek,
) -> Result<(), CodecError> {
    match format {
        RasterFormat::Png => save_png(image, out),
        RasterFormat::Jpeg => save_jpeg(image, quality, out),
        RasterFormat::Tiff => save_tiff(image, out),
    }
}

/// Refused: `image`'s own JPEG decoder, over the same `zune-jpeg`, which fills the rows a cut file
/// lacks with gray and offers no way to tell.
fn load_jpeg(input: &mut dyn BufReadSeek, max_bytes: u64) -> Result<InterleavedImage, CodecError> {
    const END_MARKER: [u8; 2] = [0xFF, 0xD9];
    let mut file = Vec::new();
    input
        .read_to_end(&mut file)
        .map_err(|error| DecodeErrors::IoErrors(ZByteIoError::StdIoError(error)))?;
    let lenient = DecoderOptions::default().set_strict_mode(false);
    match jpeg_image(&file, lenient, max_bytes) {
        Err(CodecError::Jpeg(error)) if error.is_recoverable_eof() => {
            // A file may lack its end marker alone and still hold the whole picture. With the marker
            // in place the strict decoder refuses a scan cut short.
            file.extend(END_MARKER);
            jpeg_image(&file, lenient.set_strict_mode(true), max_bytes)
                .map_err(|_| CodecError::Jpeg(error))
        }
        read => read,
    }
}

fn jpeg_image(
    file: &[u8],
    options: DecoderOptions,
    max_bytes: u64,
) -> Result<InterleavedImage, CodecError> {
    // The longest side a JPEG states, past the decoder's own default.
    let longest = usize::from(u16::MAX);
    let options = options.set_max_width(longest).set_max_height(longest);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(file), options);
    // The end of the file inside the picture is an error then, and not a gray rest.
    decoder.set_incremental_mode(true);
    decoder.decode_headers()?;
    let (format, stored) = match decoder.input_colorspace() {
        Some(ColorSpace::Luma) => (ColorFormat::MONO_U8, ColorSpace::Luma),
        _ => (ColorFormat::RGB_U8, ColorSpace::RGB),
    };
    decoder.set_options(options.jpeg_set_out_colorspace(stored));
    let (width, height) = decoder.dimensions().expect("the headers are read");
    let desc = InterleavedDesc::checked(USize2::new(width, height), format)?;
    check_stated(desc.byte_len() as u64, max_bytes)?;
    let mut samples = vec![0; desc.byte_len()];
    decoder.decode_into(&mut samples)?;
    let orientation = decoder
        .exif()
        .and_then(|exif| Orientation::from_exif_chunk(exif))
        .unwrap_or(Orientation::NoTransforms);
    Ok(oriented(
        InterleavedImage::from_samples(desc, samples),
        orientation,
    ))
}

fn load_png(input: &mut dyn BufReadSeek, max_bytes: u64) -> Result<InterleavedImage, CodecError> {
    // The caller's cap replaces the codec's 512 MiB default, which would refuse a large image.
    let mut decoder = PngDecoder::with_limits(input, image_lib::Limits::no_limits())?;
    check_stated(decoder.total_bytes(), max_bytes)?;
    let orientation = decoder.orientation()?;
    let image = png_image(DynamicImage::from_decoder(decoder)?)?;
    Ok(oriented(image, orientation))
}

fn png_image(img: DynamicImage) -> Result<InterleavedImage, CodecError> {
    let size = USize2::new(img.width() as usize, img.height() as usize);
    let desc = |format| InterleavedDesc::checked(size, format);
    // Each decoded buffer is handed over whole. Mono with alpha has no format here and
    // widens to RGBA.
    match img {
        DynamicImage::ImageLuma8(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::MONO_U8)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageLuma16(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::MONO_U16)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageRgb8(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGB_U8)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageRgb16(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGB_U16)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageRgb32F(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGB_F32)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageRgba8(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGBA_U8)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageRgba16(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGBA_U16)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageRgba32F(buffer) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGBA_F32)?,
            buffer.into_raw(),
        )),
        DynamicImage::ImageLumaA8(_) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGBA_U8)?,
            img.into_rgba8().into_raw(),
        )),
        DynamicImage::ImageLumaA16(_) => Ok(InterleavedImage::from_samples(
            desc(ColorFormat::RGBA_U16)?,
            img.into_rgba16().into_raw(),
        )),
        img => Err(CodecError::ImageColor(img.color())),
    }
}

fn load_tiff(input: &mut dyn BufReadSeek, max_bytes: u64) -> Result<InterleavedImage, CodecError> {
    let mut decoder = Decoder::new(input)?.with_limits(Limits::unlimited());

    let (channel_count, bits) = match decoder.colortype()? {
        tiff::ColorType::Gray(bits) => (ChannelCount::Mono, bits),
        tiff::ColorType::RGB(bits) => (ChannelCount::Rgb, bits),
        tiff::ColorType::RGBA(bits) => (ChannelCount::Rgba, bits),
        color => return Err(CodecError::TiffColor(color)),
    };
    // A sample of another width is packed, or scaled to no full scale of its type.
    if !matches!(bits, 8 | 16 | 32) {
        return Err(CodecError::TiffBitDepth(bits));
    }
    let (width, height) = decoder.dimensions()?;
    let size = USize2::new(width as usize, height as usize);
    let desc = |sample_type| {
        InterleavedDesc::checked(size, ColorFormat::new(channel_count, sample_type))
            .map_err(CodecError::from)
    };
    // Every sample type this reads is as wide as its bit depth states, so the header alone sets
    // what the decode allocates.
    let pixel_byte_len = channel_count.count() as u64 * u64::from(bits / 8);
    check_stated(
        (size.pixel_count() as u64).saturating_mul(pixel_byte_len),
        max_bytes,
    )?;
    let alpha = match decoder.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)? {
        Some(extra)
            if channel_count == ChannelCount::Rgba
                && extra.first() == Some(&ExtraSamples::AssociatedAlpha.to_u16()) =>
        {
            FileAlpha::Premultiplied
        }
        _ => FileAlpha::Straight,
    };
    let orientation = decoder
        .find_tag_unsigned::<u16>(Tag::Orientation)?
        .and_then(|value| u8::try_from(value).ok())
        .and_then(Orientation::from_exif)
        .unwrap_or(Orientation::NoTransforms);

    // The decoder reads only the first plane of a planar file, which `tiff_image`'s count check
    // refuses, and leaves out a pixel's samples past its color type.
    let image = match decoder.read_image()? {
        DecodingResult::U8(samples) => tiff_image(desc(SampleType::U8)?, samples, alpha),
        DecodingResult::U16(samples) => tiff_image(desc(SampleType::U16)?, samples, alpha),
        DecodingResult::F32(samples) => tiff_image(desc(SampleType::F32)?, samples, alpha),
        DecodingResult::U32(_) => Err(CodecError::TiffSamples(TiffSampleType::U32)),
        DecodingResult::U64(_) => Err(CodecError::TiffSamples(TiffSampleType::U64)),
        DecodingResult::I8(_) => Err(CodecError::TiffSamples(TiffSampleType::I8)),
        DecodingResult::I16(_) => Err(CodecError::TiffSamples(TiffSampleType::I16)),
        DecodingResult::I32(_) => Err(CodecError::TiffSamples(TiffSampleType::I32)),
        DecodingResult::I64(_) => Err(CodecError::TiffSamples(TiffSampleType::I64)),
        DecodingResult::F16(_) => Err(CodecError::TiffSamples(TiffSampleType::F16)),
        DecodingResult::F64(_) => Err(CodecError::TiffSamples(TiffSampleType::F64)),
    }?;
    Ok(oriented(image, orientation))
}

/// How a file's color stands beside its alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileAlpha {
    /// As every format of the crate holds it, or no alpha at all.
    Straight,
    /// The color already multiplied by the alpha, TIFF's associated alpha.
    Premultiplied,
}

fn tiff_image<T: Sample>(
    desc: InterleavedDesc,
    mut samples: Vec<T>,
    alpha: FileAlpha,
) -> Result<InterleavedImage, CodecError> {
    let expected = desc.sample_count();
    if samples.len() != expected {
        return Err(CodecError::TiffLayout {
            desc,
            decoded: samples.len(),
        });
    }
    if alpha == FileAlpha::Premultiplied {
        straighten(samples.as_chunks_mut().0);
    }
    Ok(InterleavedImage::from_samples(desc, samples))
}

/// Divides each pixel's color by its alpha. A fully transparent pixel has no color to give back and
/// takes black.
fn straighten<T: Sample>(pixels: &mut [[T; 4]]) {
    for [color @ .., alpha] in pixels {
        for value in color {
            *value = if *alpha == T::default() {
                T::default()
            } else {
                value.over_alpha(*alpha)
            };
        }
    }
}

fn encoder_size(image: &InterleavedImage) -> Result<[u32; 2], CodecError> {
    let desc = image.desc();
    let fit = |extent: usize| u32::try_from(extent).map_err(|_| CodecError::TooLarge { desc });
    Ok([fit(desc.size().width)?, fit(desc.size().height)?])
}

fn save_jpeg(
    image: &InterleavedImage,
    quality: JpegQuality,
    out: &mut dyn WriteSeek,
) -> Result<(), CodecError> {
    let format = image.desc().color_format();
    let color_type = match format {
        ColorFormat::MONO_U8 => ExtendedColorType::L8,
        ColorFormat::RGB_U8 => ExtendedColorType::Rgb8,
        _ => {
            return Err(CodecError::Unstorable {
                format: RasterFormat::Jpeg,
                color_format: format,
            });
        }
    };
    let [width, height] = encoder_size(image)?;
    JpegEncoder::new_with_quality(out, quality.get()).write_image(
        image.bytes(),
        width,
        height,
        color_type,
    )?;
    Ok(())
}

fn save_png(image: &InterleavedImage, mut out: &mut dyn WriteSeek) -> Result<(), CodecError> {
    let format = image.desc().color_format();
    let color_type = match (format.channel_count, format.sample_type) {
        (ChannelCount::Mono, SampleType::U8) => image_lib::ColorType::L8,
        (ChannelCount::Rgb, SampleType::U8) => image_lib::ColorType::Rgb8,
        (ChannelCount::Rgba, SampleType::U8) => image_lib::ColorType::Rgba8,
        (ChannelCount::Mono, SampleType::U16) => image_lib::ColorType::L16,
        (ChannelCount::Rgb, SampleType::U16) => image_lib::ColorType::Rgb16,
        (ChannelCount::Rgba, SampleType::U16) => image_lib::ColorType::Rgba16,
        (_, SampleType::F32) => {
            return Err(CodecError::Unstorable {
                format: RasterFormat::Png,
                color_format: format,
            });
        }
    };
    let [width, height] = encoder_size(image)?;
    image_lib::write_buffer_with_format(
        &mut out,
        image.bytes(),
        width,
        height,
        color_type,
        image_lib::ImageFormat::Png,
    )?;
    Ok(())
}

fn save_tiff(image: &InterleavedImage, out: &mut dyn WriteSeek) -> Result<(), CodecError> {
    let format = image.desc().color_format();
    match (format.channel_count, format.sample_type) {
        (ChannelCount::Mono, SampleType::U8) => write_tiff::<Gray8>(image, out),
        (ChannelCount::Mono, SampleType::U16) => write_tiff::<Gray16>(image, out),
        (ChannelCount::Mono, SampleType::F32) => write_tiff::<Gray32Float>(image, out),
        (ChannelCount::Rgb, SampleType::U8) => write_tiff::<RGB8>(image, out),
        (ChannelCount::Rgb, SampleType::U16) => write_tiff::<RGB16>(image, out),
        (ChannelCount::Rgb, SampleType::F32) => write_tiff::<RGB32Float>(image, out),
        (ChannelCount::Rgba, SampleType::U8) => write_tiff::<RGBA8>(image, out),
        (ChannelCount::Rgba, SampleType::U16) => write_tiff::<RGBA16>(image, out),
        (ChannelCount::Rgba, SampleType::F32) => write_tiff::<RGBA32Float>(image, out),
    }
}

/// Whether samples of `byte_len` bytes are past what a classic TIFF holds, whose offsets are 32-bit;
/// 1 MiB is left for its header, directory and strip tables. A BigTIFF is written for those alone,
/// as fewer programs read it.
const fn needs_big_tiff(byte_len: usize) -> bool {
    byte_len as u64 > u32::MAX as u64 - (1 << 20)
}

/// Writes `image` as the TIFF color type `C`, whose sample type the caller matched to the
/// image's format, so the cast of its aligned storage cannot fail.
fn write_tiff<C>(image: &InterleavedImage, out: &mut dyn WriteSeek) -> Result<(), CodecError>
where
    C: ColorType,
    C::Inner: Pod,
    [C::Inner]: TiffValue,
{
    if needs_big_tiff(image.desc().byte_len()) {
        write_strips::<C, _, _>(TiffEncoder::new_big(out)?, image)
    } else {
        write_strips::<C, _, _>(TiffEncoder::new(out)?, image)
    }
}

fn write_strips<C, W, K>(
    mut tiff: TiffEncoder<W, K>,
    image: &InterleavedImage,
) -> Result<(), CodecError>
where
    C: ColorType,
    C::Inner: Pod,
    [C::Inner]: TiffValue,
    W: Write + Seek,
    K: TiffKind,
{
    let samples: &[C::Inner] = bytemuck::cast_slice(image.bytes());
    let [width, height] = encoder_size(image)?;
    let mut file = tiff.new_image::<C>(width, height)?;
    if image.desc().color_format().has_alpha() {
        // TIFF 6.0 asks for what a sample past the color is. The encoder writes the tag for samples
        // it is told to add to its color type alone.
        file.encoder()
            .write_tag(Tag::ExtraSamples, &[ExtraSamples::UnassociatedAlpha][..])?;
    }
    file.write_data(samples)?;
    Ok(())
}

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
