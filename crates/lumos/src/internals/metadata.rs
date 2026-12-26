//! The metadata the layout pins of the caches hash.

use fits_well::image::SampleType;

use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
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

/// Metadata with every field set, every part of its provenance among them.
pub fn full() -> ImageMetadata {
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
                row_order: Some(RowOrder::BottomUp),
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
                temperature_difference: Some(TemperatureDifference {
                    reading: TemperatureSource::Sensor,
                    frame: -10.0,
                    dark: -5.0,
                }),
            }))
            .build(),
    }
}

#[cfg(test)]
mod tests {
    use common::SerdeFormat;

    use crate::internals::metadata;

    /// Bitcode writes nothing of what an absent field would hold, so a pin sees a type change alone
    /// where the fixture holds a value.
    #[test]
    fn the_fixture_leaves_nothing_out() {
        let text = SerdeFormat::Ron.serialize(&metadata::full()).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.contains("M 42"));
        assert!(!text.contains("None"), "{text}");
    }
}
