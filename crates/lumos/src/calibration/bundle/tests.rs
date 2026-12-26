use common::{Buffer2, CancelToken, TempDir, USize2, fs};
use fits_well::FitsReader;
use fits_well::header::Header;
use fits_well::image::Bitpix;
use fits_well::io::ChecksumStatus;

use crate::calibration::bundle::error::{BundleError, DefectTableError};
use crate::calibration::calibration_masters::additive::Additive;
use crate::calibration::calibration_masters::{CalibrationMasters, MasterParts};
use crate::calibration::defect_map::{DefectMap, HotPixels};
use crate::calibration::error::CalibrationError;
use crate::calibration::master_role::MasterRole;
use crate::calibration::prepared_flat::PreparedFlat;
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_image::CfaImage;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::derived_facts::DerivedFacts;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::internals::assertions::bits;
use crate::internals::cfa::constant_cfa;
use crate::internals::fits::rewrite_fits;
use crate::io::error::{ImageError, LoadError};
use crate::io::fits::error::{FitsLoadError, FitsRefusal};
use crate::io::fits::lumos_format::{FORMAT_KEYWORD, VERSION_KEYWORD};
use crate::io::load_ctx::LoadCtx;

fn master(masters: &CalibrationMasters, role: MasterRole) -> &CfaImage {
    let mut present = masters.masters();
    present.find(|&(own, _)| own == role).unwrap().1
}

#[test]
fn prepared_master_fits_bundle_round_trips_flat_and_calibration_bit_exactly() {
    let cfa_type = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let flat = CfaImage::from_plane(
        Buffer2::new(
            (4, 4),
            vec![
                0.5, 0.7, 0.9, 0.7, 0.7, 0.4, 0.7, 0.4, 0.9, 0.7, 0.5, 0.7, 0.7, 0.4, 0.7, 0.4,
            ],
        ),
        cfa_type,
        ImageMetadata {
            header: ObservationHeader {
                camera_white_balance: Some([2.0, 1.0, 1.5, 1.0]),
                ..Default::default()
            },
            derived: DerivedFacts::builder()
                .calibration(CalibrationState::BIAS)
                .dark_comparison(Some(DarkComparison::UNSHARED_TEMPERATURE))
                .build(),
        },
    );
    // Pixel 5 is saturated and a defect: 2 + 4 = 6. The dark's flags go in their own `LUMFLAGS`
    // extension, right after it.
    let dark_flags = PixelFlags::from_fn(USize2::new(4, 4), |idx| {
        QualityFlags::from_byte(if idx == 5 { 6 } else { 0 })
    });
    let mut dark = constant_cfa(USize2::new(4, 4), -0.05, cfa_type);
    dark.metadata
        .derived
        .set_calibration(CalibrationState::BIAS);
    dark.metadata.derived.set_quantization_sigma(Some(0.000_02));
    dark.set_flags(dark_flags.clone());
    let masters = CalibrationMasters::assemble(MasterParts {
        additive: Additive::BiasAndThermal {
            bias: constant_cfa(USize2::new(4, 4), 0.1, cfa_type),
            thermal: dark,
        },
        flat: Some(PreparedFlat::new(flat).unwrap()),
        // Two hot pixels with excesses f32 rounds, and pixel 10 cold as well.
        defect_map: Some(
            DefectMap::from_lists(
                USize2::new(4, 4),
                HotPixels {
                    idxs: vec![5, 10],
                    excess: vec![0.1, 3.0e-5],
                    noise: vec![0.01, 2.0e-6],
                },
                vec![10],
            )
            .unwrap(),
        ),
    })
    .unwrap();
    let prepared_bits = bits(master(&masters, MasterRole::Flat).data().pixels());

    let mut expected = constant_cfa(USize2::new(4, 4), 0.75, cfa_type);
    masters.calibrate(&mut expected).unwrap();

    let dir = TempDir::new("lumos-calibration-roundtrip");
    let path = dir.join("masters.fits");
    masters.write_bundle(&path).unwrap();
    let refused = |result: Result<(), ImageError>| {
        matches!(
            result,
            Err(ImageError {
                kind: LoadError::Fits(FitsLoadError::Refused(FitsRefusal::NotStandaloneImage { format })),
                ..
            }) if format == "CALMASTR"
        )
    };
    let ctx = LoadCtx::default();
    assert!(refused(ctx.cfa(&path).map(drop)));
    assert!(refused(ctx.linear(&path).map(drop)));
    assert!(refused(ctx.preview(&path).map(drop)));
    let cache_bytes = fs::read(&path).unwrap();
    let mut reader = FitsReader::from_bytes(&cache_bytes).unwrap();
    assert_eq!(reader.hdus().len(), 6);
    assert_eq!(reader.hdus()[0].header.require_integer("NAXIS").unwrap(), 0);
    assert_eq!(
        reader.hdus()[0].header.get_text(FORMAT_KEYWORD).unwrap(),
        Some("CALMASTR")
    );
    let extension_names = reader
        .hdus()
        .iter()
        .skip(1)
        .map(|hdu| hdu.header.get_text("EXTNAME").unwrap().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        extension_names,
        [
            "MASTER_DARK",
            "LUMFLAGS",
            "MASTER_FLAT",
            "MASTER_BIAS",
            "DEFECT_MAP"
        ]
    );
    assert_eq!(
        reader.hdus()[2].header.get_text("LUMFOR").unwrap(),
        Some("MASTER_DARK")
    );
    for image_idx in [1, 3, 4] {
        assert_eq!(
            reader.hdus()[image_idx].image_metadata().unwrap().bitpix,
            Bitpix::F32
        );
    }
    for idx in 0..reader.hdus().len() {
        let report = reader.verify_checksum(idx).unwrap();
        assert_eq!(report.datasum, ChecksumStatus::Valid);
        assert_eq!(report.checksum, ChecksumStatus::Valid);
    }
    let loaded = CalibrationMasters::read_bundle(&path, &CancelToken::never()).unwrap();
    assert_eq!(
        loaded.flat_dark(),
        Some(DarkComparison::UNSHARED_TEMPERATURE)
    );
    assert_eq!(
        master(&loaded, MasterRole::Dark).flags().unwrap().bytes(),
        dark_flags.as_ref().unwrap().bytes()
    );
    assert!(master(&loaded, MasterRole::Bias).flags().is_none());
    // Flags whose master is gone would be dropped unseen, so the bundle is refused.
    let orphan = dir.join("orphan.fits");
    fs::write(&orphan, &cache_bytes).unwrap();
    rewrite_fits(&orphan, |idx, _, _| idx != 1);
    let error = CalibrationMasters::read_bundle(&orphan, &CancelToken::never()).unwrap_err();
    assert!(matches!(error, BundleError::Flags(_)), "{error:?}");
    assert!(
        error
            .to_string()
            .contains("is for \"MASTER_DARK\", which is no image of the file"),
        "{error}"
    );
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(matches!(
        CalibrationMasters::read_bundle(&path, &cancel),
        Err(BundleError::Cancelled)
    ));

    let mut invalid_version = cache_bytes.clone();
    let version_card = invalid_version
        .windows(8)
        .position(|window| window == VERSION_KEYWORD.as_str().as_bytes())
        .unwrap();
    let version_digit = invalid_version[version_card..version_card + 80]
        .iter()
        .rposition(u8::is_ascii_digit)
        .unwrap();
    invalid_version[version_card + version_digit] = b'4';
    fs::write(&path, invalid_version).unwrap();
    assert!(matches!(
        CalibrationMasters::read_bundle(&path, &CancelToken::never()),
        Err(BundleError::Version {
            found: 4,
            expected: 8
        })
    ));

    // The bias is stored as it is, 0.1 at every pixel; the dark beside it holds its thermal signal
    // alone, −0.05, and records that it lost the bias.
    assert_eq!(
        reader.hdus()[1].header.get_logical("LUMCALB").unwrap(),
        Some(true)
    );
    assert_eq!(
        reader.hdus()[1].header.get_logical("LUMCALD").unwrap(),
        None
    );
    let mut invalid_data = cache_bytes.clone();
    let sample = 0.1f32.to_be_bytes();
    let repeated_sample = sample.repeat(4);
    let pixel_offset = invalid_data
        .windows(repeated_sample.len())
        .position(|window| window == repeated_sample)
        .unwrap();
    invalid_data[pixel_offset] ^= 0x01;
    fs::write(&path, invalid_data).unwrap();
    let error = CalibrationMasters::read_bundle(&path, &CancelToken::never()).unwrap_err();
    assert!(
        matches!(error, BundleError::Checksum { hdu: 4 }),
        "{error:?}"
    );

    assert_eq!(
        bits(master(&loaded, MasterRole::Flat).data().pixels()),
        prepared_bits
    );
    assert_eq!(
        master(&loaded, MasterRole::Flat)
            .metadata
            .header
            .camera_white_balance,
        Some([2.0, 1.0, 1.5, 1.0])
    );
    assert_eq!(
        master(&loaded, MasterRole::Dark)
            .metadata
            .derived
            .quantization_sigma(),
        Some(0.000_02)
    );
    assert_eq!(
        master(&loaded, MasterRole::Dark)
            .metadata
            .derived
            .calibration(),
        CalibrationState::BIAS
    );
    assert_eq!(
        master(&loaded, MasterRole::Bias)
            .metadata
            .derived
            .calibration(),
        CalibrationState::NONE
    );
    assert_eq!(
        loaded.components().collect::<Vec<_>>(),
        masters.components().collect::<Vec<_>>()
    );
    assert_eq!(loaded.defect_summary(), masters.defect_summary());
    let (loaded_defects, defects) = (loaded.defect_map().unwrap(), masters.defect_map().unwrap());
    assert_eq!(loaded_defects.hot(), defects.hot());
    assert_eq!(loaded_defects.cold_idxs(), [10]);

    // Each way a bundle can be malformed, rewritten with fresh checksums so the check behind them
    // is what refuses it. The HDUs are the primary, the dark, its flags, the flat, the bias and the
    // defect table, whose rows are 17 bytes: KIND, INDEX (8, big-endian), EXCESS (4), NOISE (4);
    // hot 5 and 10, then cold 10.
    let malformed = dir.join("malformed.fits");
    let refused = |edit: &mut dyn FnMut(usize, &mut Header, &mut Vec<u8>) -> bool| {
        fs::write(&malformed, &cache_bytes).unwrap();
        rewrite_fits(&malformed, edit);
        CalibrationMasters::read_bundle(&malformed, &CancelToken::never()).unwrap_err()
    };
    let set = |hdu: usize, key: &'static str, value: &'static str| {
        refused(&mut |idx, header, _| {
            if idx == hdu {
                header.set(key, value).unwrap();
            }
            true
        })
    };
    assert!(matches!(
        set(0, FORMAT_KEYWORD.as_str(), "OTHER"),
        BundleError::NotABundle
    ));
    assert!(matches!(
        set(4, "EXTNAME", "MASTER_FOO"),
        BundleError::UnknownExtension { extname } if extname == "MASTER_FOO"
    ));
    assert!(matches!(
        set(3, "EXTNAME", "MASTER_BIAS"),
        BundleError::DuplicateExtension { extname } if extname == "MASTER_BIAS"
    ));
    assert!(matches!(
        refused(&mut |idx, header, _| {
            if idx == 4 {
                header.set("BSCALE", 2.0).unwrap();
            }
            true
        }),
        BundleError::Master {
            role: MasterRole::Bias,
            source: FitsLoadError::Refused(FitsRefusal::Rewritten { hdu: 4 }),
        }
    ));
    assert!(matches!(
        refused(&mut |idx, header, _| {
            if idx == 3 {
                header.remove("LUMPREP").unwrap();
            }
            true
        }),
        BundleError::MasterRecord {
            role: MasterRole::Flat
        }
    ));
    assert!(matches!(
        refused(&mut |idx, _, _| !(1..=3).contains(&idx)),
        BundleError::Calibration(CalibrationError::DefectsWithoutMaster)
    ));
    let edited = |hdu: usize, edit: &dyn Fn(&mut Header)| {
        refused(&mut |idx, header, _| {
            if idx == hdu {
                edit(header);
            }
            true
        })
    };
    let without = |hdu: usize, key: &'static str| {
        edited(hdu, &|header| {
            header.remove(key).unwrap();
        })
    };
    let reshaped = |key: &'static str, form: &'static str, row_bytes: usize| {
        refused(&mut |idx, header, data| {
            if idx == 5 {
                header.set(key, form).unwrap();
                header.set("NAXIS1", row_bytes as i64).unwrap();
                data.resize(3 * row_bytes, 0);
            }
            true
        })
    };
    assert!(matches!(
        set(4, "EXTNAME", "MASTER_FLAT_DARK"),
        BundleError::FlatDark
    ));
    assert!(matches!(
        without(0, VERSION_KEYWORD.as_str()),
        BundleError::MissingVersion
    ));
    assert!(matches!(
        without(4, "EXTNAME"),
        BundleError::MissingExtname { hdu: 4 }
    ));
    assert!(matches!(
        edited(4, &|header| {
            header.set("BITPIX", 32).unwrap();
        }),
        BundleError::MasterEncoding {
            role: MasterRole::Bias
        }
    ));
    for (error, expected) in [
        (
            edited(5, &|header| {
                header.set(VERSION_KEYWORD, 4).unwrap();
            }),
            DefectTableError::Format,
        ),
        (without(5, "LUMWID"), DefectTableError::Extent),
        // An extent no frame has, its area within a `usize`.
        (
            edited(5, &|header| {
                header
                    .set("LUMWID", 1_i64 << 62)
                    .unwrap()
                    .set("LUMHEI", 1)
                    .unwrap();
            }),
            DefectTableError::Extent,
        ),
        (
            set(5, "TTYPE1", "SORT"),
            DefectTableError::Col { col: "KIND" },
        ),
        // Two values a row in one column, or none, in rows of the width that makes.
        (reshaped("TFORM3", "2E", 21), DefectTableError::ColLen),
        (reshaped("TFORM4", "0E", 13), DefectTableError::ColLen),
    ] {
        assert!(
            matches!(error, BundleError::DefectTable(found) if found == expected),
            "{expected:?}: {error:?}"
        );
    }
    let table = |at: usize, bytes: &[u8]| {
        refused(&mut |idx, _, data| {
            if idx == 5 {
                data[at..at + bytes.len()].copy_from_slice(bytes);
            }
            true
        })
    };
    for (error, expected) in [
        (table(0, &[2]), DefectTableError::Kind { row: 0, kind: 2 }),
        (
            table(2 * 17 + 1, &16i64.to_be_bytes()),
            DefectTableError::Idx { row: 2 },
        ),
        (
            table(17 + 9, &(-1.0f32).to_be_bytes()),
            DefectTableError::Excess { row: 1 },
        ),
        (
            table(17 + 13, &0.0f32.to_be_bytes()),
            DefectTableError::Excess { row: 1 },
        ),
        (
            table(2 * 17 + 9, &0.5f32.to_be_bytes()),
            DefectTableError::Excess { row: 2 },
        ),
    ] {
        assert!(
            matches!(error, BundleError::DefectTable(found) if found == expected),
            "{error:?}"
        );
    }

    let mut actual = constant_cfa(USize2::new(4, 4), 0.75, cfa_type);
    loaded.calibrate(&mut actual).unwrap();
    assert_eq!(bits(actual.data().pixels()), bits(expected.data().pixels()));
}

#[test]
fn empty_master_fits_bundle_round_trips_as_a_checksummed_primary_hdu() {
    let dir = TempDir::new("lumos-empty-masters");
    let path = dir.join("masters.fits");
    CalibrationMasters::default().write_bundle(&path).unwrap();

    let bytes = fs::read(&path).unwrap();
    let mut reader = FitsReader::from_bytes(&bytes).unwrap();
    assert_eq!(reader.hdus().len(), 1);
    let report = reader.verify_checksum(0).unwrap();
    assert_eq!(report.datasum, ChecksumStatus::Valid);
    assert_eq!(report.checksum, ChecksumStatus::Valid);

    let loaded = CalibrationMasters::read_bundle(&path, &CancelToken::never()).unwrap();
    assert_eq!(loaded.components().collect::<Vec<_>>(), []);
}
