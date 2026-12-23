use std::ptr;

use crate::calibration::calibration_masters::CalibrationMasters;
use crate::calibration::calibration_outcome::{CalibrationOutcome, DarkOutcome};
use crate::calibration::dark_scale::{DarkScale, DarkScaleSource};
use crate::image::cfa::per_color::PerColor;
use crate::image::metadata::dark_comparison::DarkComparison;
use crate::image::metadata::temperature_difference::TemperatureDifference;
use crate::image::metadata::temperature_source::TemperatureSource;
use crate::pipeline::group_masters::GroupMasters;
use crate::stack_product::run_report::CalibrationReport;

/// A dark compared on the exposure as `exposure_compared` says, on the `temperature` reading, and
/// found apart by `difference`.
fn compared(
    exposure_compared: bool,
    temperature: Option<TemperatureSource>,
    difference: Option<TemperatureDifference>,
) -> DarkComparison {
    DarkComparison {
        exposure_compared,
        temperature,
        temperature_difference: difference,
    }
}

/// Five lights: one unverified in exposure, one in temperature and scaled by its exposure, one
/// matched on its camera's temperature, one matched on its sensor's 3 °C off and scaled by a
/// fit, and one whose dark was scaled by 1, which is no scaling. The report counts each fact
/// once per light that met it, two lights taken as mono and one patternless master among them,
/// and carries the bundle's floored flat pixels and flat-dark
/// comparison, here none. The masters' share is the mean over the two lights that state one:
/// (0.25 + 0.75)/2 and (0.5 + 0.25)/2.
#[test]
fn the_report_counts_what_calibration_could_not_check() {
    let sensor = Some(TemperatureSource::Sensor);
    let outcomes = [
        CalibrationOutcome {
            dark: DarkOutcome::AsIs(compared(false, sensor, None)),
            ..CalibrationOutcome::default()
        },
        CalibrationOutcome {
            dark: DarkOutcome::Scaled {
                comparison: compared(true, None, None),
                scale: DarkScale {
                    factor: 2.5,
                    source: DarkScaleSource::Exposure { fit_pixels: 40 },
                },
            },
            settings_compared: true,
            filter_differs: false,
            pattern_inferred: true,
            patternless_master: false,
            masters_share: Some(PerColor::Mosaic([0.25, 0.5, 0.0])),
        },
        CalibrationOutcome {
            dark: DarkOutcome::AsIs(compared(true, Some(TemperatureSource::Camera), None)),
            settings_compared: true,
            filter_differs: true,
            pattern_inferred: true,
            patternless_master: true,
            masters_share: Some(PerColor::Mosaic([0.75, 0.25, 0.0])),
        },
        CalibrationOutcome {
            dark: DarkOutcome::Scaled {
                comparison: compared(
                    true,
                    sensor,
                    Some(TemperatureDifference {
                        reading: TemperatureSource::Sensor,
                        frame: -7.0,
                        dark: -10.0,
                    }),
                ),
                scale: DarkScale {
                    factor: 1.31,
                    source: DarkScaleSource::Fitted {
                        pixels: 400,
                        standard_error: 0.002,
                    },
                },
            },
            settings_compared: true,
            filter_differs: false,
            pattern_inferred: false,
            patternless_master: false,
            masters_share: None,
        },
        CalibrationOutcome {
            dark: DarkOutcome::Scaled {
                comparison: compared(true, sensor, None),
                scale: DarkScale {
                    factor: 1.0,
                    source: DarkScaleSource::Exposure { fit_pixels: 0 },
                },
            },
            settings_compared: true,
            filter_differs: false,
            pattern_inferred: false,
            patternless_master: false,
            masters_share: None,
        },
    ];
    assert_eq!(
        GroupMasters::from_iter([(5, &CalibrationMasters::default())]).report(outcomes),
        CalibrationReport {
            unverified_dark_exposures: 1,
            unverified_dark_temperatures: 1,
            unverified_settings: 1,
            filter_differences: 1,
            inferred_mono_lights: 2,
            patternless_masters: 1,
            camera_temperature_darks: 1,
            dark_temperature_differences: 1,
            scaled_darks: 1,
            fitted_dark_scales: 1,
            flat_dark: None,
            floored_flat_pixels: 0,
            masters_share: Some(PerColor::Mosaic([0.5, 0.375, 0.0])),
        }
    );
}

/// Groups of 2, 0, 1 and 3 lights: lights 0 and 1 are the first's, 2 the third's, 3 to 5 the
/// last's, and the group of none has no light and no part in the report.
#[test]
fn lights_are_numbered_group_after_group() {
    let masters = [(); 4].map(|()| CalibrationMasters::default());
    let groups: GroupMasters<'_> = [2, 0, 1, 3].into_iter().zip(&masters).collect();
    for (idx, group) in [0, 0, 2, 3, 3, 3].into_iter().enumerate() {
        assert!(
            ptr::eq(groups.of(idx), &raw const masters[group]),
            "light {idx}"
        );
    }
    assert_eq!(groups.groups.len(), 3);
}
