//! [`SelectedFits`]: one image HDU of an open FITS file, selected and planned for a decode.

use std::io::{Read, Seek};

use arrayvec::ArrayVec;
use common::Buffer2;
use fits_well::FitsError;
use fits_well::error::ExpectedHdu;
use fits_well::image::View as FitsView;
use fits_well::io::StreamReader;

use crate::error::Cancelled;
use crate::frame::frame_info::{DecoderBytes, FrameInfo};
use crate::image::cfa::cfa_type::CfaType;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::image::metadata::fits_checksum_provenance::FitsChecksumProvenance;
use crate::image::metadata::fits_transfer_provenance::FitsHduProvenance;
use crate::io::fits::CHUNK_BYTES;
use crate::io::fits::cfa::{self, CFA_FITS_FORMAT};
use crate::io::fits::decode::extension_chunks::ExtensionChunks;
use crate::io::fits::decode::pixels::HduDecode;
use crate::io::fits::decode::plan::{self, FitsDecodePlan, FitsHduDesc, HduRule};
use crate::io::fits::decode::{DecodedFitsImage, selection};
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::fits_load_config::{
    FitsChecksumPolicy, FitsCubeInterpretation, UndeclaredCfa,
};
use crate::io::fits::flags_extension;
use crate::io::fits::gain_extension::{self, LocatedGain};
use crate::io::fits::linear::LINEAR_FITS_FORMAT;
use crate::io::fits::lumos_extension::{DescribedImage, WeightUnits};
use crate::io::fits::metadata::domain_keywords::{self, DomainRecord};
use crate::io::fits::metadata::stated_cfa::{CfaOrigin, SensorCfa};
use crate::io::fits::tile_parallel;
use crate::io::load_ctx::LoadCtx;

/// One image HDU of an open FITS file: the HDU, its decode plan, the mosaic its header declares
/// and the extensions beside it, each resolved once. Every decode starts here, a file's and a
/// calibration bundle's master alike, so each refuses the same things in the same order: an HDU the
/// options do not select, a Lumos CFA image of another version, a header that names a pattern lumos
/// does not read, then a size that overflows.
#[derive(Debug)]
pub(crate) struct SelectedFits {
    pub(super) selected: FitsHduProvenance,
    pub(super) plan: FitsDecodePlan,
    /// The sensor pattern of a single-plane image; a cube's mosaic keywords describe the frame
    /// before someone else's demosaic, so they say nothing about its planes.
    cfa: Option<SensorCfa>,
    /// What lumos recorded of the samples, for an image it wrote and no program rewrote since, nor
    /// compressed, as lumos writes plain images alone; its checksum is then required to be valid.
    /// Without it the flags and the gain beside the image are not read either: they describe
    /// samples another program wrote.
    record: Option<DomainRecord>,
    flags_hdu: Option<usize>,
    gain: Option<LocatedGain>,
    pub(super) gain_bytes: usize,
    /// What reading each extension after the image holds, in the order the decode reads them:
    /// the flags, then the gain grid.
    extension_bytes: ArrayVec<u64, 2>,
    /// The heap the reader keeps for the image from the selection to the decode: a compressed
    /// image's tile index.
    pub(super) held_bytes: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Checksum {
    /// Judged under the load's policy from the bytes the decode reads; an image as Lumos wrote it
    /// requires a valid one.
    Judged,
    /// Verified before the decode, as a calibration bundle verifies every HDU it holds.
    Verified(FitsChecksumProvenance),
}

impl SelectedFits {
    /// The image of `reader`, a file of its own, that the context's options select. A Lumos
    /// container of another format is refused first.
    pub(super) fn select<R: Read + Seek>(
        reader: &mut StreamReader<R>,
        ctx: &LoadCtx,
    ) -> Result<Self, FitsLoadError> {
        cfa::validate_container_format(reader.hdus().first().map(|hdu| &hdu.header))?;
        let selected = selection::select_image_hdu(reader.hdus(), &ctx.decode.fits.hdu)?;
        Self::of(reader, selected, ctx.decode.fits.cube, ctx)
    }

    /// The Lumos CFA image at HDU `idx` of `reader`, a calibration bundle; an HDU that is not
    /// one is refused.
    pub(crate) fn lumos_cfa<R: Read + Seek>(
        reader: &mut StreamReader<R>,
        idx: usize,
        ctx: &LoadCtx,
    ) -> Result<Self, FitsLoadError> {
        if !CFA_FITS_FORMAT.check_image(&reader.hdus()[idx].header)? {
            return Err(FitsRefusal::NotLumosCfa { hdu: idx }.into());
        }
        Self::own(reader, idx, FitsCubeInterpretation::Reject, ctx)
    }

    /// The image at the primary HDU of `reader`, whatever else the file holds: a stack product's.
    pub(crate) fn primary<R: Read + Seek>(
        reader: &mut StreamReader<R>,
        ctx: &LoadCtx,
    ) -> Result<Self, FitsLoadError> {
        Self::own(reader, 0, ctx.decode.fits.cube, ctx)
    }

    /// The Lumos image at HDU `idx` of `reader`, one of the images of a Lumos file: refused when
    /// another program wrote it since, as the rest of the file describes lumos's samples.
    fn own<R: Read + Seek>(
        reader: &mut StreamReader<R>,
        idx: usize,
        cube: FitsCubeInterpretation,
        ctx: &LoadCtx,
    ) -> Result<Self, FitsLoadError> {
        let selected = selection::selected_hdu(reader.hdus(), idx)?;
        let selected = Self::of(reader, selected, cube, ctx)?;
        if selected.record.is_none() {
            return Err(FitsRefusal::Rewritten { hdu: idx }.into());
        }
        Ok(selected)
    }

    fn of<R: Read + Seek>(
        reader: &mut StreamReader<R>,
        selected: FitsHduProvenance,
        cube: FitsCubeInterpretation,
        ctx: &LoadCtx,
    ) -> Result<Self, FitsLoadError> {
        let hdu = &reader.hdus()[selected.idx];
        let lumos_cfa = CFA_FITS_FORMAT.check_image(&hdu.header)?;
        let lumos_linear = LINEAR_FITS_FORMAT.check_image(&hdu.header)?;
        // A Lumos linear image states what its planes are: a cube of three is RGB.
        let cube = if lumos_linear {
            FitsCubeInterpretation::Rgb
        } else {
            cube
        };
        let source_bytes = hdu.padded_data_bytes();
        // The plan sizes the reads from the handle, which a compressed image's tile index opens.
        let image = reader
            .image(selected.idx)
            .map_err(|source| not_an_image(source, selected.idx))?;
        let record = if (lumos_cfa || lumos_linear) && image.tiles().is_none() {
            domain_keywords::read(image.header(), &image.metadata())?
        } else {
            None
        };
        let rule = HduRule {
            record: record.as_ref(),
            cube,
            float_scale: ctx.decode.float_scale,
            data_max: ctx.decode.fits.data_max,
        };
        let plan =
            FitsHduDesc::of_image(&image, source_bytes).plan(rule, image.tiles(), |regions| {
                plan::reader_bytes(&image, regions)
            })?;
        let held_bytes = usize::try_from(image.view_bytes(std::iter::empty())?.kept)
            .expect("a tile index read fits the address space");
        let hdu = &reader.hdus()[selected.idx];
        // A Lumos linear image that names no mosaic has none, whatever the options say of others.
        let undeclared = if lumos_linear {
            UndeclaredCfa::Mono
        } else {
            ctx.decode.fits.undeclared_cfa
        };
        let cfa = plan
            .desc
            .is_mono()
            .then(|| SensorCfa::read(&hdu.header, plan.desc.height(), undeclared))
            .transpose()?;
        let size = plan.desc.size();
        let described = DescribedImage {
            size,
            channels: plan.desc.channel_count(),
            scale: Some(plan.sample_scale.scale),
            weight_units: WeightUnits::Unitless,
        };
        let (flags_hdu, gain) = if record.is_some() {
            (
                flags_extension::locate(reader.hdus(), selected.idx, &described)?,
                gain_extension::locate(reader.hdus(), selected.idx, &described)?,
            )
        } else {
            (None, None)
        };
        let mut extension_bytes = ArrayVec::new();
        if let Some(flags_hdu) = flags_hdu {
            extension_bytes.push(extension_read_bytes(reader, flags_hdu)?);
        }
        let gain_bytes = if let Some(gain) = gain {
            let nodes = reader.hdus()[gain.hdu]
                .image_metadata()?
                .shape
                .iter()
                .product::<usize>();
            extension_bytes.push(extension_read_bytes(reader, gain.hdu)?);
            nodes * size_of::<f32>()
        } else {
            0
        };
        Ok(Self {
            selected,
            plan,
            cfa,
            record,
            flags_hdu,
            gain,
            gain_bytes,
            extension_bytes,
            held_bytes,
        })
    }

    /// The pattern the header names, `None` where it names none.
    pub(crate) fn stated_cfa_type(&self) -> Option<CfaType> {
        self.cfa
            .filter(|cfa| cfa.origin == CfaOrigin::Header)
            .map(|cfa| cfa.cfa_type)
    }

    /// The image's pattern when it is a mosaic, which loads as a `CfaImage`: a mono sensor frame
    /// has none to demosaic, so it is linear data like any other single-plane image.
    pub(super) fn mosaic(&self) -> Option<SensorCfa> {
        self.cfa.filter(|cfa| cfa.cfa_type.mosaic().is_some())
    }

    /// Whether the image is a plane taken as mono that nobody said is.
    pub(super) fn infers_mono(&self) -> bool {
        self.cfa
            .is_some_and(|cfa| cfa.origin == CfaOrigin::Inferred)
    }

    /// The pattern of a sensor frame, which a CFA load requires to be of one plane.
    pub(crate) fn require_cfa(&self) -> Result<SensorCfa, FitsLoadError> {
        self.cfa.ok_or_else(|| {
            FitsRefusal::CfaPlanes {
                planes: self.plan.desc.channel_count(),
            }
            .into()
        })
    }

    /// The sensor frame as its header states it, which a CFA load requires ([`Self::require_cfa`]).
    pub(super) fn cfa_frame_info(&self) -> Result<FrameInfo, FitsLoadError> {
        Ok(self.frame_info(Some(self.require_cfa()?.cfa_type)))
    }

    pub(super) fn linear_frame_info(&self) -> FrameInfo {
        debug_assert!(self.mosaic().is_none(), "a linear load refuses a mosaic");
        self.frame_info(None)
    }

    /// The frame as `cfa_type`: its size, what its decode holds beside it over this file's
    /// extensions — see [`FitsDecodePlan::beside_frame_bytes`] — and the gain it reads.
    fn frame_info(&self, cfa_type: Option<CfaType>) -> FrameInfo {
        FrameInfo {
            desc: self.plan.desc,
            cfa_type,
            decoder: DecoderBytes {
                source: 0,
                beside: usize::try_from(self.plan.beside_frame_bytes(&self.extension_bytes))
                    .expect("a decode the plan admitted fits the address space"),
            },
            gain_bytes: self.gain_bytes,
        }
    }

    /// Decode the selected image of `reader`, the reader it was selected from, its checksum
    /// settled as `checksum` says, then its flags and gain extensions, whose checksums are always
    /// required. The gain is the one `gains` holds of the key its extension states, read from no
    /// node, or the one it reads, shared through `gains`.
    pub(crate) fn read<R: Read + Seek>(
        self,
        reader: &mut StreamReader<R>,
        ctx: &LoadCtx,
        checksum: Checksum,
        gains: &SharedGains,
    ) -> Result<DecodedFitsImage, FitsLoadError> {
        let size = self.plan.desc.size();
        let mosaic = self.mosaic().is_some();
        let image = reader.image(self.selected.idx)?;
        let decode = HduDecode {
            hdu: self.selected,
            header: image.header(),
            plan: &self.plan,
            record: self.record.as_ref(),
            mosaic,
            ctx,
        };
        let mut decoded = match checksum {
            Checksum::Judged => {
                let policy = if self.record.is_some() {
                    FitsChecksumPolicy::RequireValid
                } else {
                    ctx.decode.fits.checksum
                };
                decode.read_stream(image, policy)?
            }
            Checksum::Verified(verified) => decode.read(image, |_| Ok(verified))?,
        };
        if let Some(flags_hdu) = self.flags_hdu {
            Cancelled::check(&ctx.cancel)?;
            let bytes = read_extension::<u8, _>(reader, flags_hdu)?
                .pop()
                .expect("a flags extension is one plane");
            decoded.flags =
                flags_extension::join(Buffer2::new(size, bytes), decoded.flags.as_ref())?;
        }
        if let Some(LocatedGain { hdu, key }) = self.gain {
            let shared = if let Some(shared) = key.and_then(|key| gains.get(key)) {
                shared
            } else {
                Cancelled::check(&ctx.cancel)?;
                let nodes = read_extension::<f32, _>(reader, hdu)?;
                gains.share(gain_extension::decode(nodes, size, key)?)
            };
            decoded.flat_gain = Some(FrameGain::Shared(shared));
        }
        Ok(decoded)
    }
}

/// A sample type an extension stores: the bytes of a flags plane or a mask, or the `f32`s of a
/// flat gain or a quality plane.
pub(crate) trait ExtensionSample: Copy {
    fn of(view: FitsView<'_>) -> &[Self];
}

impl ExtensionSample for u8 {
    fn of(view: FitsView<'_>) -> &[Self] {
        view.as_u8()
            .expect("the extension's check admitted only BITPIX = 8")
    }
}

impl ExtensionSample for f32 {
    fn of(view: FitsView<'_>) -> &[Self] {
        view.as_f32()
            .expect("the extension's check admitted only BITPIX = -32")
    }
}

/// The planes of the extension at HDU `idx` of `reader` (flags, a flat gain, a mask or a quality
/// plane), one per slice of its third axis or one for an image of two, read a chunk of rows at a
/// time in the order they are stored (see [`ExtensionChunks`]), summed as read, and refused unless
/// the checksum is valid. No whole-unit buffer is read and copied out.
pub(crate) fn read_extension<T: ExtensionSample, R: Read + Seek>(
    reader: &mut StreamReader<R>,
    idx: usize,
) -> Result<ArrayVec<Vec<T>, 3>, FitsLoadError> {
    read_extension_in_chunks(reader, idx, CHUNK_BYTES)
}

/// [`read_extension`], a chunk of rows of at most `chunk_bytes` at a time, one row at least.
fn read_extension_in_chunks<T: ExtensionSample, R: Read + Seek>(
    reader: &mut StreamReader<R>,
    idx: usize,
    chunk_bytes: usize,
) -> Result<ArrayVec<Vec<T>, 3>, FitsLoadError> {
    let mut image = reader.image(idx)?.with_checksums();
    let chunks = ExtensionChunks::of(&image, chunk_bytes);
    let mut words = Vec::new();
    let mut planes: ArrayVec<Vec<T>, 3> = (0..chunks.planes())
        .map(|_| Vec::with_capacity(chunks.plane_len()))
        .collect();
    for ranges in chunks.regions() {
        let samples =
            T::of(tile_parallel::view(&mut image, ranges.as_slice(), &mut words)?.samples());
        let read = plan::region_planes(&ranges);
        let run_len = samples.len() / read.len();
        for (plane, run) in planes[read].iter_mut().zip(samples.chunks_exact(run_len)) {
            plane.extend_from_slice(run);
        }
    }
    let report = image.finish()?;
    FitsChecksumPolicy::RequireValid.judge(report, idx)?;
    Ok(planes)
}

/// What reading the extension at HDU `idx` of `reader` holds beside the frame (see
/// [`ExtensionChunks::read_bytes`]).
fn extension_read_bytes<R: Read + Seek>(
    reader: &mut StreamReader<R>,
    idx: usize,
) -> Result<u64, FitsLoadError> {
    Ok(ExtensionChunks::of(&reader.image(idx)?, CHUNK_BYTES).read_bytes())
}

/// `source`, the error of opening HDU `idx`'s image, as a refusal when the HDU holds no image.
fn not_an_image(source: FitsError, idx: usize) -> FitsLoadError {
    match source {
        FitsError::HduKindMismatch {
            expected: ExpectedHdu::Image,
            ..
        } => FitsLoadError::from(FitsRefusal::NotAnImage { hdu: idx }),
        source => FitsLoadError::from(source),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use fits_well::compress::{Compression, CompressionConfig, Quantization};
    use fits_well::image::{Image, Scaling};
    use fits_well::io::{BLOCK_SIZE, ChecksumReport, ChecksumStatus};
    use fits_well::{FitsReader, FitsWriter};

    use crate::internals::fits::fits_refusal;
    use crate::io::fits::decode::selected_fits::{extension_read_bytes, read_extension_in_chunks};
    use crate::io::fits::error::FitsRefusal;

    /// An extension is read a chunk of rows at a time straight into a plane per slice, and its
    /// checksum is summed across every chunk. A 3 × 5 × 3 cube of `f32`, 12 B a row, read 24 B at a
    /// time: two rows, two rows, one of each slice in turn, which come back as written; the cube
    /// compressed in one tile of every slice, 36 B a row of the three, read 72 B at a time, each
    /// chunk split into the slices; a 3 × 5 byte plane read a row at a time is one plane. A flipped
    /// bit in the last slice is refused, as every extension requires a valid checksum.
    #[test]
    fn an_extension_reads_in_chunks_into_a_plane_per_slice() {
        let samples: Vec<f32> = (0..45).map(|idx| idx as f32).collect();
        let bytes: Vec<u8> = (0..15).collect();
        let mut writer = FitsWriter::new(Vec::new()).with_checksums();
        writer
            .write_image(
                Image::new([3, 5, 3], samples.clone(), Scaling::IDENTITY)
                    .unwrap()
                    .view(),
                None,
            )
            .unwrap();
        writer
            .write_image(
                Image::new([3, 5], bytes.clone(), Scaling::IDENTITY)
                    .unwrap()
                    .view(),
                None,
            )
            .unwrap();
        #[expect(
            clippy::disallowed_methods,
            reason = "the test's own write, outside every loop"
        )]
        writer
            .write_compressed_image(
                Image::new([3, 5, 3], samples.clone(), Scaling::IDENTITY)
                    .unwrap()
                    .view(),
                &CompressionConfig::new(Compression::GZIP)
                    .with_tiles([3, 5, 3])
                    .with_quantization(Quantization::NONE),
                None,
            )
            .unwrap();
        let mut file = writer.into_inner();

        let mut reader = FitsReader::open(Cursor::new(file.as_slice())).unwrap();
        let planes = read_extension_in_chunks::<f32, _>(&mut reader, 0, 24).unwrap();
        assert_eq!(planes.len(), 3);
        for (slice, plane) in planes.iter().enumerate() {
            assert_eq!(plane, &samples[slice * 15..(slice + 1) * 15]);
        }
        let planes = read_extension_in_chunks::<u8, _>(&mut reader, 1, 1).unwrap();
        assert_eq!(planes.as_slice(), [bytes]);
        // The cube again, compressed as one tile of all three slices, which each chunk decodes.
        let planes = read_extension_in_chunks::<f32, _>(&mut reader, 2, 72).unwrap();
        for (slice, plane) in planes.iter().enumerate() {
            assert_eq!(plane, &samples[slice * 15..(slice + 1) * 15]);
        }
        // What a read in `CHUNK_BYTES` chunks holds, a chunk of every row: the chunk's words
        // rounded to 8 B, and the planes. The cube: a slice's 60 B as 64, and 180 B of planes; the
        // byte plane: 15 B as 16, and 15 B; the cube of one tile: its 180 B as 184, and the planes.
        for (idx, held) in [(0, 64 + 180), (1, 16 + 15), (2, 184 + 180)] {
            assert_eq!(
                extension_read_bytes(&mut reader, idx).unwrap(),
                held,
                "{idx}"
            );
        }

        // The last sample of the cube, 44.0, ends the first data block's 180 bytes.
        file[BLOCK_SIZE + 179] ^= 0x01;
        let mut reader = FitsReader::open(Cursor::new(file.as_slice())).unwrap();
        assert_eq!(
            fits_refusal(read_extension_in_chunks::<f32, _>(&mut reader, 0, 24).unwrap_err()),
            FitsRefusal::ChecksumRequired {
                hdu: 0,
                report: ChecksumReport {
                    datasum: ChecksumStatus::Invalid,
                    checksum: ChecksumStatus::Invalid,
                },
            }
        );
    }
}
