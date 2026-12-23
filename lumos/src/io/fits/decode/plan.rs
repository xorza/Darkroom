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
use crate::io::fits::fits_load_config::{FitsCubeInterpretation, FitsDataMax, FitsFloatScale};
use crate::io::fits::metadata;
use crate::io::fits::metadata::domain_keywords;

/// Above this, a floating-point HDU's `DATAMAX` is read as declaring ADU samples rather than
/// normalized ones. Siril's threshold, and well clear of both the `[0, 1]` convention and the
/// slight overshoot an interpolated or stacked frame can carry past unity.
const FLOAT_ADU_DATAMAX_MIN: f64 = 10.0;

/// What such a frame is divided by: the 16-bit full scale, which is the depth essentially every
/// camera that writes ADU into a float FITS digitizes at. Siril and PixInsight both use it.
const FLOAT_ADU_DIVISOR: f64 = 65_535.0;

/// How a load reads one HDU's samples: what a three-plane image is, how a floating-point image is
/// scaled, and what its `DATAMAX` states.
#[derive(Debug, Clone, Copy)]
pub(super) struct HduRule {
    pub(super) cube: FitsCubeInterpretation,
    pub(super) float_scale: FitsFloatScale,
    pub(super) data_max: FitsDataMax,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct FitsHduDescription<'a> {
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

impl<'a> FitsHduDescription<'a> {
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
    /// reads and the memory each step holds, refused when a size overflows. A chunk spans every
    /// plane, and a tiled image reads whole rows of tiles so each decodes once; `reader` gives what
    /// fits-well's reader holds reading the chunks.
    pub(super) fn plan(
        self,
        rule: HduRule,
        tiles: Option<&[usize]>,
        reader: impl FnOnce(&[ArrayVec<Range<usize>, 3>]) -> Result<u64, FitsError>,
    ) -> Result<FitsDecodePlan, FitsLoadError> {
        let desc = desc_from_shape(self.image.shape, rule.cube)?;
        let stored_bitpix = self.image.bitpix;
        let scaling = self.image.scaling;
        let sample_type = SampleType::from_scaling(stored_bitpix, scaling);
        let sample_scale = self.sample_scale(rule.float_scale)?;
        let saturation = self.saturation(rule.data_max);
        let decoded_bytes = checked_bytes(
            desc.sample_count(),
            size_of::<f32>(),
            FitsAllocation::DecodedOutput,
        )?;
        let row_samples = desc
            .width()
            .checked_mul(desc.channel_count())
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
        let regions: Vec<_> = chunk_regions(self.image.shape, rows_per_chunk).collect();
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

    /// The header's `DATAMAX`, for the scale of a float HDU read with [`FitsFloatScale::Auto`]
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
    /// A floating-point `BITPIX` declares no full scale, so the only evidence is `DATAMAX`: above
    /// [`FLOAT_ADU_DATAMAX_MIN`] means ADU, divided by [`FLOAT_ADU_DIVISOR`] (Siril's threshold and
    /// divisor). Anything else is taken as already normalized, PixInsight's default, which keeps a
    /// Lumos-written master round-tripping.
    ///
    /// The divisor comes from the *header*, never the pixels, which departs from Siril: with
    /// `DATAMAX` absent it scans the data, and a divisor read off each frame's own extrema differs
    /// frame to frame, which `combine` rejects. The scan still refuses a frame taken as normalized
    /// whose samples reach past Siril's threshold ([`SampleScale::check_maximum`]).
    fn sample_scale(&self, float_scale: FitsFloatScale) -> Result<SampleScale, FitsLoadError> {
        let (header, stored, scaling) = (self.header, self.image.bitpix, &self.image.scaling);
        // Samples in the source's units, a `PEDESTAL` among them.
        let in_source_units = |full_scale: f64| -> Result<SampleScale, FitsLoadError> {
            Ok(SampleScale {
                divisor: full_scale,
                scale: full_scale,
                origin: ScaleOrigin::Declared,
                pedestal: self.stated_pedestal()?,
                maximum: MaximumRule::Any,
            })
        };
        let steps = match stored {
            FitsBitpix::U8 => f64::from(u8::MAX),
            FitsBitpix::I16 => f64::from(u16::MAX),
            FitsBitpix::I32 => f64::from(u32::MAX),
            FitsBitpix::I64 => u64::MAX as f64,
            FitsBitpix::F32 | FitsBitpix::F64 => {
                // A lumos-written file stores its samples already normalized, with the scale they
                // were normalized by as `BSCALE`; that record beats every guess below.
                if let Some(origin) = domain_keywords::read_origin(header)? {
                    let recorded = scaling.bscale;
                    if !recorded.is_finite() || recorded <= 0.0 || scaling.bzero != 0.0 {
                        return Err(FitsLoadError::from(FitsRefusal::RecordedScale {
                            bscale: recorded,
                            bzero: scaling.bzero,
                        }));
                    }
                    return Ok(SampleScale {
                        divisor: recorded,
                        scale: recorded,
                        origin,
                        pedestal: 0.0,
                        maximum: MaximumRule::Any,
                    });
                }
                // "Already normalized" says where the samples sit, not what a unit of them is worth
                // in the source's own terms, so without a unit the scale stays a guess. A
                // `PEDESTAL` is in 16-bit units even beside normalized samples.
                let normalized = |unit: Option<f64>| -> Result<SampleScale, FitsLoadError> {
                    Ok(SampleScale {
                        divisor: 1.0,
                        scale: unit.unwrap_or(1.0),
                        origin: match unit {
                            Some(_) => ScaleOrigin::Declared,
                            None => ScaleOrigin::Assumed,
                        },
                        pedestal: self.stated_pedestal()? / unit.unwrap_or(FLOAT_ADU_DIVISOR),
                        maximum: MaximumRule::Any,
                    })
                };
                return match float_scale {
                    FitsFloatScale::Normalized { unit } => {
                        normalized(unit.map(declared_full_scale).transpose()?)
                    }
                    FitsFloatScale::FullScale(scale) => Ok(SampleScale {
                        maximum: MaximumRule::SourceUnits,
                        ..in_source_units(declared_full_scale(scale)?)?
                    }),
                    FitsFloatScale::Auto => match self.scale_data_max()? {
                        Some(max) if max > FLOAT_ADU_DATAMAX_MIN => {
                            in_source_units(FLOAT_ADU_DIVISOR)
                        }
                        _ => Ok(SampleScale {
                            maximum: MaximumRule::Normalized,
                            ..normalized(None)?
                        }),
                    },
                };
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
        in_source_units(divisor)
    }
}

#[derive(Debug)]
pub(super) struct FitsDecodePlan {
    pub(super) shape: Vec<usize>,
    pub(super) desc: PlanarDesc,
    pub(super) sample_type: SampleType,
    pub(super) scaling: Scaling,
    /// How the stored samples reach the pipeline's `[0, 1]` domain. See
    /// [`FitsHduDescription::sample_scale`].
    pub(super) sample_scale: SampleScale,
    /// The level the header states a sample saturated at, in the file's sample units — see
    /// [`FitsHduDescription::saturation`].
    pub(super) saturation: Option<f64>,
    pub(super) source_bytes: u64,
    pub(super) decoded_bytes: u64,
    flag_plane_bytes: u64,
    pub(super) peak_bytes: u64,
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

/// The regions of an image of `shape` that a read views in turn: its chunks of `rows_per_chunk`
/// rows, each across every plane. A section is plane-major, so each plane's samples are one run
/// of it.
pub(super) fn chunk_regions(
    shape: &[usize],
    rows_per_chunk: usize,
) -> impl Iterator<Item = ArrayVec<Range<usize>, 3>> + '_ {
    let height = shape[1];
    (0..height).step_by(rows_per_chunk).map(move |start| {
        let mut ranges: ArrayVec<Range<usize>, 3> =
            [0..shape[0], start..(start + rows_per_chunk).min(height)]
                .into_iter()
                .collect();
        if let Some(&planes) = shape.get(2) {
            ranges.push(0..planes);
        }
        ranges
    })
}

/// How one HDU's stored samples reach the pipeline's `[0, 1]` domain, and what a decoded unit is
/// worth.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SampleScale {
    /// The decoder divides every physical sample by this.
    pub(super) divisor: f64,
    /// What one decoded unit is worth in the source's own units: the divisor, but for a file whose
    /// samples were divided before.
    pub(super) scale: f64,
    pub(super) origin: ScaleOrigin,
    /// What the decoder takes off every physical sample before it divides: the constant the file's
    /// writer added. 0 for a lumos-written file.
    pub(super) pedestal: f64,
    pub(super) maximum: MaximumRule,
}

/// What a frame's largest sample has to be for its [`SampleScale`] to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MaximumRule {
    /// The scale rests on a statement that needs no check.
    Any,
    /// The samples were taken as already normalized because nothing declared otherwise: a maximum
    /// past [`FLOAT_ADU_DATAMAX_MIN`] is ADU, and loading it as normalized would put the saturation
    /// level at 0.95 ADU.
    Normalized,
    /// The samples were said to be in the source's units: a maximum within
    /// [`FLOAT_ADU_DATAMAX_MIN`] of them is a normalized image's, and dividing it would leave a
    /// master that subtracts nothing.
    SourceUnits,
}

impl SampleScale {
    /// Refuse a frame whose samples reach `maximum` after the division and so are not what this
    /// scale says they are. A frame of no positive sample is no evidence.
    pub(super) fn check_maximum(&self, maximum: f32) -> Result<(), FitsRefusal> {
        let source = f64::from(maximum) * self.divisor;
        match self.maximum {
            MaximumRule::Normalized if source > FLOAT_ADU_DATAMAX_MIN => {
                Err(FitsRefusal::UndeclaredFloatScale { maximum })
            }
            MaximumRule::SourceUnits
                if self.divisor > FLOAT_ADU_DATAMAX_MIN
                    && source > 0.0
                    && source <= FLOAT_ADU_DATAMAX_MIN =>
            {
                Err(FitsRefusal::DividedTwice {
                    maximum: source,
                    scale: self.divisor,
                })
            }
            _ => Ok(()),
        }
    }

    /// `level`, in the file's sample units, as a decoded sample.
    pub(super) fn decoded(&self, level: f64) -> f32 {
        ((level - self.pedestal) / self.divisor) as f32
    }
}

/// The caller's own figure for a full scale, checked rather than trusted: a non-positive one would
/// invert or erase the samples.
fn declared_full_scale(scale: f64) -> Result<f64, FitsLoadError> {
    if scale.is_finite() && scale > 0.0 {
        Ok(scale)
    } else {
        Err(FitsLoadError::from(FitsRefusal::DeclaredFullScale {
            scale,
        }))
    }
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
    width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(channels.count()))
        .ok_or_else(|| {
            FitsLoadError::from(FitsRefusal::SampleCountOverflow {
                shape: shape.to_vec(),
            })
        })?;
    Ok(PlanarDesc::new((width, height), channels))
}

#[cfg(test)]
pub(super) mod internals {
    use fits_well::header::Header;
    use fits_well::image::{Bitpix, Metadata as FitsMetadata, Scaling};

    use crate::io::fits::decode::plan::FitsHduDescription;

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
        pub(crate) fn description(self) -> FitsHduDescription<'a> {
            FitsHduDescription {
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
