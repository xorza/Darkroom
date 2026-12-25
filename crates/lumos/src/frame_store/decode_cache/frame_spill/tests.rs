use std::borrow::Cow;
use std::path::Path;

use arrayvec::ArrayVec;
use common::{Buffer2, FileId, FileIdentity, SerdeFormat, TempDir, fs};
use fits_well::image::SampleType;
use imaginarium::{ChannelLayout, PlanarDesc};

use crate::frame::admitted::Admitted;
use crate::frame::capture_conditions::{CaptureConditions, SensorSetting};
use crate::frame::frame_facts::FrameFacts;
use crate::frame::frame_quality::FrameQuality;
use crate::frame::frame_stats::FrameStats;
use crate::frame_store::decode_cache::cache_key::CacheKey;
use crate::frame_store::decode_cache::frame_spill::{
    Commit, FrameSpill, KeptGain, PlaneDigests, SIDECAR_PIN,
};
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_image::{StoredFlags, StoredImage};
use crate::frame_store::stored_plane::{PlaneDigest, StoredPlane};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::flags::flag_counts::FlagCounts;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::gain_key::GainKey;
use crate::image::metadata::bg_split::BgSplit;
use crate::image::metadata::calibration_state::CalibrationState;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::derived_facts::DerivedFacts;
use crate::image::metadata::fits_checksum_provenance::{FitsChecksumProvenance, FitsChecksumState};
use crate::image::metadata::fits_transfer_provenance::{FitsHduProvenance, FitsTransferProvenance};
use crate::image::metadata::image_metadata::ImageMetadata;
use crate::image::metadata::image_provenance::{
    ColorProvenance, DemosaicProvenance, ImageProvenance, RowOrder, SourceProvenance,
};
use crate::image::metadata::mosaic_noise::MosaicNoise;
use crate::image::metadata::observation_header::ObservationHeader;
use crate::image::metadata::sample_domain::{Pedestal, SampleDomain, ScaleOrigin};
use crate::image::metadata::stack_record::StackRecord;
use crate::image::metadata::temperature_difference::TemperatureDifference;
use crate::image::metadata::temperature_source::TemperatureSource;
use crate::io::decoder::decoder_kind::DecoderKind;
use crate::math::statistics;

fn stats(channels: &[(f32, f32)], quantization_sigma: Option<f32>) -> Admitted {
    let stats = FrameStats {
        medians: channels.iter().map(|&(median, _)| median).collect(),
        bg: channels
            .iter()
            .map(|&(_, mad)| statistics::test_internals::mad_to_sigma(mad))
            .map(BgSplit::of_sigma)
            .collect(),
        sky: channels.iter().map(|&(median, _)| median).collect(),
        quantization_sigma,
        electrons_per_unit: Some(2.5),
    };
    let facts = FrameFacts {
        domain: Some(SampleDomain {
            scale: 65535.0,
            origin: ScaleOrigin::Declared,
            pedestal: Pedestal::Kept(2048.0),
            unit: Some("ADU".to_owned()),
        }),
        row_order: Some(RowOrder::BottomUp),
        cfa_type: Some(CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Gbrg))),
        saturation_flagged: true,
        conditions: CaptureConditions {
            exposure_time: Some(300.0),
            ccd_temp: Some(-10.0),
            camera_temp: Some(21.5),
            setting: SensorSetting {
                gain: Some(120.0),
                iso: None,
                offset: Some(30),
                xbinning: Some(1),
                ybinning: Some(1),
            },
        },
        dark_comparison: Some(DarkComparison {
            exposure_compared: true,
            temperature: Some(TemperatureSource::Camera),
            temperature_difference: Some(TemperatureDifference {
                reading: TemperatureSource::Camera,
                frame: 21.5,
                dark: 23.0,
            }),
        }),
        photosite_shares: Some([0.25, 0.5, 0.125]),
    };
    Admitted { stats, facts }
}

fn digests() -> PlaneDigests {
    PlaneDigests {
        channels: vec![PlaneDigest::from_bytes([1; 32])],
        flags: None,
        samples: vec![PlaneDigest::from_bytes([2; 32])],
    }
}

/// Metadata with every field set, every part of its provenance among them.
fn metadata() -> ImageMetadata {
    ImageMetadata {
        header: ObservationHeader {
            object: Some("M 42".to_owned()),
            instrument: Some("ZWO ASI2600MC".to_owned()),
            telescope: Some("RedCat 51".to_owned()),
            date_obs: Some("2026-01-02T03:04:05".to_owned()),
            date_local: Some("2026-01-02T04:04:05".to_owned()),
            exposure_time: Some(300.0),
            iso: Some(800),
            sample_type: Some(SampleType::U16),
            camera_white_balance: Some([2.0, 1.0, 1.5, 1.0]),
            filter: Some("L-eXtreme".to_owned()),
            gain: Some(100.0),
            egain: Some(0.25),
            ccd_temp: Some(-10.0),
            camera_temp: Some(21.5),
            image_type: Some("LIGHT".to_owned()),
            xbinning: Some(1),
            ybinning: Some(2),
            set_temp: Some(-10.0),
            offset: Some(50),
            focal_length: Some(250.0),
            airmass: Some(1.25),
            ra_deg: Some(83.82),
            dec_deg: Some(-5.39),
            pixel_size_x: Some(3.76),
            pixel_size_y: Some(3.76),
            stack: Some(StackRecord {
                frame_count: 12,
                total_exposure_s: Some(3600.0),
                end_mjd: Some(61_042.25),
            }),
        },
        derived: DerivedFacts::builder()
            .provenance(ImageProvenance {
                source: SourceProvenance::Fits(FitsTransferProvenance {
                    bscale: 1.0,
                    bzero: 32768.0,
                    pedestal: 100.0,
                    hdu: FitsHduProvenance {
                        idx: 1,
                        extname: Some("SCI".to_owned()),
                        extver: Some(2),
                    },
                    checksum: FitsChecksumProvenance {
                        datasum: FitsChecksumState::Valid,
                        checksum: FitsChecksumState::Absent,
                    },
                }),
                color: ColorProvenance::SensorCfa,
                clipped: true,
                demosaic: DemosaicProvenance::LumosMarkesteijn {
                    passes: MarkesteijnPasses::Three,
                },
                row_order: RowOrder::BottomUp,
            })
            .domain(SampleDomain {
                scale: 65535.0,
                origin: ScaleOrigin::Declared,
                pedestal: Pedestal::Kept(2048.0),
                unit: Some("ADU".to_owned()),
            })
            .quantization_sigma(Some(4.4e-6))
            .mosaic_noise(Some(MosaicNoise {
                bg: [
                    BgSplit {
                        variance: 1e-4,
                        read_share: 0.25,
                    },
                    BgSplit {
                        variance: 4e-4,
                        read_share: 0.5,
                    },
                    BgSplit {
                        variance: 9e-4,
                        read_share: 0.75,
                    },
                ],
                sky: [0.1, 0.2, 0.3],
                quantization_sigma: Some(4.4e-6),
                photosite_shares: [0.25, 0.5, 0.25],
            }))
            .saturation_flagged(true)
            .calibration(CalibrationState {
                bias: true,
                thermal: true,
                flat: false,
            })
            .dark_comparison(Some(DarkComparison {
                exposure_compared: false,
                temperature: Some(TemperatureSource::Sensor),
                temperature_difference: None,
            }))
            .build(),
    }
}

/// A frame of 4 × 3 mono with no plane, its flags of `flags`, with [`metadata`], as `admitted`.
fn frame(flags: Option<FlagCounts>, admitted: &Admitted) -> StoredFrame {
    StoredFrame {
        image: StoredImage {
            metadata: metadata(),
            desc: PlanarDesc::new((4, 3), ChannelLayout::Mono),
            channels: ArrayVec::new(),
            flags: flags.map(|counts| {
                Box::new(StoredFlags {
                    plane: StoredPlane::Memory(Buffer2::new_default((4, 3))),
                    counts,
                })
            }),
            flat_gain: None,
        },
        samples: None,
        quality: FrameQuality::None,
        admitted: admitted.clone(),
        norm: None,
        median_fwhm: None,
    }
}

/// A key spelled out field by field, so the pin below does not move with `DECODE_VERSION` or
/// the default options.
const fn key(decode_version: u64) -> CacheKey {
    CacheKey {
        source: FileIdentity {
            len: 4,
            mtime_ns: -3,
            file_id: Some(FileId {
                volume: 2049,
                file: 131_077,
            }),
            changed_ns: Some(-2),
        },
        decoder: DecoderKind::Cfa,
        decode_version,
        options: 11,
        sample_limit: 13,
    }
}

/// Bitcode is not self-describing, so a sidecar from another layout would decode into nonsense. A
/// layout change fails this until the pin moves; the sidecar tag derives from the pin.
#[test]
fn sidecar_layout_is_pinned() {
    let mut bytes = Vec::new();
    let admitted = stats(&[(0.5, 0.25), (0.75, 0.125)], Some(2e-5));
    let commit = Commit {
        key: key(7),
        source: b"/data/lights/light_0001.cr2".to_vec(),
        width: 6024,
        height: 4022,
        channels: 1,
        flags: Some(FlagCounts::from_per_bit([1, 2, 3, 4, 5, 6, 7, 8])),
        gain: Some(KeptGain {
            key: GainKey::from_hex(&"5a".repeat(32)).unwrap(),
            channels: 3,
        }),
        digests: PlaneDigests {
            channels: vec![
                PlaneDigest::from_bytes([3; 32]),
                PlaneDigest::from_bytes([5; 32]),
            ],
            flags: Some(PlaneDigest::from_bytes([7; 32])),
            samples: vec![PlaneDigest::from_bytes([9; 32])],
        },
        metadata: Cow::Owned(metadata()),
        stats: Cow::Owned(admitted.stats),
        facts: Cow::Owned(admitted.facts),
    };
    SerdeFormat::Bitcode
        .serialize_into(&commit, &mut bytes)
        .unwrap();
    assert_eq!(
        &blake3::hash(&bytes).to_hex()[..16],
        SIDECAR_PIN,
        "the sidecar layout moved: set SIDECAR_PIN to this digest, which retags every sidecar \
         so a kept cache in the old layout is rebuilt rather than misread"
    );
}

/// A commit reads back exactly as written, and only for its own source under its own key; a
/// record that is missing, corrupt, damaged past its digest, in another layout, or holding a
/// sigma that would poison every weight derived from it reads as nothing to reuse.
#[test]
fn committed_reads_back_only_a_valid_record_under_its_key() {
    let dir = TempDir::new("frame_spill_commit");
    let spill = FrameSpill::named(dir.path(), "frame", key(7));
    let nulls = FlagCounts::of(&[
        QualityFlags::NO_DATA.byte(),
        0,
        QualityFlags::NO_DATA.byte(),
    ]);
    let saturated = FlagCounts::of(&[QualityFlags::SATURATED.byte()]);
    for (stats, flags) in [
        (stats(&[(42.5, 3.25)], Some(2e-5)), Some(nulls)),
        (
            stats(&[(100.0, 1.5), (200.0, 2.5), (300.0, 3.5)], None),
            Some(saturated),
        ),
    ] {
        spill.commit(&frame(flags, &stats), digests()).unwrap();
        let committed = spill.committed().unwrap();
        assert_eq!(committed.decoded.flags, flags);
        assert_eq!(
            committed.decoded.desc,
            PlanarDesc::new((4, 3), ChannelLayout::Mono)
        );
        assert_eq!(
            format!("{:?}", committed.decoded.metadata),
            format!("{:?}", metadata()),
            "every field of the metadata, its flat gain among them, reads back"
        );
        assert_eq!(committed.admitted.stats.medians, stats.stats.medians);
        assert_eq!(
            committed.admitted.stats.quantization_sigma,
            stats.stats.quantization_sigma
        );
        assert_eq!(committed.admitted.facts, stats.facts);
    }
    let other_key = FrameSpill {
        key: key(8),
        ..spill.clone()
    };
    assert!(other_key.committed().is_none(), "another key");
    let clash = FrameSpill {
        source: Path::new("/data/other.fits"),
        ..spill.clone()
    };
    assert!(
        clash.committed().is_none(),
        "another source under the same name"
    );

    let valid = stats(&[(42.5, 3.25)], None);
    for sigma in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
        spill
            .commit(
                &frame(None, &stats(&[(42.5, 3.25)], Some(sigma))),
                digests(),
            )
            .unwrap();
        assert!(spill.committed().is_none(), "a sigma of {sigma}");
    }

    spill.commit(&frame(None, &valid), digests()).unwrap();
    let commit = fs::read(spill.commit_path()).unwrap();
    fs::write(spill.commit_path(), b"bad").unwrap();
    assert!(spill.committed().is_none(), "a corrupt record");

    let mut stale = commit.clone();
    stale[0] ^= 1;
    fs::write(spill.commit_path(), &stale).unwrap();
    assert!(spill.committed().is_none(), "another layout tag");
    fs::write(spill.commit_path(), &commit).unwrap();
    assert!(spill.committed().is_some(), "the record as written");

    // A damaged commit that would still decode reads as absent: one byte of its payload
    // flipped, and the file cut short.
    spill.commit(&frame(None, &valid), digests()).unwrap();
    let commit = fs::read(spill.commit_path()).unwrap();
    let mut flipped = commit.clone();
    *flipped.last_mut().unwrap() ^= 0x10;
    fs::write(spill.commit_path(), &flipped).unwrap();
    assert!(spill.committed().is_none(), "a flipped byte");
    fs::write(spill.commit_path(), &commit[..commit.len() - 1]).unwrap();
    assert!(spill.committed().is_none(), "a short file");
    fs::write(spill.commit_path(), &commit).unwrap();
    assert!(spill.committed().is_some(), "the commit as written");

    spill.commit(&frame(None, &valid), digests()).unwrap();
    fs::remove_file(spill.commit_path()).unwrap();
    assert!(spill.committed().is_none(), "no commit record");

    let blocker = dir.join("not_a_directory");
    fs::write(&blocker, b"file").unwrap();
    let error = FrameSpill::named(&blocker, "frame", key(7))
        .commit(&frame(None, &valid), digests())
        .unwrap_err();
    let expected = blocker.join("frame.commit");
    assert!(matches!(
        error,
        FrameStoreError::WriteFile { path, .. } if path == expected
    ));
}
