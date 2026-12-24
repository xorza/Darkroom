use std::io::Cursor;
use std::ops::Range;

use arrayvec::ArrayVec;
use common::CancelToken;
use fits_well::compress::{Compression, CompressionConfig, Quantization};
use fits_well::header::Header;
use fits_well::image::{Bitpix, Image, Scaling};
use fits_well::io::{BLOCK_SIZE, ChecksumReport, ChecksumStatus};
use fits_well::{FitsReader, FitsWriter};
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_set::CalibrationSet;
use crate::calibration::defect_map::sigma_threshold::SigmaThreshold;
use crate::calibration::error::CalibrationError;
use crate::frame::frame_info::DecoderBytes;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::image::frame_desc::MAX_SIDE;
use crate::image::metadata::fits_checksum_provenance::FitsChecksumState;
use crate::image::metadata::fits_transfer_provenance::FitsTransferProvenance;
use crate::image::metadata::sample_domain::{Pedestal, ScaleOrigin};
use crate::internals::cfa::make_cfa;
use crate::internals::fits::{
    fits_bytes, fits_refusal, fits_transfer, load_cfa, load_linear, open_fits, rewritten_fits,
};
use crate::io::decode_config::DecodeConfig;
use crate::io::decoder::Peek;
use crate::io::error::ScientificRefusal;
use crate::io::fits::cfa;
use crate::io::fits::decode::fits_file::FitsFile;
use crate::io::fits::decode::plan;
use crate::io::fits::decode::plan::HduRule;
use crate::io::fits::decode::plan::internals::HduSpec;
use crate::io::fits::decode::selected_fits::SelectedFits;
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::fits_load_config::{
    FitsChecksumPolicy, FitsCubeInterpretation, FitsDataMax, FitsFloatScale, FitsHduSelector,
    FitsLoadConfig, UndeclaredCfa,
};
use crate::io::load_ctx::LoadCtx;
use common::Rng;
use common::USize2;

fn load_ctx() -> LoadCtx {
    LoadCtx::new(DecodeConfig::default(), CancelToken::never())
}

/// A cube read as RGB. Its float samples run to 400 with no `DATAMAX`, so they are said to be
/// normalized: these tests are about plane layout, not scale.
fn rgb_load_ctx() -> LoadCtx {
    fits_ctx(|fits| {
        fits.cube = FitsCubeInterpretation::Rgb;
        fits.float_scale = FitsFloatScale::Normalized { unit: None };
    })
}

/// The default load but for `edit` of its FITS options.
fn fits_ctx(edit: impl FnOnce(&mut FitsLoadConfig)) -> LoadCtx {
    let mut decode = DecodeConfig::default();
    edit(&mut decode.fits);
    LoadCtx::new(decode, CancelToken::never())
}

/// The default load's rule for an HDU read as `cube`.
const fn rule(cube: FitsCubeInterpretation) -> HduRule<'static> {
    HduRule {
        record: None,
        cube,
        float_scale: FitsFloatScale::Auto,
        data_max: FitsDataMax::DataMaximum,
    }
}

fn image_header(bitpix: i64, shape: &[usize]) -> Header {
    let mut header = Header::new();
    header.set("SIMPLE", true).unwrap();
    header.set("BITPIX", bitpix).unwrap();
    header.set("NAXIS", shape.len() as i64).unwrap();
    for (idx, &axis) in shape.iter().enumerate() {
        header
            .set(format!("NAXIS{}", idx + 1), i64::try_from(axis).unwrap())
            .unwrap();
    }
    header
}

/// Two image extensions named `SCI`: a plane of two samples, then a cube of three such planes.
fn named_multi_image() -> Vec<u8> {
    let mut writer = FitsWriter::new(Vec::new());
    writer.write_empty_primary(None).unwrap();

    let mut first_header = Header::new();
    first_header.set("EXTNAME", "SCI").unwrap();
    first_header.set("EXTVER", 1).unwrap();
    writer
        .write_image(
            Image::new([2, 1], vec![1.0f32, 2.0], Scaling::IDENTITY)
                .unwrap()
                .view(),
            Some(&first_header),
        )
        .unwrap();

    let mut second_header = Header::new();
    second_header.set("EXTNAME", "SCI").unwrap();
    second_header.set("EXTVER", 2).unwrap();
    writer
        .write_image(
            Image::new(
                [2, 1, 3],
                vec![10.0f32, 20.0, 30.0, 40.0, 50.0, 60.0],
                Scaling::IDENTITY,
            )
            .unwrap()
            .view(),
            Some(&second_header),
        )
        .unwrap();
    writer.into_inner()
}

#[test]
fn shape_validation_rejects_zero_overflow_and_unsupported_cubes_without_panicking() {
    for shape in [&[0, 2][..], &[2, 0], &[2, 2, 0]] {
        let reason =
            fits_refusal(plan::desc_from_shape(shape, FitsCubeInterpretation::Reject).unwrap_err());
        assert_eq!(
            reason,
            FitsRefusal::ZeroAxis {
                shape: shape.to_vec()
            }
        );
    }

    // A side past the limit is refused before any count is formed from it; at the limit it is
    // accepted.
    let side = MAX_SIDE;
    for shape in [[side + 1, 2], [2, side + 1], [usize::MAX, 2]] {
        let reason = fits_refusal(
            plan::desc_from_shape(&shape, FitsCubeInterpretation::Reject).unwrap_err(),
        );
        assert_eq!(
            reason,
            FitsRefusal::SideTooLong {
                size: USize2::new(shape[0], shape[1])
            },
            "{shape:?}"
        );
    }
    assert_eq!(
        FitsRefusal::SideTooLong {
            size: USize2::new(side + 1, 2)
        }
        .to_string(),
        "FITS image 1073741825x2 has a side past 1073741824 px"
    );
    assert_eq!(
        plan::desc_from_shape(&[side, 1], FitsCubeInterpretation::Reject)
            .unwrap()
            .size(),
        (side, 1).into()
    );

    let huge_shape = [1_000_000_000, 1_000_000_000, 4];
    let huge_cube = image_header(-32, &huge_shape);
    let reason = fits_refusal(
        HduSpec {
            header: &huge_cube,
            shape: &huge_shape,
            bitpix: Bitpix::F32,
            source_bytes: 0,
        }
        .description()
        .plan(rule(FitsCubeInterpretation::Reject), None, |_| Ok(0))
        .unwrap_err(),
    );
    assert_eq!(reason, FitsRefusal::PlaneCount { planes: 4 });
    assert_eq!(reason.to_string(), "unsupported channel count (NAXIS3): 4");
}

#[test]
fn preflight_sizes_the_source_the_output_and_the_peak() {
    let rgb_shape = [100, 100, 3];
    let rgb = image_header(-64, &rgb_shape);
    let plan = HduSpec {
        header: &rgb,
        shape: &rgb_shape,
        bitpix: Bitpix::F64,
        source_bytes: 241_920,
    }
    .description()
    .plan(rule(FitsCubeInterpretation::Rgb), None, |regions| {
        // A row of the three planes is 1 200 B of f32, so the 4 MiB chunk holds every row:
        // one chunk of all 100 rows, across all three planes.
        assert_eq!(regions, [ArrayVec::from([0..100, 0..100, 0..3])]);
        Ok(1_700)
    })
    .unwrap();
    assert_eq!(plan.source_bytes, 241_920);
    assert_eq!(plan.decoded_bytes, 120_000);
    assert_eq!(plan.rows_per_chunk, 100);
    // The 1 700 B the reader holds, the 120 000 decoded bytes, the chunk's words — 30 000 samples
    // of 8 bytes, 240 000 — and the flag plane, a byte for each of the 10 000 pixels.
    assert_eq!(plan.peak_bytes, 1_700 + 120_000 + 240_000 + 10_000);
    // Beside the frame: the words and the reader, 241 700 B, and the largest extension read
    // after the image.
    for (extensions, beside) in [
        (&[][..], 241_700),
        (&[10_000][..], 251_700),
        (&[300_000, 400_000][..], 641_700),
        (&[400_000, 300_000][..], 641_700),
    ] {
        assert_eq!(
            plan.beside_frame_bytes(extensions),
            beside,
            "{extensions:?}"
        );
    }

    // An integer image that states neither a null nor a saturation level may still show its converter
    // clipped, so it plans its flag plane too: 40 000 decoded bytes of f32, a chunk of the 100 rows
    // at 2 bytes a sample, 20 000, and 10 000 flags.
    let mono_shape = [100, 100];
    let mono = HduSpec {
        header: &image_header(16, &mono_shape),
        shape: &mono_shape,
        bitpix: Bitpix::I16,
        source_bytes: 20_160,
    }
    .description()
    .plan(rule(FitsCubeInterpretation::Reject), None, |_| Ok(0))
    .unwrap();
    assert_eq!(mono.peak_bytes, 70_000);
}

/// A compressed image's chunks are whole rows of its tiles: chunks of 256 rows of 4096 samples of
/// `f32` fill `CHUNK_BYTES`, so tiles a row high read 256 rows a chunk, tiles 100 rows high two of
/// their rows, 200, and one tile of every row the whole 300, which decodes once. Beside the
/// 4 915 200 decoded bytes and the 1 228 800 of its flag plane, the peak holds a chunk's words, 2
/// bytes a sample, and what fits-well says its reader holds viewing those chunks in turn and
/// finishing the checksum.
#[test]
fn a_compressed_image_reads_whole_tile_rows_and_plans_what_its_reader_holds() {
    let (width, height) = (4096, 300);
    let samples: Vec<i16> = (0..width * height).map(|i| (i % 251) as i16).collect();
    let image = Image::new([width, height], samples, Scaling::IDENTITY).unwrap();
    for (tile_rows, rows_per_chunk) in [(1, 256), (100, 200), (300, 300)] {
        let mut writer = FitsWriter::new(Vec::new());
        writer.write_empty_primary(None).unwrap();
        #[expect(
            clippy::disallowed_methods,
            reason = "the test's own write, outside every loop"
        )]
        writer
            .write_compressed_image(
                image.view(),
                &CompressionConfig::new(Compression::Rice).with_tiles([width, tile_rows]),
                None,
            )
            .unwrap();
        let bytes = writer.into_inner();

        let ctx = load_ctx();
        let mut reader = FitsReader::open(Cursor::new(bytes.as_slice())).unwrap();
        let plan = SelectedFits::select(&mut reader, &ctx).unwrap().plan;
        assert_eq!(plan.rows_per_chunk, rows_per_chunk, "{tile_rows}");

        let mut fits = FitsReader::open(Cursor::new(bytes.as_slice())).unwrap();
        let regions: Vec<[Range<usize>; 2]> = (0..height)
            .step_by(rows_per_chunk)
            .map(|start| [0..width, start..(start + rows_per_chunk).min(height)])
            .collect();
        let image = fits.image(1).unwrap();
        let held = image
            .view_bytes(regions.iter().map(|ranges| ranges.as_slice().into()))
            .unwrap();
        let words = (width * rows_per_chunk * 2) as u64;
        assert_eq!(
            plan.peak_bytes,
            4_915_200 + 1_228_800 + words + held.kept + held.handle + image.finish_bytes(),
            "{tile_rows}"
        );
    }
}

#[test]
fn truncated_data_is_an_error() {
    let image = Image::new([2, 2], vec![1.0f32, 2.0, 3.0, 4.0], Scaling::IDENTITY).unwrap();
    let mut bytes = fits_bytes(image.view(), None);
    bytes.truncate(BLOCK_SIZE);

    assert!(matches!(
        load_linear(&bytes, &load_ctx()).unwrap_err(),
        FitsLoadError::Fits(_)
    ));
}

#[test]
fn zero_axis_file_returns_error_and_rgb_planes_load_without_repacking() {
    let zero = fits_bytes(
        Image::new([0, 2], Vec::<f32>::new(), Scaling::IDENTITY)
            .unwrap()
            .view(),
        None,
    );
    let zero_axis = FitsRefusal::ZeroAxis { shape: vec![0, 2] };
    let reason = fits_refusal(load_linear(&zero, &load_ctx()).unwrap_err());
    assert_eq!(reason, zero_axis);
    let reason = fits_refusal(
        open_fits(&zero, &load_ctx())
            .and_then(FitsFile::linear_peek)
            .unwrap_err(),
    );
    assert_eq!(reason, zero_axis, "the peek refuses what the load refuses");

    let planar = vec![
        1.0f32, 2.0, 3.0, 4.0, 10.0, 20.0, 30.0, 40.0, 100.0, 200.0, 300.0, 400.0,
    ];
    let rgb = fits_bytes(
        Image::new([2, 2, 3], planar, Scaling::IDENTITY)
            .unwrap()
            .view(),
        None,
    );
    let loaded = load_linear(&rgb, &rgb_load_ctx()).unwrap();
    assert_eq!(loaded.desc(), PlanarDesc::new((2, 2), ChannelLayout::Rgb));
    // The decode reads the two rows of the three planes at once: 12 samples of 4 bytes, swapped
    // into 48 B of words, beside the frame, the reader's section shape, 8 B for each of the
    // three axes, and the staging the checksum finish reads a stream's unit through, its
    // one padded block.
    let peek = open_fits(&rgb, &rgb_load_ctx())
        .and_then(FitsFile::linear_peek)
        .unwrap()
        .info;
    assert_eq!(
        peek.desc,
        loaded.desc(),
        "the header gives what the decode makes"
    );
    assert_eq!(
        peek.decoder,
        DecoderBytes {
            source: 0,
            beside: 48 + 24 + BLOCK_SIZE
        }
    );

    let mut mosaic = Cursor::new(Vec::new());
    cfa::write(
        &make_cfa(
            USize2::new(2, 2),
            vec![0.25; 4],
            CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb)),
        ),
        &mut mosaic,
    )
    .unwrap();
    assert!(matches!(
        open_fits(mosaic.get_ref(), &load_ctx()).and_then(FitsFile::linear_peek),
        Err(FitsLoadError::Scientific(ScientificRefusal::MosaicFits))
    ));
    assert_eq!(loaded.channel(0).pixels(), &[1.0, 2.0, 3.0, 4.0]);
    assert_eq!(loaded.channel(1).pixels(), &[10.0, 20.0, 30.0, 40.0]);
    assert_eq!(loaded.channel(2).pixels(), &[100.0, 200.0, 300.0, 400.0]);
}

/// A compressed cube loads plane by plane from tiles of one plane, and from tiles that span all
/// three, which a chunk reads across every plane so each tile decodes once. The peek keeps the
/// reader and the tile index fits-well's reader read for it, which the load reads on from.
#[test]
fn compressed_rgb_loads_from_tiles_of_a_plane_or_of_every_plane() {
    let planar = vec![
        1.0f32, 2.0, 3.0, 4.0, 10.0, 20.0, 30.0, 40.0, 100.0, 200.0, 300.0, 400.0,
    ];
    let image = Image::new([2, 2, 3], planar, Scaling::IDENTITY).unwrap();
    for tiles in [[2, 2, 1], [2, 2, 3], [2, 1, 3]] {
        let mut writer = FitsWriter::new(Vec::new());
        #[expect(
            clippy::disallowed_methods,
            reason = "the test's own write, outside every loop"
        )]
        writer
            .write_compressed_image(
                image.view(),
                &CompressionConfig::new(Compression::GZIP)
                    .with_tiles(tiles)
                    .with_quantization(Quantization::NONE),
                None,
            )
            .unwrap();
        let bytes = writer.into_inner();

        let Peek { info, read: file } = open_fits(&bytes, &rgb_load_ctx())
            .and_then(FitsFile::linear_peek)
            .unwrap();
        let index = FitsReader::open(Cursor::new(bytes.as_slice()))
            .unwrap()
            .image(1)
            .unwrap()
            .view_bytes(std::iter::empty())
            .unwrap()
            .kept;
        assert!(
            index > 0,
            "{tiles:?}: a compressed image keeps its tile index"
        );
        assert_eq!(file.held_bytes() as u64, index, "{tiles:?}");
        let from_peek = file
            .linear(&rgb_load_ctx(), &SharedGains::default())
            .unwrap();
        for loaded in [from_peek, load_linear(&bytes, &rgb_load_ctx()).unwrap()] {
            assert_eq!(loaded.desc(), info.desc, "{tiles:?}");
            assert_eq!(loaded.desc(), PlanarDesc::new((2, 2), ChannelLayout::Rgb));
            assert_eq!(loaded.channel(0).pixels(), &[1.0, 2.0, 3.0, 4.0]);
            assert_eq!(loaded.channel(1).pixels(), &[10.0, 20.0, 30.0, 40.0]);
            assert_eq!(loaded.channel(2).pixels(), &[100.0, 200.0, 300.0, 400.0]);
        }
    }
}

#[test]
fn hdu_selection_and_cube_interpretation_are_explicit_and_recorded() {
    let multi = named_multi_image();

    let reason = fits_refusal(load_linear(&multi, &load_ctx()).unwrap_err());
    assert_eq!(reason, FitsRefusal::SeveralImageHdus { images: 2 });

    let ambiguous_name = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                hdu: FitsHduSelector::Name {
                    extname: "sci".to_string(),
                    extver: None,
                },
                ..Default::default()
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let reason = fits_refusal(load_linear(&multi, &ambiguous_name).unwrap_err());
    assert_eq!(
        reason,
        FitsRefusal::SeveralMatchingHdus {
            extname: "sci".to_owned(),
            extver: None,
            matches: 2
        }
    );
    assert_eq!(
        reason.to_string(),
        "2 HDUs match EXTNAME=\"sci\"; specify EXTVER"
    );

    let first = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                hdu: FitsHduSelector::Idx(1),
                ..Default::default()
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let first = load_linear(&multi, &first).unwrap();
    assert_eq!(first.channel(0).pixels(), &[1.0, 2.0]);
    let FitsTransferProvenance { hdu, checksum, .. } = fits_transfer(&first);
    assert_eq!(hdu.idx, 1);
    assert_eq!(hdu.extname.as_deref(), Some("SCI"));
    assert_eq!(hdu.extver, Some(1));
    assert_eq!(checksum.datasum, FitsChecksumState::Absent);
    assert_eq!(checksum.checksum, FitsChecksumState::Absent);

    let rejected_cube = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                hdu: FitsHduSelector::Name {
                    extname: "SCI".to_string(),
                    extver: Some(2),
                },
                ..Default::default()
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let reason = fits_refusal(load_linear(&multi, &rejected_cube).unwrap_err());
    assert_eq!(reason, FitsRefusal::CubeNeedsRgb);

    let rgb = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                hdu: FitsHduSelector::Name {
                    extname: "SCI".to_string(),
                    extver: Some(2),
                },
                cube: FitsCubeInterpretation::Rgb,
                checksum: FitsChecksumPolicy::VerifyIfPresent,
                // Samples of 10 to 40 with no DATAMAX: said to be normalized, or `Auto` refuses them.
                float_scale: FitsFloatScale::Normalized { unit: None },
                data_max: FitsDataMax::DataMaximum,
                undeclared_cfa: UndeclaredCfa::Infer,
                pedestal: Pedestal::Unknown,
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let rgb = load_linear(&multi, &rgb).unwrap();
    assert_eq!(rgb.channel(0).pixels(), &[10.0, 20.0]);
    assert_eq!(rgb.channel(1).pixels(), &[30.0, 40.0]);
    assert_eq!(rgb.channel(2).pixels(), &[50.0, 60.0]);
}

#[test]
fn checksum_policies_accept_absence_ignore_corruption_or_require_exact_validity() {
    let image = Image::new([2, 1], vec![1.0f32, 2.0], Scaling::IDENTITY).unwrap();
    let absent = fits_bytes(image.view(), None);

    let verified_absent = load_linear(&absent, &load_ctx()).unwrap();
    let FitsTransferProvenance { checksum, .. } = fits_transfer(&verified_absent);
    assert_eq!(checksum.datasum, FitsChecksumState::Absent);
    assert_eq!(checksum.checksum, FitsChecksumState::Absent);

    let require = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                checksum: FitsChecksumPolicy::RequireValid,
                ..Default::default()
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let reason = fits_refusal(load_linear(&absent, &require).unwrap_err());
    assert_eq!(
        reason,
        FitsRefusal::ChecksumRequired {
            hdu: 0,
            report: ChecksumReport {
                datasum: ChecksumStatus::Absent,
                checksum: ChecksumStatus::Absent
            }
        }
    );

    let mut writer = FitsWriter::new(Vec::new()).with_checksums();
    writer.write_image(image.view(), None).unwrap();
    let mut corrupt = writer.into_inner();
    let valid = load_linear(&corrupt, &require).unwrap();
    let FitsTransferProvenance { checksum, .. } = fits_transfer(&valid);
    assert_eq!(checksum.datasum, FitsChecksumState::Valid);
    assert_eq!(checksum.checksum, FitsChecksumState::Valid);

    corrupt[BLOCK_SIZE] ^= 0x80;
    let reason = fits_refusal(load_linear(&corrupt, &load_ctx()).unwrap_err());
    assert_eq!(
        reason,
        FitsRefusal::InvalidChecksum {
            hdu: 0,
            report: ChecksumReport {
                datasum: ChecksumStatus::Invalid,
                checksum: ChecksumStatus::Invalid
            }
        }
    );

    let ignore = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                checksum: FitsChecksumPolicy::Ignore,
                ..Default::default()
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let ignored = load_linear(&corrupt, &ignore).unwrap();
    let FitsTransferProvenance { checksum, .. } = fits_transfer(&ignored);
    assert_eq!(checksum.datasum, FitsChecksumState::NotChecked);
    assert_eq!(checksum.checksum, FitsChecksumState::NotChecked);
}

#[test]
fn cancellation_prevents_fits_selection() {
    let bytes = fits_bytes(
        Image::new([2, 1], vec![1.0f32, 2.0], Scaling::IDENTITY)
            .unwrap()
            .view(),
        None,
    );
    let cancel = CancelToken::new();
    cancel.cancel();
    let ctx = LoadCtx::new(DecodeConfig::default(), cancel);
    assert!(matches!(
        load_linear(&bytes, &ctx),
        Err(FitsLoadError::Cancelled)
    ));
}

/// A saturation level follows the samples into the normalized domain and flags them, leaving the
/// samples as they decode: an integer frame divides both by its span, 65535 for `BITPIX = 16`.
///
/// `SATURATE` is the level itself: 3800 flags 3800 and 4000, not 3799. `DATAMAX` is the array's
/// maximum by default and flags nothing, even where it equals the frame's brightest sample, as
/// INDI writes it. Read as a saturation level, it flags at 0.95 of itself: 4000 flags 3800 and
/// 4000 but not 3799, 100 flags 300 and not 41, 65535 flags nothing; `SATURATE` still wins there.
/// A level of 0, a "not computed" placeholder, is no level: a float frame is taken as normalized,
/// and nothing is flagged.
#[test]
fn a_stated_saturation_level_flags_the_samples_and_datamax_does_not() {
    use FitsDataMax::{DataMaximum, SaturationLevel};

    struct Row<'a> {
        image: &'a Image,
        keywords: &'a [(&'a str, f64)],
        data_max: FitsDataMax,
        pixels: Vec<f32>,
        saturated: Option<[bool; 4]>,
    }
    let u16s = Image::from_u16(vec![4, 1], &[100, 3799, 3800, 4000]).unwrap();
    let i16s = Image::new(vec![4, 1], vec![-7i16, 0, 41, 300], Scaling::IDENTITY).unwrap();
    let f32s = Image::new(vec![2, 1], vec![0.25f32, 0.75], Scaling::IDENTITY).unwrap();
    let span = 65_535.0;
    let divided = |samples: &[f32]| -> Vec<f32> {
        samples.iter().map(|sample| sample / span as f32).collect()
    };
    let u16_pixels = divided(&[100.0, 3799.0, 3800.0, 4000.0]);
    let i16_pixels = divided(&[-7.0, 0.0, 41.0, 300.0]);
    let rows = [
        Row {
            image: &u16s,
            keywords: &[("DATAMAX", 4000.0)],
            data_max: DataMaximum,
            pixels: u16_pixels.clone(),
            saturated: None,
        },
        Row {
            image: &u16s,
            keywords: &[("SATURATE", 3800.0)],
            data_max: DataMaximum,
            pixels: u16_pixels.clone(),
            saturated: Some([false, false, true, true]),
        },
        Row {
            image: &u16s,
            keywords: &[("DATAMAX", 4000.0)],
            data_max: SaturationLevel,
            pixels: u16_pixels.clone(),
            saturated: Some([false, false, true, true]),
        },
        Row {
            image: &u16s,
            keywords: &[("DATAMAX", 4000.0), ("SATURATE", 4000.0)],
            data_max: SaturationLevel,
            pixels: u16_pixels.clone(),
            saturated: Some([false, false, false, true]),
        },
        Row {
            image: &u16s,
            keywords: &[],
            data_max: SaturationLevel,
            pixels: u16_pixels,
            saturated: None,
        },
        Row {
            image: &i16s,
            keywords: &[("DATAMAX", 100.0)],
            data_max: SaturationLevel,
            pixels: i16_pixels.clone(),
            saturated: Some([false, false, false, true]),
        },
        Row {
            image: &i16s,
            keywords: &[("DATAMAX", span)],
            data_max: SaturationLevel,
            pixels: i16_pixels,
            saturated: Some([false; 4]),
        },
        Row {
            image: &f32s,
            keywords: &[("DATAMAX", 0.0), ("SATURATE", 0.0)],
            data_max: SaturationLevel,
            pixels: vec![0.25, 0.75],
            saturated: None,
        },
    ];
    for (idx, row) in rows.iter().enumerate() {
        let mut header = Header::new();
        for &(keyword, value) in row.keywords {
            header.set(keyword, value).unwrap();
        }
        let ctx = LoadCtx::new(
            DecodeConfig {
                fits: FitsLoadConfig {
                    data_max: row.data_max,
                    ..FitsLoadConfig::default()
                },
                ..DecodeConfig::default()
            },
            CancelToken::never(),
        );
        let loaded = load_linear(&fits_bytes(row.image.view(), Some(&header)), &ctx).unwrap();
        assert_eq!(loaded.channel(0).pixels(), row.pixels, "row {idx}");
        assert_eq!(
            loaded.metadata.derived.saturation_flagged(),
            row.saturated.is_some(),
            "row {idx}"
        );
        let saturated: Vec<bool> = (0..row.pixels.len())
            .map(|pixel| {
                loaded
                    .flags()
                    .is_some_and(|flags| flags.at(pixel).intersects(QualityFlags::SATURATED))
            })
            .collect();
        let expected = row.saturated.unwrap_or_default();
        assert_eq!(saturated, expected[..row.pixels.len()], "row {idx}");
    }
}

/// `Auto` picks the one HDU that holds pixels: a header-only image extension (`NAXIS = 0`) beside
/// it is no second candidate.
#[test]
fn a_header_only_image_extension_is_no_second_image() {
    let mut writer = FitsWriter::new(Vec::new());
    let image = Image::new([2, 1], vec![0.25f32, 0.75], Scaling::IDENTITY).unwrap();
    writer.write_image(image.view(), None).unwrap();
    let mut empty = Header::new();
    empty.set("XTENSION", "IMAGE").unwrap();
    empty.set("BITPIX", -32).unwrap();
    empty.set("NAXIS", 0).unwrap();
    empty.set("PCOUNT", 0).unwrap();
    empty.set("GCOUNT", 1).unwrap();
    writer.write_raw_hdu(&empty, &[]).unwrap();

    let loaded = load_linear(&writer.into_inner(), &load_ctx()).unwrap();
    assert_eq!(loaded.channel(0).pixels(), &[0.25, 0.75]);
    assert_eq!(fits_transfer(&loaded).hdu.idx, 0);
}

/// 128 × 128 16-bit samples at `level(x, y)` with a noise of `sigma`, and no pattern named.
#[expect(
    clippy::cast_sign_loss,
    reason = "every level lies many sigma above zero"
)]
fn noisy_u16(level: impl Fn(usize, usize) -> f32, sigma: f32) -> Vec<u8> {
    let mut rng = Rng::seeded(5);
    let samples: Vec<u16> = (0..128 * 128)
        .map(|idx| {
            (level(idx % 128, idx / 128) + sigma * rng.standard_normal() as f32).round() as u16
        })
        .collect();
    let image = Image::from_u16(vec![128, 128], &samples).unwrap();
    fits_bytes(image.view(), None)
}

/// A sensor frame that names no pattern is mono, and says that nobody stated it, unless its pixels
/// show a mosaic. A sky of 25, 50, 50 and 25 over 1000 at a noise of 7 is refused with its levels,
/// in the file's own units, unless the config says mono or gives the pattern. Its bias and dark,
/// alike at every position, load, and so does a mono flat at 30 000 whose odd columns read 0.5 %
/// more. A linear load takes a file that names no pattern as it is.
#[test]
fn a_file_that_names_no_pattern_is_mono_unless_its_pixels_show_one() {
    let infer = load_ctx();
    let sky = noisy_u16(|x, y| if x % 2 == y % 2 { 1025.0 } else { 1050.0 }, 7.0);
    let FitsRefusal::LooksMosaic { medians, sigma } =
        fits_refusal(load_cfa(&sky, &infer).unwrap_err())
    else {
        panic!("a mosaic with no pattern named is refused")
    };
    for (median, level) in medians.into_iter().zip([1025.0, 1050.0, 1050.0, 1025.0]) {
        assert!((median - level).abs() <= 1.0, "{medians:?}");
    }
    assert!((sigma - 7.0).abs() < 0.7, "{sigma}");
    assert!(load_linear(&sky, &infer).is_ok());

    let grbg = Mosaic::Bayer(BayerPattern::Grbg);
    for (undeclared, cfa_type) in [
        (UndeclaredCfa::Mono, CfaType::Mono),
        (UndeclaredCfa::Pattern(grbg), CfaType::Mosaic(grbg)),
    ] {
        let told = load_cfa(&sky, &fits_ctx(|fits| fits.undeclared_cfa = undeclared)).unwrap();
        assert_eq!(told.cfa_type(), cfa_type);
        assert!(!told.metadata.derived.pattern_inferred());
    }
    for (name, frame) in [
        ("bias", noisy_u16(|_, _| 1000.0, 7.0)),
        ("dark", noisy_u16(|_, _| 1010.0, 8.0)),
        (
            "flat",
            noisy_u16(|x, _| if x % 2 == 0 { 30_000.0 } else { 30_150.0 }, 90.0),
        ),
    ] {
        let mono = load_cfa(&frame, &infer).unwrap();
        assert_eq!(mono.cfa_type(), CfaType::Mono, "{name}");
        assert!(mono.metadata.derived.pattern_inferred(), "{name}");

        // What nobody stated stays so through a file of its own.
        let mut file = Cursor::new(Vec::new());
        cfa::write(&mono, &mut file).unwrap();
        let read = load_cfa(file.get_ref(), &infer).unwrap();
        assert_eq!(read.cfa_type(), CfaType::Mono, "{name}");
        assert!(read.metadata.derived.pattern_inferred(), "{name}");
    }
}

/// The samples of `image` over `header`, and whether each is flagged saturated.
fn saturated_u16(samples: &[u16], header: &Header) -> Vec<bool> {
    let image = Image::from_u16(vec![samples.len(), 1], samples).unwrap();
    let loaded = load_linear(&fits_bytes(image.view(), Some(header)), &load_ctx()).unwrap();
    let saturated: Vec<bool> = (0..samples.len())
        .map(|idx| {
            loaded
                .flags()
                .is_some_and(|flags| flags.at(idx).intersects(QualityFlags::SATURATED))
        })
        .collect();
    assert_eq!(
        loaded.metadata.derived.saturation_flagged(),
        saturated.contains(&true),
        "a level is found where it flags"
    );
    saturated
}

/// 14 bits stored unscaled in 16 clip at 16383, a quarter of the container's span, where no level
/// is stated. Eight samples there set the level at 0.95 of it, 15563.85, so 15564 is flagged and
/// 15563 not; seven do not, nor do twenty at 9000, which is the top of no converter. 12 bits at
/// 4095 are found alike, and at 4095 × 1.01 = 4135.95 but not at 4137. Data shifted left by 2 is
/// read in its own steps. A bias over an offset of 1024, near the top of 10 bits, is a frame whose
/// samples all reach the level, so it holds none. A stated level is not second-guessed.
#[test]
fn a_converter_that_clips_below_its_container_flags_its_level() {
    let frame = |top: u16, count: usize, others: &[u16]| {
        let mut samples: Vec<u16> = (0..64).map(|idx| 1001 + idx).collect();
        samples.extend(std::iter::repeat_n(top, count));
        samples.extend(others);
        samples
    };
    let none = Header::new();
    let flagged = |samples: &[u16], header: &Header| -> Vec<u16> {
        let mut levels: Vec<u16> = saturated_u16(samples, header)
            .into_iter()
            .zip(samples)
            .filter_map(|(saturated, &sample)| saturated.then_some(sample))
            .collect();
        levels.dedup();
        levels
    };
    let near = [15_563, 15_564];
    assert_eq!(flagged(&frame(16_383, 20, &near), &none), [16_383, 15_564]);
    assert_eq!(flagged(&frame(16_383, 8, &near), &none), [16_383, 15_564]);
    assert_eq!(flagged(&frame(16_383, 7, &near), &none), [0; 0]);
    assert_eq!(flagged(&frame(16_383, 1, &near), &none), [0; 0]);
    assert_eq!(flagged(&frame(9000, 20, &[]), &none), [0; 0]);
    assert_eq!(flagged(&frame(4095, 20, &[]), &none), [4095]);
    assert_eq!(flagged(&frame(4135, 20, &[]), &none), [4135]);
    assert_eq!(flagged(&frame(4137, 20, &[]), &none), [0; 0]);
    let shifted: Vec<u16> = frame(4095, 20, &[])
        .iter()
        .map(|&sample| sample * 4)
        .collect();
    assert_eq!(flagged(&shifted, &none), [16_380]);
    let bias: Vec<u16> = (0..400).map(|idx| 1016 + idx % 17).collect();
    assert_eq!(flagged(&bias, &none), [0; 0]);
    let mut stated = Header::new();
    stated.set("SATURATE", 16_000.0).unwrap();
    assert_eq!(flagged(&frame(16_383, 20, &near), &stated), [16_383]);
}

/// A `PEDESTAL` of either sign is a constant the writer added, and the decode takes it off: 1100
/// reads as 1000 of 65535, a `SATURATE` with it, and the record keeps it. Beside normalized
/// samples it is in 16-bit units, or in the unit the caller states: 0.02 less 100/65535, or
/// 100/16383. A lumos file's samples need nothing taken off.
#[test]
fn a_stated_pedestal_is_taken_off() {
    let stated = |pedestal: f64| {
        let mut header = Header::new();
        header.set("PEDESTAL", pedestal).unwrap();
        header.set("SATURATE", 1100.0).unwrap();
        header
    };
    let counts = Image::from_u16(vec![2, 1], &[1099, 1100]).unwrap();
    for (pedestal, expected) in [
        (100.0, [999.0, 1000.0]),
        (-100.0, [999.0, 1000.0]),
        (0.0, [1099.0, 1100.0]),
    ] {
        let bytes = fits_bytes(counts.view(), Some(&stated(pedestal)));
        let loaded = load_linear(&bytes, &load_ctx()).unwrap();
        assert_eq!(
            loaded.channel(0).pixels(),
            expected.map(|count: f64| (count / 65_535.0) as f32),
            "{pedestal}"
        );
        assert_eq!(fits_transfer(&loaded).pedestal, pedestal.abs());
        let saturated = [0, 1].map(|idx| {
            loaded
                .flags()
                .unwrap()
                .at(idx)
                .intersects(QualityFlags::SATURATED)
        });
        assert_eq!(saturated, [false, true], "{pedestal}");
    }

    let normalized = Image::new([1, 1], vec![0.02f64], Scaling::IDENTITY).unwrap();
    let bytes = fits_bytes(normalized.view(), Some(&stated(100.0)));
    for (unit, step) in [(None, 65_535.0), (Some(16_383.0), 16_383.0)] {
        let ctx = fits_ctx(|fits| fits.float_scale = FitsFloatScale::Normalized { unit });
        let loaded = load_linear(&bytes, &ctx).unwrap();
        assert_eq!(
            loaded.channel(0).pixels(),
            [(0.02 - 100.0 / step) as f32],
            "{unit:?}"
        );
    }

    let bytes = fits_bytes(counts.view(), None);
    let light = load_cfa(&bytes, &load_ctx()).unwrap();
    let mut file = Cursor::new(Vec::new());
    cfa::write(&light, &mut file).unwrap();
    let own = rewritten_fits(file.get_ref(), |idx, header, _| {
        if idx == 0 {
            header.set("PEDESTAL", 100.0).unwrap();
        }
        true
    });
    let own = load_cfa(&own, &load_ctx()).unwrap();
    assert_eq!(own.data(), light.data());
}

/// A bias master another program divided to `[0, 1]`, 2048 of 65535, beside a 16-bit light. Read
/// as normalized with its unit it relates to the light exactly, and 2148, 3048, 12 048 and 2048
/// lose 2048 each. Without the unit nothing relates the two. Said to be in units of a full scale
/// it would be divided twice and subtract nothing, so it is refused; a master in ADU is not.
#[test]
fn a_normalized_master_relates_to_a_light_by_its_stated_unit() {
    let float = |value: f64| {
        let image = Image::new([2, 2], vec![value; 4], Scaling::IDENTITY).unwrap();
        fits_bytes(image.view(), None)
    };
    let light = Image::from_u16(vec![2, 2], &[2148, 3048, 12_048, 2048]).unwrap();
    let light = fits_bytes(light.view(), None);
    let calibrated = |master: &[u8], scale: FitsFloatScale| {
        let bias = load_cfa(master, &fits_ctx(|fits| fits.float_scale = scale)).unwrap();
        let masters = CalibrationMasters::from_images(
            CalibrationSet {
                bias: Some(bias),
                ..CalibrationSet::default()
            },
            SigmaThreshold::DEFAULT,
            &CancelToken::never(),
        )
        .unwrap();
        let mut light = load_cfa(&light, &load_ctx()).unwrap();
        masters.calibrate(&mut light).map(|_| {
            light
                .data()
                .pixels()
                .iter()
                .map(|&sample| (f64::from(sample) * 65_535.0 * 1000.0).round() / 1000.0)
                .collect::<Vec<f64>>()
        })
    };
    let master = float(2048.0 / 65_535.0);
    let expected = [100.0, 1000.0, 10_000.0, 0.0];
    let normalized = |unit| FitsFloatScale::Normalized { unit };
    assert_eq!(
        calibrated(&master, normalized(Some(65_535.0))).unwrap(),
        expected
    );
    assert!(matches!(
        calibrated(&master, normalized(None)),
        Err(CalibrationError::SampleDomainMismatch { .. })
    ));
    assert_eq!(
        calibrated(&float(2048.0), FitsFloatScale::FullScale(65_535.0)).unwrap(),
        expected
    );
    let twice = fits_ctx(|fits| fits.float_scale = FitsFloatScale::FullScale(65_535.0));
    assert_eq!(
        fits_refusal(load_cfa(&master, &twice).unwrap_err()),
        FitsRefusal::DividedTwice {
            maximum: f64::from(2048.0f32 / 65_535.0 / 65_535.0) * 65_535.0,
            scale: 65_535.0,
        }
    );
    // Nothing positive says nothing of the scale.
    assert!(load_cfa(&float(0.0), &twice).is_ok());
    for unit in [0.0, -1.0, f64::INFINITY] {
        let ctx = fits_ctx(|fits| fits.float_scale = normalized(Some(unit)));
        assert_eq!(
            fits_refusal(load_cfa(&master, &ctx).unwrap_err()),
            FitsRefusal::DeclaredFullScale { scale: unit }
        );
    }
}

/// A float frame whose `DATAMAX` says ADU was divided by a declared scale, so its gain of 2 e⁻/ADU
/// is 131 070 electrons a unit; one with no `DATAMAX` is of an assumed scale, and has none.
#[test]
fn a_float_frame_in_adu_states_its_electrons() {
    let image = Image::new([2, 1], vec![1000.0f32, 0.5], Scaling::IDENTITY).unwrap();
    let mut header = Header::new();
    header.set("EGAIN", 2.0).unwrap();
    header.set("DATAMAX", 65_535.0).unwrap();
    let adu = load_linear(&fits_bytes(image.view(), Some(&header)), &load_ctx()).unwrap();
    let origin = adu.metadata.derived.domain().unwrap().origin;
    assert_eq!(origin, ScaleOrigin::Declared);
    assert_eq!(adu.metadata.electrons_per_unit(), Some(131_070.0));
    header.set("DATAMAX", 1.0).unwrap();
    let assumed = Image::new([1, 1], vec![0.5f32], Scaling::IDENTITY).unwrap();
    let assumed = load_linear(&fits_bytes(assumed.view(), Some(&header)), &load_ctx()).unwrap();
    assert_eq!(assumed.metadata.electrons_per_unit(), None);
}
