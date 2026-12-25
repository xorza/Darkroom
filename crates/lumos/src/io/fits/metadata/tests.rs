use std::io::Cursor;

use fits_well::FitsReader;
use fits_well::header::Header;
use fits_well::image::{Bitpix, Image, Metadata as FitsMetadata, SampleType, Scaling};

use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::derived_facts::DerivedFacts;
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::RowOrder;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::sample_domain::{Pedestal, ScaleOrigin};
use crate::image::metadata::stack_record::StackRecord;
use crate::image::metadata::temperature_difference::TemperatureDifference;
use crate::image::metadata::temperature_source::TemperatureSource;
use crate::internals::fits::{fits_bytes, fits_refusal, load_cfa};
use crate::io::fits::cfa;
use crate::io::fits::error::FitsRefusal;
use crate::io::fits::metadata::domain_keywords::{DomainRecord, RecordedScale};
use crate::io::fits::metadata::{
    self, MetadataField, domain_keywords, parse_sexagesimal, read_camera_white_balance,
    read_row_order,
};
use crate::io::load_ctx::LoadCtx;

impl MetadataField {
    const ALL: [Self; 26] = [
        Self::Object,
        Self::Instrument,
        Self::Telescope,
        Self::DateObs,
        Self::DateLocal,
        Self::ExposureTime,
        Self::Iso,
        Self::Filter,
        Self::Gain,
        Self::Egain,
        Self::CcdTemp,
        Self::CameraTemp,
        Self::ImageType,
        Self::XBinning,
        Self::YBinning,
        Self::SetTemp,
        Self::Offset,
        Self::FocalLength,
        Self::Airmass,
        Self::PixelSizeX,
        Self::PixelSizeY,
        Self::DataMax,
        Self::Saturate,
        Self::StackCount,
        Self::LiveTime,
        Self::EndMjd,
    ];
}

/// A minimal Bayer image header, with `ROWORDER` omitted when `roworder` is `None`.
fn bayer_header(bayerpat: &str, roworder: Option<&str>) -> Header {
    let mut header = Header::new();
    header.set("BAYERPAT", bayerpat).unwrap();
    if let Some(roworder) = roworder {
        header.set("ROWORDER", roworder).unwrap();
    }
    header
}

#[test]
fn row_order_is_read_from_the_header_and_defaults_to_top_down() {
    // Recorded so a set mixing the two can be named; nothing reorders rows on it.
    let mut header = Header::new();
    assert_eq!(read_row_order(&header).unwrap(), RowOrder::TopDown);

    for declared in ["BOTTOM-UP", "bottom-up", " BOTTOM-UP "] {
        header.set("ROWORDER", declared).unwrap();
        assert_eq!(
            read_row_order(&header).unwrap(),
            RowOrder::BottomUp,
            "{declared}"
        );
    }

    // Anything not spelled as bottom-up reads as first row first.
    for declared in ["TOP-DOWN", "top-down", "anything else"] {
        header.set("ROWORDER", declared).unwrap();
        assert_eq!(
            read_row_order(&header).unwrap(),
            RowOrder::TopDown,
            "{declared}"
        );
    }
}

/// A bottom-up mosaic is written as its source stored it: `ROWORDER` says `BOTTOM-UP`, and
/// `BAYERPAT` is the top-down phase, so a reload converts it once. Third-party RGGB rows of a
/// bottom-up file read as GBRG at an even height and as RGGB at an odd one, and `YBAYROFF = 1`
/// shifts each by a row: GBRG becomes RGGB, RGGB becomes GBRG. Each loads, writes and loads again
/// to the same pattern, rows, samples and order, and its written `BAYERPAT` is the top-down phase
/// of the stored one with no offset left to apply.
#[test]
fn a_bottom_up_mosaic_round_trips_with_its_row_order_and_phase() {
    for (height, yoff, stored, bayerpat) in [
        (4, 0, BayerPattern::Gbrg, "RGGB"),
        (5, 0, BayerPattern::Rggb, "RGGB"),
        (4, 1, BayerPattern::Rggb, "GBRG"),
        (5, 1, BayerPattern::Gbrg, "GBRG"),
    ] {
        let label = format!("height {height}, YBAYROFF {yoff}");
        let samples: Vec<u16> = (0..2 * height).map(|idx| 1000 * (idx as u16 + 1)).collect();
        let image = Image::from_u16(vec![2, height], &samples).unwrap();
        let mut header = bayer_header("RGGB", Some("BOTTOM-UP"));
        header.set("YBAYROFF", i64::from(yoff)).unwrap();
        let loaded = load_cfa(
            &fits_bytes(image.view(), Some(&header)),
            &LoadCtx::default(),
        )
        .unwrap();
        assert_eq!(
            loaded.cfa_type(),
            CfaType::Mosaic(Mosaic::Bayer(stored)),
            "{label}"
        );
        assert_eq!(
            loaded.metadata.derived.row_order(),
            Some(RowOrder::BottomUp)
        );

        let mut file = Cursor::new(Vec::new());
        cfa::write(&loaded, &mut file).unwrap();
        let bytes = file.into_inner();
        let reader = FitsReader::from_bytes(&bytes).unwrap();
        let primary = &reader.hdus()[0].header;
        assert_eq!(
            primary.get_text("ROWORDER").unwrap(),
            Some("BOTTOM-UP"),
            "{label}"
        );
        assert_eq!(
            primary.get_text("BAYERPAT").unwrap(),
            Some(bayerpat),
            "{label}"
        );
        assert_eq!(primary.get_integer("YBAYROFF").unwrap(), None, "{label}");

        let reloaded = load_cfa(&bytes, &LoadCtx::default()).unwrap();
        assert_eq!(reloaded.cfa_type(), loaded.cfa_type(), "{label}");
        assert_eq!(reloaded.data().pixels(), loaded.data().pixels(), "{label}");
        assert_eq!(
            reloaded.metadata.derived.row_order(),
            Some(RowOrder::BottomUp),
            "{label}"
        );
    }
}

#[test]
fn sexagesimal_hms_converts_to_ra_degrees() {
    let expected = (5.0 + 35.0 / 60.0 + 17.3 / 3600.0) * 15.0;
    for sample in ["05 35 17.3", "05:35:17.3"] {
        let degrees = parse_sexagesimal(sample).unwrap() * 15.0;
        assert!(
            (degrees - expected).abs() < 1e-10,
            "{sample}: got {degrees}, expected {expected}"
        );
    }
    assert!((parse_sexagesimal("00 00 00.0").unwrap() * 15.0).abs() < 1e-10);
}

#[test]
fn sexagesimal_dms_preserves_sign() {
    let negative = parse_sexagesimal("-05 23 28.0").unwrap();
    assert!((negative - -(5.0 + 23.0 / 60.0 + 28.0 / 3600.0)).abs() < 1e-10);
    let positive = parse_sexagesimal("+45:30:15.5").unwrap();
    assert!((positive - (45.0 + 30.0 / 60.0 + 15.5 / 3600.0)).abs() < 1e-10);
    assert!((parse_sexagesimal("-00 30 00.0").unwrap() - -0.5).abs() < 1e-10);
}

#[test]
fn invalid_sexagesimal_values_are_rejected() {
    assert!(parse_sexagesimal("05 35").is_none());
    assert!(parse_sexagesimal("").is_none());
    for value in [
        "abc def ghi",
        "nan nan nan",
        "inf 0 0",
        "05 -35 17",
        "05 60 00",
        "05 00 60",
    ] {
        assert_eq!(parse_sexagesimal(value), None, "{value}");
    }
    assert_eq!(
        parse_sexagesimal("05 59 59.9"),
        Some(5.0 + 59.0 / 60.0 + 59.9 / 3600.0)
    );
}

/// NASA's `FLENGTH` is in metres where every camera program's keywords are in millimetres, which
/// win where both are given.
#[test]
fn a_focal_length_in_metres_reads_in_millimetres() {
    let mut header = Header::new();
    header.set("FLENGTH", 0.8).unwrap();
    let focal_length =
        |header: &Header| metadata::read(header, SampleType::U16).header.focal_length;
    assert_eq!(focal_length(&header), Some(800.0));
    header.set("FOCALLEN", 530.0).unwrap();
    assert_eq!(focal_length(&header), Some(530.0));
}

/// An optional keyword of the wrong type, or of a value its field cannot have, is `None`, not a
/// failed load, and the field falls through to its next alias: the pointing through `RA` →
/// `OBJCTRA` → the right-ascension WCS axis, a temperature below absolute zero to the next
/// temperature keyword, a negative exposure to `EXPOSURE`, which may be 0 s as a bias's is.
#[test]
fn optional_keywords_of_the_wrong_type_are_absent() {
    let mut header = Header::new();
    header.set("RA", "05 35 17.3").unwrap();
    header.set("OBJCTRA", "05 35 17.3").unwrap();
    header.set("DEC", "not a number").unwrap();
    header.set("XBINNING", "2x2").unwrap();
    header.set("EXPTIME", "long").unwrap();
    header.set("LUMCALD", 1).unwrap();
    header.set("GAIN", 120.0).unwrap();
    header.set("CCD-TEMP", -300.0).unwrap();
    header.set("CCDTEMP", -10.0).unwrap();
    let metadata = metadata::read(&header, SampleType::U16);
    assert_eq!(metadata.header.xbinning, None);
    assert_eq!(metadata.header.exposure_time, None);
    assert_eq!(metadata.derived.calibration(), CalibrationState::NONE);
    assert_eq!(metadata.header.gain, Some(120.0));
    assert_eq!(metadata.header.ccd_temp, Some(-10.0));
    assert_eq!(metadata.header.sample_type, Some(SampleType::U16));
    // 05h35m17.3s = 5.588139 h, times 15° per hour.
    let ra = metadata.header.ra_deg.unwrap();
    assert!(
        (ra - (5.0 + 35.0 / 60.0 + 17.3 / 3600.0) * 15.0).abs() < 1e-12,
        "{ra}"
    );
    assert_eq!(metadata.header.dec_deg, None);

    header.set("EXPTIME", -1.0).unwrap();
    assert_eq!(
        metadata::read(&header, SampleType::U16)
            .header
            .exposure_time,
        None
    );
    header.set("EXPOSURE", 0.0).unwrap();
    assert_eq!(
        metadata::read(&header, SampleType::U16)
            .header
            .exposure_time,
        Some(0.0)
    );
}

/// Each numeric field holds its physical range, read through the whole header path: the value
/// at the edge it allows is kept, the one just past it is refused, and a refused first alias falls
/// through to a valid second one (`FOCALLEN = -5`, `FOCAL = 400` → 400).
#[test]
fn numeric_keywords_hold_their_ranges() {
    use crate::io::fits::metadata::{MetadataField as Field, read_data_max, read_saturate};

    let read = |header: &Header, field: Field| -> Option<f64> {
        let metadata = metadata::read(header, SampleType::U16);
        match field {
            Field::ExposureTime => metadata.header.exposure_time,
            Field::Gain => metadata.header.gain,
            Field::Egain => metadata.header.egain,
            Field::CcdTemp => metadata.header.ccd_temp,
            Field::CameraTemp => metadata.header.camera_temp,
            Field::SetTemp => metadata.header.set_temp,
            Field::FocalLength => metadata.header.focal_length,
            Field::Airmass => metadata.header.airmass,
            Field::PixelSizeX => metadata.header.pixel_size_x,
            Field::PixelSizeY => metadata.header.pixel_size_y,
            Field::DataMax => read_data_max(header),
            Field::Saturate => read_saturate(header),
            Field::LiveTime => metadata.header.stack.unwrap().total_exposure_s,
            Field::StackCount => metadata.header.stack.map(|stack| stack.frame_count as f64),
            Field::Iso => metadata.header.iso.map(f64::from),
            Field::XBinning => metadata.header.xbinning.map(f64::from),
            Field::YBinning => metadata.header.ybinning.map(f64::from),
            Field::Offset => metadata.header.offset.map(f64::from),
            field => panic!("{field:?} is not numeric"),
        }
    };
    let reals = [
        (Field::ExposureTime, 0.0, -0.001),
        (Field::Gain, 0.0, -1.0),
        (Field::Egain, 0.001, 0.0),
        (Field::CcdTemp, -273.0, -273.15),
        (Field::CameraTemp, -273.0, -273.15),
        (Field::SetTemp, -273.0, -273.15),
        (Field::FocalLength, 0.5, 0.0),
        (Field::Airmass, 1.0, 0.99),
        (Field::PixelSizeX, 3.76, 0.0),
        (Field::PixelSizeY, 3.76, -3.76),
        // A level of 0, a "not computed" placeholder, would flag every sample.
        (Field::DataMax, 0.5, 0.0),
        (Field::Saturate, 0.5, 0.0),
        (Field::LiveTime, 0.0, -0.001),
    ];
    for (field, kept, refused) in reals {
        let mut header = Header::new();
        header.set("STACKCNT", 2).unwrap();
        header.set(field.keywords()[0], kept).unwrap();
        assert_eq!(read(&header, field), Some(kept), "{field:?} at {kept}");
        header.set(field.keywords()[0], refused).unwrap();
        assert_eq!(read(&header, field), None, "{field:?} at {refused}");
    }
    let integers = [
        (Field::Iso, 1, Some(0)),
        (Field::XBinning, 1, Some(0)),
        (Field::YBinning, 1, Some(-2)),
        (Field::Offset, -5, None),
        (Field::StackCount, 1, Some(0)),
    ];
    for (field, kept, refused) in integers {
        let mut header = Header::new();
        header.set(field.keywords()[0], kept).unwrap();
        assert_eq!(
            read(&header, field),
            Some(f64::from(kept)),
            "{field:?} at {kept}"
        );
        if let Some(refused) = refused {
            header.set(field.keywords()[0], refused).unwrap();
            assert_eq!(read(&header, field), None, "{field:?} at {refused}");
        }
    }

    let mut header = Header::new();
    header.set("FOCALLEN", -5.0).unwrap();
    header.set("FOCAL", 400.0).unwrap();
    assert_eq!(read(&header, Field::FocalLength), Some(400.0));
}

/// The WCS reference value is taken only from an axis whose type is right ascension or
/// declination, so a swapped pair reads each from its own axis and a galactic one gives nothing.
#[test]
fn wcs_pointing_follows_the_axis_types() {
    let wcs = |types: [&str; 2]| {
        let mut header = Header::new();
        header.set("NAXIS", 2).unwrap();
        header.set("CTYPE1", types[0]).unwrap();
        header.set("CTYPE2", types[1]).unwrap();
        header.set("CRVAL1", 83.8).unwrap();
        header.set("CRVAL2", -5.4).unwrap();
        let metadata = metadata::read(&header, SampleType::F32);
        [metadata.header.ra_deg, metadata.header.dec_deg]
    };
    assert_eq!(wcs(["RA---TAN", "DEC--TAN"]), [Some(83.8), Some(-5.4)]);
    assert_eq!(wcs(["DEC--TAN", "RA---TAN"]), [Some(-5.4), Some(83.8)]);
    assert_eq!(wcs(["GLON-TAN", "GLAT-TAN"]), [None, None]);
}

/// Every keyword of every field reads into that field, the first spelling winning where two are
/// given, and the writer writes the first: Siril's aliases (`EXPOSURE`, `TEMPERAT`, `BINX`,
/// `PIXSIZE1`, `FRAMETYP`, `FILT-1`, `BLKLEVEL`, …) all land where the standard keyword does.
#[test]
fn every_alias_reads_into_its_field() {
    use crate::io::fits::metadata::{MetadataField, read_data_max, read_saturate};

    let read = |header: &Header, field: MetadataField| -> Option<String> {
        let metadata = metadata::read(header, SampleType::U16);
        let text = |value: Option<String>| value;
        let real = |value: Option<f64>| value.map(|value| format!("{value}"));
        let integer = |value: Option<i64>| value.map(|value| format!("{value}"));
        match field {
            MetadataField::Object => text(metadata.header.object),
            MetadataField::Instrument => text(metadata.header.instrument),
            MetadataField::Telescope => text(metadata.header.telescope),
            MetadataField::DateObs => text(metadata.header.date_obs),
            MetadataField::DateLocal => text(metadata.header.date_local),
            MetadataField::Filter => text(metadata.header.filter),
            MetadataField::ImageType => text(metadata.header.image_type),
            MetadataField::ExposureTime => real(metadata.header.exposure_time),
            MetadataField::Gain => real(metadata.header.gain),
            MetadataField::Egain => real(metadata.header.egain),
            MetadataField::CcdTemp => real(metadata.header.ccd_temp),
            MetadataField::CameraTemp => real(metadata.header.camera_temp),
            MetadataField::SetTemp => real(metadata.header.set_temp),
            MetadataField::FocalLength => real(metadata.header.focal_length),
            MetadataField::Airmass => real(metadata.header.airmass),
            MetadataField::PixelSizeX => real(metadata.header.pixel_size_x),
            MetadataField::PixelSizeY => real(metadata.header.pixel_size_y),
            MetadataField::DataMax => real(read_data_max(header)),
            MetadataField::Saturate => real(read_saturate(header)),
            MetadataField::Iso => integer(metadata.header.iso.map(i64::from)),
            MetadataField::XBinning => integer(metadata.header.xbinning.map(i64::from)),
            MetadataField::YBinning => integer(metadata.header.ybinning.map(i64::from)),
            MetadataField::Offset => integer(metadata.header.offset.map(i64::from)),
            MetadataField::StackCount => {
                integer(metadata.header.stack.map(|stack| stack.frame_count as i64))
            }
            MetadataField::LiveTime => real(metadata.header.stack.unwrap().total_exposure_s),
            MetadataField::EndMjd => real(metadata.header.stack.unwrap().end_mjd),
        }
    };
    let set = |header: &mut Header, field: MetadataField, keyword: &str, value: i32| {
        if matches!(
            field,
            MetadataField::Object
                | MetadataField::Instrument
                | MetadataField::Telescope
                | MetadataField::DateObs
                | MetadataField::DateLocal
                | MetadataField::Filter
                | MetadataField::ImageType
        ) {
            header.set(keyword, value.to_string().as_str()).unwrap();
        } else if matches!(
            field,
            MetadataField::Iso
                | MetadataField::XBinning
                | MetadataField::YBinning
                | MetadataField::Offset
                | MetadataField::StackCount
        ) {
            header.set(keyword, i64::from(value)).unwrap();
        } else {
            if matches!(field, MetadataField::LiveTime | MetadataField::EndMjd) {
                header.set("STACKCNT", 2).unwrap();
            }
            header.set(keyword, f64::from(value)).unwrap();
        }
    };
    for field in MetadataField::ALL {
        for (value, &keyword) in (7..).zip(field.keywords()) {
            let mut header = Header::new();
            set(&mut header, field, keyword, value);
            assert_eq!(
                read(&header, field),
                Some(value.to_string()),
                "{field:?} as {keyword}"
            );
        }
        if let [first, second, ..] = field.keywords() {
            let mut header = Header::new();
            set(&mut header, field, second, 2);
            set(&mut header, field, first, 1);
            assert_eq!(
                read(&header, field),
                Some("1".to_owned()),
                "{field:?}: {first} first"
            );
        }
    }

    let mut header = Header::new();
    header.set("EXPOSURE", 30.0).unwrap();
    header.set("TEMPERAT", -10.0).unwrap();
    let metadata = metadata::read(&header, SampleType::U16);
    let mut written = Header::new();
    metadata::write_image(&mut written, &metadata, None).unwrap();
    assert_eq!(written.get_real("EXPTIME").unwrap(), Some(30.0));
    assert_eq!(written.get_real("CCD-TEMP").unwrap(), Some(-10.0));
    assert_eq!(written.get_real("EXPOSURE").unwrap(), None);
}

/// A stack's record is written as `STACKCNT`, `LIVETIME` and `MJD-END` and reads back, an unknown part
/// absent. A file that counts no frames is a single exposure, whatever its `LIVETIME`.
#[test]
fn a_stack_record_round_trips() {
    for (total_exposure_s, end_mjd) in [(Some(181.0), Some(61_041.5)), (None, None)] {
        let stack = StackRecord {
            frame_count: 3,
            total_exposure_s,
            end_mjd,
        };
        let mut metadata = ImageMetadata::default();
        metadata.header.stack = Some(stack);
        let mut header = Header::new();
        metadata::write_image(&mut header, &metadata, None).unwrap();
        assert_eq!(header.get_integer("STACKCNT").unwrap(), Some(3));
        assert_eq!(header.get_real("LIVETIME").unwrap(), total_exposure_s);
        assert_eq!(header.get_real("MJD-END").unwrap(), end_mjd);
        let read = metadata::read(&header, SampleType::F32);
        assert_eq!(read.header.stack, Some(stack));
    }
    let mut single = Header::new();
    single.set("LIVETIME", 60.0).unwrap();
    assert_eq!(metadata::read(&single, SampleType::F32).header.stack, None);
}

/// Each part calibration removed is written as its own logical keyword, and the dark comparison
/// as its reading, its exposure and any difference; each reads back as the same record, and a
/// part not set writes nothing.
#[test]
fn the_calibration_record_round_trips() {
    let unshared = DarkComparison::UNSHARED_TEMPERATURE;
    let differing = DarkComparison {
        exposure_compared: false,
        temperature: Some(TemperatureSource::Camera),
        temperature_difference: Some(TemperatureDifference {
            reading: TemperatureSource::Camera,
            frame: 21.5,
            dark: 23.25,
        }),
    };
    for (calibration, dark, keywords) in [
        (CalibrationState::NONE, None, vec![]),
        (
            CalibrationState::BIAS,
            Some(unshared),
            vec![("LUMDKRD", "NONE")],
        ),
        (
            CalibrationState::THERMAL.union(CalibrationState::FLAT),
            Some(differing),
            vec![("LUMDKRD", "CAMERA"), ("LUMDKDRD", "CAMERA")],
        ),
        (
            CalibrationState::ADDITIVE.union(CalibrationState::FLAT),
            None,
            vec![],
        ),
    ] {
        let mut header = Header::new();
        let metadata = ImageMetadata {
            header: ObservationHeader::default(),
            derived: DerivedFacts::builder()
                .calibration(calibration)
                .dark_comparison(dark)
                .build(),
        };
        metadata::write_image(&mut header, &metadata, None).unwrap();
        for (keyword, set) in [
            ("LUMCALB", calibration.bias),
            ("LUMCALD", calibration.thermal),
            ("LUMCALF", calibration.flat),
        ] {
            assert_eq!(
                header.get_logical(keyword).unwrap(),
                set.then_some(true),
                "{calibration:?}: {keyword}"
            );
        }
        for keyword in ["LUMDKRD", "LUMDKDRD"] {
            let expected = keywords
                .iter()
                .find(|(written, _)| *written == keyword)
                .map(|(_, value)| *value);
            assert_eq!(header.get_text(keyword).unwrap(), expected, "{dark:?}");
        }
        assert_eq!(
            header.get_logical("LUMDKEXP").unwrap(),
            dark.map(|dark| dark.exposure_compared),
            "{dark:?}"
        );
        let read = metadata::read(&header, SampleType::F32);
        assert_eq!(
            (read.derived.calibration(), read.derived.dark_comparison()),
            (calibration, dark)
        );
    }
}

/// Each rule lumos holds a header to is refused as its own case: a white balance stated in part or
/// of a multiplier at zero, and a domain keyword of a value its meaning does not have.
#[test]
fn each_header_rule_is_refused_as_its_own_case() {
    let header = |entries: &[(&str, &str)]| {
        let mut header = Header::new();
        for &(keyword, value) in entries {
            header.set(keyword, value).unwrap();
        }
        header
    };
    let mut partial = Header::new();
    partial.set("LUMWBR", 2.0).unwrap();
    assert_eq!(
        fits_refusal(read_camera_white_balance(&partial).unwrap_err()),
        FitsRefusal::PartialWhiteBalance
    );
    let mut zero = partial.clone();
    for keyword in ["LUMWBG1", "LUMWBB", "LUMWBG2"] {
        zero.set(keyword, 1.0).unwrap();
    }
    assert_eq!(
        read_camera_white_balance(&zero).unwrap(),
        Some([2.0, 1.0, 1.0, 1.0])
    );
    zero.set("LUMWBB", 0.0).unwrap();
    assert_eq!(
        fits_refusal(read_camera_white_balance(&zero).unwrap_err()),
        FitsRefusal::WhiteBalanceRange
    );

    // A record another program may have rewritten is read only where the scaling and the checksums
    // stand, so each case starts from one that holds.
    let recorded = |entries: &[(&str, &str)]| {
        let mut header = header(entries);
        header.set("LUMSCALE", 2.0).unwrap();
        for sum in ["CHECKSUM", "DATASUM"] {
            header.set(sum, "0").unwrap();
        }
        header
    };
    let read = |header: &Header| {
        domain_keywords::read(
            header,
            &FitsMetadata {
                shape: &[1, 1],
                bitpix: Bitpix::F32,
                scaling: Scaling {
                    bscale: 2.0,
                    ..Scaling::IDENTITY
                },
            },
        )
    };
    assert_eq!(
        fits_refusal(read(&recorded(&[("LUMSORIG", "GUESSED")])).unwrap_err()),
        FitsRefusal::ScaleOrigin {
            value: "GUESSED".to_owned()
        }
    );
    let with_pedestal = |state| recorded(&[("LUMSORIG", "DECLARED"), ("LUMPED", state)]);
    assert_eq!(
        fits_refusal(read(&with_pedestal("HALF")).unwrap_err()),
        FitsRefusal::Pedestal {
            value: "HALF".to_owned()
        }
    );
    assert_eq!(
        fits_refusal(read(&with_pedestal("KEPT")).unwrap_err()),
        FitsRefusal::PedestalLevel
    );
    let mut negative = with_pedestal("REMOVED");
    negative.set("LUMQSIG", -1.0).unwrap();
    assert_eq!(
        fits_refusal(read(&negative).unwrap_err()),
        FitsRefusal::KeywordOutOfRange {
            keyword: "LUMQSIG".to_owned()
        }
    );
    negative.set("LUMQSIG", 0.5).unwrap();
    assert_eq!(
        read(&negative).unwrap(),
        Some(DomainRecord {
            scale: Some(RecordedScale {
                scale: 2.0,
                origin: ScaleOrigin::Declared,
            }),
            pedestal: Some(Pedestal::Removed),
            quantization_sigma: Some(0.5),
            saturation_flagged: false,
        })
    );
}

/// `bytes` with the text `from`, once in them, made `to`: a card no writer makes.
fn patched(mut bytes: Vec<u8>, from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes
        .windows(from.len())
        .position(|window| window == from.as_bytes())
        .unwrap();
    bytes[at..at + to.len()].copy_from_slice(to.as_bytes());
    bytes
}

/// A capture program pads `OBJECT` with NULs or lets a TAB in, and the frame is written again with
/// what the header can state of it.
#[test]
fn text_a_header_cannot_state_is_mended_as_it_is_read() {
    let mut header = Header::new();
    header.set("OBJECT", "M31xyz").unwrap();
    let image = Image::from_u16(vec![1, 1], &[7]).unwrap();
    let bytes = fits_bytes(image.view(), Some(&header));
    for (stated, expected) in [
        ("M31\0\0\0", Some("M31")),
        ("M\t31\0\0", Some("M?31")),
        ("\0\0\0\0\0\0", None),
    ] {
        let loaded = load_cfa(
            &patched(bytes.clone(), "M31xyz", stated),
            &LoadCtx::default(),
        )
        .unwrap();
        assert_eq!(loaded.metadata.header.object.as_deref(), expected);
        let mut again = Cursor::new(Vec::new());
        cfa::write(&loaded, &mut again).unwrap();
        let again = load_cfa(again.get_ref(), &LoadCtx::default()).unwrap();
        assert_eq!(again.metadata.header.object.as_deref(), expected);
    }
}

/// A card with nothing after its `=` states nothing: the frame loads with no unit, its rows first to
/// last and its scale assumed, as without the card.
#[test]
fn a_card_of_no_value_is_read_as_absent() {
    let mut header = Header::new();
    header.set("BUNIT", "ADU").unwrap();
    header.set("ROWORDER", "BOTTOM-UP").unwrap();
    header.set("DATAMAX", 65_535.0).unwrap();
    let image = Image::new([1, 1], vec![0.5f32], Scaling::IDENTITY).unwrap();
    let mut bytes = fits_bytes(image.view(), Some(&header));
    for keyword in ["BUNIT   =", "ROWORDER=", "DATAMAX ="] {
        let at = bytes
            .windows(keyword.len())
            .position(|window| window == keyword.as_bytes())
            .unwrap();
        bytes[at + keyword.len()..at + 80].fill(b' ');
    }
    let loaded = load_cfa(&bytes, &LoadCtx::default()).unwrap();
    let derived = &loaded.metadata.derived;
    assert_eq!(derived.row_order(), Some(RowOrder::TopDown));
    let domain = derived.domain().unwrap();
    assert_eq!(domain.unit, None);
    assert_eq!(domain.origin, ScaleOrigin::Assumed);
    assert_eq!(loaded.data().pixels(), [0.5]);
}
