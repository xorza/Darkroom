use std::io::{Read, Seek};
use std::ops::Range;

use arrayvec::ArrayVec;
use common::USize2;
use fits_well::header::Header;
use fits_well::image::{
    Bitpix as FitsBitpix, Metadata as FitsMetadata, Region, SampleType, Scaling,
};
use fits_well::io::StreamSource;
use fits_well::{FitsError, ImageReader};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::image::flags::quality_flags::SATURATION_FRACTION;
use crate::image::frame_desc::MAX_SIDE;
use crate::image::metadata::sample_domain::ScaleOrigin;
use crate::io::fits::CHUNK_BYTES;
use crate::io::fits::error::{FitsAllocation, FitsLoadError, FitsRefusal};
use crate::io::fits::fits_load_config::{FitsCubeInterpretation, FitsDataMax};
use crate::io::fits::metadata;
use crate::io::fits::metadata::domain_keywords::{DomainRecord, RecordedScale};
use crate::io::sample_scale::{FloatHeader, FloatScale, MaximumRule, SampleScale};

/// How a load reads one HDU's samples: what lumos recorded of them, what a three-plane image is, how a
/// floating-point image is scaled, and what its `DATAMAX` states.
#[derive(Debug, Clone, Copy)]
pub(super) struct HduRule<'a> {
    /// What lumos recorded of the samples, for an image it wrote and no program rewrote since: it
    /// decides over `float_scale` and `data_max`.
    pub(super) record: Option<&'a DomainRecord>,
    pub(super) cube: FitsCubeInterpretation,
    pub(super) float_scale: FloatScale,
    pub(super) data_max: FitsDataMax,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct FitsHduDesc<'a> {
    header: &'a Header,
    image: FitsMetadata<'a>,
    source_bytes: u64,
}

/// What fits-well's reader of `image` holds viewing `regions` in turn and finishing the
/// checksum: its bound, saturated at `u64::MAX`, which the plan then refuses as an overflow.
pub(super) fn reader_bytes<R: Read + Seek>(
    image: &ImageReader<'_, StreamSource<R>>,
    regions: &[ArrayVec<Range<usize>, 3>],
) -> Result<u64, FitsError> {
    let views = image.view_bytes(regions.iter().map(|ranges| Region::from(ranges.as_slice())))?;
    Ok(views
        .kept
        .saturating_add(views.handle)
        .saturating_add(image.finish_bytes()))
}

impl<'a> FitsHduDesc<'a> {
    pub(super) const fn of_image<R: Read + Seek>(
        image: &ImageReader<'a, StreamSource<R>>,
        source_bytes: u64,
    ) -> Self {
        Self {
            header: image.header(),
            image: image.metadata(),
            source_bytes,
        }
    }

    /// How the image decodes under `rule`: its shape, scale, saturation level, the rows a chunk
    /// reads and the memory each step holds, refused when a size overflows. A chunk is of one
    /// plane, and a tiled image's of whole rows of tiles so each decodes once; `reader` gives what
    /// fits-well's reader holds reading the chunks.
    pub(super) fn plan(
        self,
        rule: HduRule<'_>,
        tiles: Option<&[usize]>,
        reader: impl FnOnce(&[ArrayVec<Range<usize>, 3>]) -> Result<u64, FitsError>,
    ) -> Result<FitsDecodePlan, FitsLoadError> {
        let desc = desc_from_shape(self.image.shape, rule.cube)?;
        let stored_bitpix = self.image.bitpix;
        let scaling = self.image.scaling;
        let sample_type = SampleType::from_scaling(stored_bitpix, scaling);
        let sample_scale = self.sample_scale(rule)?;
        let saturation = self.saturation(rule.data_max);
        let decoded_bytes = checked_bytes(
            desc.sample_count(),
            size_of::<f32>(),
            FitsAllocation::DecodedOutput,
        )?;
        let planes_per_chunk = chunk_planes(self.image.shape, tiles);
        let row_samples = desc
            .width()
            .checked_mul(planes_per_chunk)
            .ok_or_else(|| overflow(FitsAllocation::OutputRow))?;
        let row_f32_bytes = row_samples
            .checked_mul(size_of::<f32>())
            .ok_or_else(|| overflow(FitsAllocation::OutputRow))?;
        let rows_per_chunk = chunk_rows(
            CHUNK_BYTES / row_f32_bytes.max(1),
            desc.height(),
            tiles.map(|tiles| tiles[1]),
        );
        let chunk_samples = row_samples
            .checked_mul(rows_per_chunk)
            .ok_or_else(|| overflow(FitsAllocation::DecodeChunk))?;
        // The words a chunk's samples land in, which the conversion writes straight into the
        // planes and which are still held while the flag plane is built.
        let words_bytes = checked_bytes(
            chunk_samples,
            stored_bitpix.elem_size(),
            FitsAllocation::NativeDecodeChunk,
        )?
        .next_multiple_of(size_of::<u64>() as u64);
        // A byte per pixel, which the decode builds beside the planes once it meets a null or a
        // saturation level to flag against. Only the samples say whether it does.
        let flag_plane_bytes = checked_bytes(desc.pixel_count(), 1, FitsAllocation::FlagPlane)?;
        let regions: Vec<_> =
            chunk_regions(self.image.shape, planes_per_chunk, rows_per_chunk).collect();
        let peak_bytes = reader(&regions)?
            .checked_add(decoded_bytes)
            .and_then(|bytes| bytes.checked_add(words_bytes))
            .and_then(|bytes| bytes.checked_add(flag_plane_bytes))
            .ok_or_else(|| overflow(FitsAllocation::PeakMemory))?;

        Ok(FitsDecodePlan {
            shape: self.image.shape.to_vec(),
            desc,
            sample_type,
            scaling,
            sample_scale,
            saturation,
            source_bytes: self.source_bytes,
            decoded_bytes,
            flag_plane_bytes,
            peak_bytes,
            planes_per_chunk,
            rows_per_chunk,
        })
    }

    /// The level, in the file's sample units, at or above which the decode flags a sample
    /// saturated: `SATURATE` as SExtractor's `SATUR_KEY` reads it; else, where `data_max` reads
    /// `DATAMAX` as a saturation level, [`SATURATION_FRACTION`] of it, the margin a sensor leaves
    /// below its stated ceiling. `None` when the header states neither, and then a consumer flags
    /// against the normalized full scale. Each is metadata, skipped with the reason logged when
    /// given in a form it cannot have.
    fn saturation(&self, data_max: FitsDataMax) -> Option<f64> {
        metadata::read_saturate(self.header).or_else(|| match data_max {
            FitsDataMax::DataMaximum => None,
            FitsDataMax::SaturationLevel => metadata::read_data_max(self.header)
                .map(|ceiling| f64::from(SATURATION_FRACTION) * ceiling),
        })
    }

    /// The header's `DATAMAX`, for the scale of a float HDU read with [`FloatScale::Auto`]
    /// that records no scale of its own. A card of the wrong type fails the load, as every keyword
    /// that decides how the samples are read does; a non-positive one is no maximum, as "not
    /// computed" is how a header writes it.
    fn scale_data_max(&self) -> Result<Option<f64>, FitsLoadError> {
        let maximum = self.header.get_real("DATAMAX")?;
        Ok(maximum.filter(|&maximum| maximum > 0.0))
    }

    /// The magnitude of the header's `PEDESTAL`: the constant a program added to keep a calibrated
    /// sky above zero, which it asks a reader to take off. PixInsight writes it positive and MaxIm
    /// DL negative, and both mean the same
    /// ([PixInsight forum](https://pixinsight.com/forum/index.php?threads/fits-pedestal-values-in-files-calibrated-using-maxim-dl.6820/)).
    /// It decides the samples, so one that is no finite number fails the load.
    fn stated_pedestal(&self) -> Result<f64, FitsLoadError> {
        let level = self.header.get_real("PEDESTAL")?.unwrap_or(0.0).abs();
        if !level.is_finite() {
            return Err(FitsLoadError::from(FitsRefusal::KeywordOutOfRange {
                keyword: "PEDESTAL".to_owned(),
            }));
        }
        Ok(level)
    }

    /// What one full-scale span of the stored integer type measures, in physical units.
    ///
    /// An integer FITS is divided by `|BSCALE| × (2^bits − 1)` from its own `BITPIX` and `BSCALE`,
    /// which maps the unsigned convention (`BITPIX = 16`, `BZERO = 2¹⁵`) onto `[0, 1]` and a signed
    /// frame onto `[-0.5, 0.5]`. Only the scale is applied, never an offset or a clamp: an offset
    /// would move a signed frame's zero, and a clamp would cut the sub-pedestal noise tail that
    /// calibration depends on (see [`crate::io::raw`]'s unclamped normalization).
    ///
    /// A floating-point `BITPIX` declares no full scale, so [`FloatScale::resolve`] decides, from
    /// the caller's word or the header's `DATAMAX`, and never from the pixels, which departs from
    /// Siril: with `DATAMAX` absent it scans the data, and a divisor read off each frame's own
    /// extrema differs frame to frame, which `combine` rejects. The largest sample then has to be
    /// one of that scale ([`SampleScale::settle`]).
    fn sample_scale(&self, rule: HduRule<'_>) -> Result<SampleScale, FitsLoadError> {
        // A lumos-written file stores its samples already normalized, with the scale they were
        // normalized by; that record beats every guess below.
        if let Some(record) = rule.record {
            let scale = record.scale.unwrap_or(RecordedScale {
                scale: 1.0,
                origin: ScaleOrigin::Assumed,
            });
            return Ok(SampleScale {
                divisor: scale.scale,
                scale: scale.scale,
                origin: scale.origin,
                pedestal: 0.0,
                level_unit: 1.0,
                maximum: MaximumRule::Any,
            });
        }
        let (stored, scaling) = (self.image.bitpix, &self.image.scaling);
        let steps = match stored {
            FitsBitpix::U8 => f64::from(u8::MAX),
            FitsBitpix::I16 => f64::from(u16::MAX),
            FitsBitpix::I32 => f64::from(u32::MAX),
            FitsBitpix::I64 => u64::MAX as f64,
            FitsBitpix::F32 | FitsBitpix::F64 => {
                let data_max = match rule.float_scale {
                    FloatScale::Auto => self.scale_data_max()?,
                    FloatScale::Normalized { .. } | FloatScale::FullScale(_) => None,
                };
                let header = FloatHeader {
                    data_max,
                    pedestal: self.stated_pedestal()?,
                };
                return Ok(rule.float_scale.resolve(header)?);
            }
        };
        // File-derived metadata: a corrupt or hand-edited header can carry any BSCALE, and a zero
        // or non-finite one leaves no span to normalize into. Reject rather than emit infinities.
        let bscale = scaling.bscale;
        if !bscale.is_finite() || bscale == 0.0 {
            return Err(FitsLoadError::from(FitsRefusal::UnusableBscale { bscale }));
        }
        let divisor = bscale.abs() * steps;
        if !divisor.is_finite() || divisor <= 0.0 {
            return Err(FitsLoadError::from(FitsRefusal::BscaleOverflow {
                bscale,
                bitpix: stored,
            }));
        }
        Ok(SampleScale::in_source_units(
            divisor,
            self.stated_pedestal()?,
        ))
    }
}

#[derive(Debug)]
pub(super) struct FitsDecodePlan {
    pub(super) shape: Vec<usize>,
    pub(super) desc: PlanarDesc,
    pub(super) sample_type: SampleType,
    pub(super) scaling: Scaling,
    /// How the stored samples reach the pipeline's `[0, 1]` domain. See
    /// [`FitsHduDesc::sample_scale`].
    pub(super) sample_scale: SampleScale,
    /// The level the header states a sample saturated at, in the file's sample units — see
    /// [`FitsHduDesc::saturation`].
    pub(super) saturation: Option<f64>,
    pub(super) source_bytes: u64,
    pub(super) decoded_bytes: u64,
    flag_plane_bytes: u64,
    pub(super) peak_bytes: u64,
    pub(super) planes_per_chunk: usize,
    pub(super) rows_per_chunk: usize,
}

impl FitsDecodePlan {
    /// What the decode holds beside the frame it makes: a chunk's words and what the reader holds
    /// while it reads the image, plus the largest of `extensions`' reads. The sum, not the larger,
    /// as what the reader keeps of the image while it reads an extension is not tracked. It covers
    /// what the reader holds for a plain extension, which [`ExtensionChunks::read_bytes`] leaves
    /// out.
    ///
    /// [`ExtensionChunks::read_bytes`]: crate::io::fits::decode::extension_chunks::ExtensionChunks::read_bytes
    pub(super) fn beside_frame_bytes(&self, extensions: &[u64]) -> u64 {
        let image = self.peak_bytes - self.decoded_bytes - self.flag_plane_bytes;
        image.saturating_add(extensions.iter().copied().max().unwrap_or(0))
    }
}

/// The rows a chunk reads: `rows` of an image `height` rows high, or, for one whose tiles are
/// `tile_rows` high, the whole rows of tiles they hold, one at least, so a chunk boundary never
/// cuts a tile and each tile decodes once.
fn chunk_rows(rows: usize, height: usize, tile_rows: Option<usize>) -> usize {
    let rows = match tile_rows {
        Some(tile_rows) => (rows / tile_rows).max(1) * tile_rows,
        None => rows.max(1),
    };
    rows.min(height)
}

/// The planes a chunk reads of an image of `shape`: those a tile of `tiles` spans, so it decodes
/// once for them, and one of an image stored plain.
pub(super) fn chunk_planes(shape: &[usize], tiles: Option<&[usize]>) -> usize {
    let depth = tiles.map_or(1, plane_count);
    depth.min(plane_count(shape))
}

/// The planes of an image of `shape`: its third axis, or one.
pub(super) fn plane_count(shape: &[usize]) -> usize {
    shape.get(2).copied().unwrap_or(1)
}

/// The regions of an image of `shape` that a read views in turn, in the order they are stored, so a
/// read that sums a checksum reads no byte twice: `planes_per_chunk` planes at a time, and of those
/// `rows_per_chunk` rows. A section is plane-major, so each plane's samples are one run of it.
pub(super) fn chunk_regions(
    shape: &[usize],
    planes_per_chunk: usize,
    rows_per_chunk: usize,
) -> impl Iterator<Item = ArrayVec<Range<usize>, 3>> + '_ {
    let height = shape[1];
    let planes = plane_count(shape);
    (0..planes)
        .step_by(planes_per_chunk)
        .flat_map(move |plane| {
            (0..height).step_by(rows_per_chunk).map(move |start| {
                [
                    0..shape[0],
                    start..(start + rows_per_chunk).min(height),
                    plane..(plane + planes_per_chunk).min(planes),
                ]
                .into_iter()
                .take(shape.len())
                .collect()
            })
        })
}

/// The planes a region of [`chunk_regions`] reads, the one of an image of two axes.
pub(super) fn region_planes(ranges: &[Range<usize>]) -> Range<usize> {
    ranges.get(2).cloned().unwrap_or(0..1)
}

pub(super) fn overflow(allocation: FitsAllocation) -> FitsLoadError {
    FitsLoadError::from(FitsRefusal::SizeOverflow { allocation })
}

fn checked_bytes(
    elements: usize,
    element_bytes: usize,
    allocation: FitsAllocation,
) -> Result<u64, FitsLoadError> {
    elements
        .checked_mul(element_bytes)
        .and_then(|bytes| u64::try_from(bytes).ok())
        .ok_or_else(|| overflow(allocation))
}

pub(super) fn desc_from_shape(
    shape: &[usize],
    cube: FitsCubeInterpretation,
) -> Result<PlanarDesc, FitsLoadError> {
    if shape.contains(&0) {
        return Err(FitsLoadError::from(FitsRefusal::ZeroAxis {
            shape: shape.to_vec(),
        }));
    }
    let (width, height, channels) = match shape {
        [width, height] | [width, height, 1] => (*width, *height, ChannelLayout::Mono),
        [width, height, 3] if cube == FitsCubeInterpretation::Rgb => {
            (*width, *height, ChannelLayout::Rgb)
        }
        [_, _, 3] => {
            return Err(FitsLoadError::from(FitsRefusal::CubeNeedsRgb));
        }
        [_, _, channels] => {
            return Err(FitsLoadError::from(FitsRefusal::PlaneCount {
                planes: *channels,
            }));
        }
        _ => {
            return Err(FitsLoadError::from(FitsRefusal::AxisCount {
                axes: shape.len(),
            }));
        }
    };
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(FitsLoadError::from(FitsRefusal::SideTooLong {
            size: USize2::new(width, height),
        }));
    }
    Ok(PlanarDesc::new((width, height), channels))
}

#[cfg(test)]
pub(super) mod test_internals {
    use fits_well::header::Header;
    use fits_well::image::{Bitpix, Metadata as FitsMetadata, Scaling};

    use crate::io::fits::decode::plan::FitsHduDesc;

    /// An HDU whose image is `shape` unscaled samples of `bitpix`, its data unit `source_bytes` as
    /// stored.
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct HduSpec<'a> {
        pub(crate) header: &'a Header,
        pub(crate) shape: &'a [usize],
        pub(crate) bitpix: Bitpix,
        pub(crate) source_bytes: u64,
    }

    impl<'a> HduSpec<'a> {
        pub(crate) fn desc(self) -> FitsHduDesc<'a> {
            FitsHduDesc {
                header: self.header,
                image: FitsMetadata {
                    shape: self.shape,
                    bitpix: self.bitpix,
                    scaling: Scaling::IDENTITY,
                },
                source_bytes: self.source_bytes,
            }
        }
    }
}
