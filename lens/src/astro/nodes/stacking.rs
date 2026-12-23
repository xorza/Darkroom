//! Light-frame calibration, registration, and stacking node.

use std::mem;
use std::path::Path;

use common::ErrorChain;
use lumos::{
    AlignStackConfig, AlignStackResult, CalibratedLights, CalibrationMasters, CalibrationReport,
    FrameRegistration, LinearImage, ProgressMonitor, QualityPlanes, Reference,
};
use scenarium::async_lambda;
use scenarium::{
    DataType, DynamicValue, Func, FuncId, InputDecl, IntSpan, Invocation, InvokeError,
    InvokeResult, LibraryBuilder, OutputDecl, OutputDemand,
};

use crate::astro::config::preset::Preset;
use crate::astro::config::sensor::SensorChoice;
use crate::astro::config::stacking::{CombineMethodChoice, DetectionPreset, RegistrationPreset};
use crate::astro::masters::{MASTERS_DATA_TYPE, Masters};
use crate::astro::nodes::io::astro_frame_paths_type;
use crate::astro::nodes::runtime;
use crate::image::{IMAGE_DATA_TYPE, Image};

const STACK_LIGHTS_FUNC_ID: FuncId = FuncId::literal("b02f5c42-7bda-48f6-81dd-81338efbb126");

/// The input the reference frame index arrives on.
const REFERENCE: usize = 5;

/// The ancillary planes a run computes: coverage and weight for a reader of their outputs; the
/// node outputs neither inverse variance nor dispersion.
const fn quality(demand: &[OutputDemand]) -> QualityPlanes {
    QualityPlanes {
        coverage: !demand[1].is_skip(),
        weight: !demand[2].is_skip(),
        inverse_variance: false,
        dispersion: false,
    }
}

/// The alignment reference: the frame an index names, or, unset, the one [`Reference::Auto`]
/// finds. A negative index names no frame.
fn reference(idx: &DynamicValue) -> InvokeResult<Reference> {
    if matches!(idx, DynamicValue::Unbound) {
        return Ok(Reference::Auto);
    }
    let idx = idx.required_i64();
    usize::try_from(idx)
        .map(Reference::Idx)
        .map_err(|_negative| InvokeError::invalid_input(REFERENCE, "a frame index", idx))
}

/// What the run did to its lights, in one line: how many are in the stack, and which one the
/// others are aligned to.
fn summary<P: AsRef<Path>>(result: &AlignStackResult, lights: &[P]) -> String {
    format!(
        "Stacked {} of {} lights, aligned to {}.",
        result.stacked_count(),
        lights.len(),
        file_name(&lights[result.reference()]),
    )
}

/// One warning that names each light left out of the stack and why, a light a line; `None` when
/// every light is in it.
fn dropped_warning<P: AsRef<Path>>(result: &AlignStackResult, lights: &[P]) -> Option<String> {
    let lines: Vec<String> = result
        .lights()
        .iter()
        .zip(lights)
        .filter_map(|(outcome, light)| match &outcome.registration {
            FrameRegistration::Dropped(error) => {
                Some(format!("{}: {}", file_name(light), ErrorChain::new(error)))
            }
            FrameRegistration::Reference | FrameRegistration::Registered { .. } => None,
        })
        .collect();
    (!lines.is_empty()).then(|| format!("Left out, as they do not align:\n{}", lines.join("\n")))
}

/// A warning for each thing the calibration of `count` lights could not check, or did in a weaker
/// form than asked. A dark scaled by a fit on its hot pixels is neither, and neither is the masters'
/// share of the noise, a measurement, or a light taken as mono, which [`inferred_mono`] states.
fn calibration_warnings(report: &CalibrationReport, count: usize) -> Vec<String> {
    let CalibrationReport {
        unverified_dark_exposures,
        unverified_dark_temperatures,
        unverified_settings,
        filter_differences,
        inferred_mono_lights: _,
        patternless_masters,
        camera_temperature_darks,
        dark_temperature_differences,
        scaled_darks,
        fitted_dark_scales: _,
        flat_dark,
        floored_flat_pixels,
        masters_share: _,
    } = *report;
    let lights = [
        (
            unverified_dark_exposures,
            "a dark whose exposure, or their own, is not stated",
        ),
        (
            unverified_dark_temperatures,
            "a dark that shares no temperature reading with them",
        ),
        (
            unverified_settings,
            "a bias or dark whose gain, ISO, offset or binning could not be compared in full",
        ),
        (filter_differences, "a flat of another filter"),
        (
            patternless_masters,
            "a bias or dark whose files name no color pattern, taken as of the same sensor",
        ),
        (
            camera_temperature_darks,
            "a dark matched on the camera body's temperature, not the sensor's",
        ),
        (
            dark_temperature_differences,
            "a dark of another temperature",
        ),
        (
            scaled_darks,
            "a dark scaled by the exposure ratio, as too few hot pixels were there to fit",
        ),
    ];
    let mut warnings: Vec<String> = lights
        .into_iter()
        .filter(|&(met, _)| met > 0)
        .map(|(met, how)| format!("{met} of {count} lights calibrated with {how}."))
        .collect();
    if let Some(comparison) = flat_dark.filter(|comparison| {
        let unverified = comparison.unverified();
        unverified.exposure || unverified.temperature || comparison.temperature_difference.is_some()
    }) {
        warnings.push(format!("The flat-dark against its flat: {comparison}."));
    }
    if floored_flat_pixels > 0 {
        warnings.push(format!(
            "{floored_flat_pixels} photosites corrected by less than their vignetting asks, as the \
             flat is too dark there."
        ));
    }
    warnings
}

/// What the run took the lights of `count` as whose files name no color pattern; `None` when each
/// names one.
fn inferred_mono(report: &CalibrationReport, count: usize) -> Option<String> {
    let inferred = report.inferred_mono_lights;
    (inferred > 0).then(|| {
        format!("{inferred} of {count} lights name no color pattern and were taken as mono.")
    })
}

fn file_name(path: &impl AsRef<Path>) -> String {
    let path = path.as_ref();
    path.file_name()
        .map_or_else(|| path.display(), |name| Path::new(name).display())
        .to_string()
}

pub(crate) fn register(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            STACK_LIGHTS_FUNC_ID,
            "Stack Lights",
            async_lambda!(move |Invocation { ctx, inputs, demand, outputs, .. }| {
                cancel = ctx.cancel_flag(),
                quality = quality(demand),
            } => {
                debug_assert_eq!(inputs.len(), 7);
                debug_assert_eq!(outputs.len(), 3);

                let lights = mem::take(&mut inputs[0])
                    .into_fs_paths()
                    .unwrap_or_else(|other| other.required_fs_paths().to_vec());
                let masters_value = inputs[1].clone();
                let mut stack = CombineMethodChoice::resolve(&inputs[4]);
                stack.quality = quality;
                let reference = reference(&inputs[REFERENCE])?;
                let ingest = SensorChoice::of(&inputs[6]).ingest();
                let config = AlignStackConfig {
                    detection: DetectionPreset::resolve(&inputs[2]),
                    registration: RegistrationPreset::resolve(&inputs[3]),
                    stack,
                    reference,
                    ..AlignStackConfig::default()
                };

                let (result, lights) = runtime::run_cancellable(cancel, move |cancel| {
                    let empty = CalibrationMasters::default();
                    let masters = masters_value
                        .as_custom::<Masters>()
                        .map_or(&empty, |masters| &masters.masters);
                    config.calibrate_align_stack_paths(
                        CalibratedLights {
                            paths: &lights,
                            masters,
                            cosmic_ray: None,
                        },
                        &ingest,
                        ProgressMonitor::from(cancel),
                    )
                    .map(|result| (result, lights))
                })
                .await?;

                ctx.info(summary(&result, &lights));
                if let Some(dropped) = dropped_warning(&result, &lights) {
                    ctx.warn(dropped);
                }
                if let Some(calibration) = &result.product.report.calibration {
                    if let Some(inferred) = inferred_mono(calibration, lights.len()) {
                        ctx.info(inferred);
                    }
                    for warning in calibration_warnings(calibration, lights.len()) {
                        ctx.warn(warning);
                    }
                }

                let product = result.product;
                let size = product.image.desc().size();
                outputs[0] = DynamicValue::from_custom(Image::from(product.image));
                if quality.coverage {
                    let coverage = product
                        .coverage
                        .expect("the stack produces the coverage it was asked for");
                    outputs[1] = DynamicValue::from_custom(Image::from(coverage.into_image(size)));
                }
                if quality.weight {
                    let weight = product
                        .weight
                        .expect("the stack produces the weight it was asked for");
                    outputs[2] =
                        DynamicValue::from_custom(Image::from(LinearImage::from(weight.map)));
                }
                Ok(())
            }),
        )
        .description("Calibrates, aligns, and stacks selected light frames into one image.")
        .category("Astro")
        .pure()
        .input(
            1,
            InputDecl::required("Lights", astro_frame_paths_type())
                .description("FITS or camera-RAW light frames to stack."),
        )
        .input(
            2,
            InputDecl::optional("Masters", MASTERS_DATA_TYPE)
                .description("Optional calibration masters. Unwired means no calibration."),
        )
        .input(3, DetectionPreset::input("Detection"))
        .input(4, RegistrationPreset::input("Registration"))
        .input(5, CombineMethodChoice::input("Combine"))
        .input(
            6,
            InputDecl::optional("Reference", DataType::Int)
                .description(
                    "Alignment reference frame index; unset picks the sharpest frame that most of \
                     the others align to.",
                )
                .int_span(IntSpan::at_least(0)),
        )
        .input(7, SensorChoice::input())
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Stacked image."),
        )
        .output(
            2,
            OutputDecl::new("Coverage", IMAGE_DATA_TYPE)
                .description("The share of the frames that reached each pixel, from 0 to 1."),
        )
        .output(
            3,
            OutputDecl::new("Weight", IMAGE_DATA_TYPE)
                .description("Per-pixel accumulated weight map."),
        )
        .build(),
    );
}

#[cfg(test)]
mod tests {
    use lumos::{CalibrationReport, DarkComparison, QualityPlanes, Reference, TemperatureSource};
    use scenarium::{DynamicValue, OutputDemand};

    use crate::astro::nodes::stacking::{calibration_warnings, inferred_mono, quality, reference};

    /// Each ancillary plane is computed exactly when its output has a reader.
    #[test]
    fn the_stack_computes_the_planes_its_readers_demand() {
        use OutputDemand::{Produce, Skip};
        let planes = |demand: [OutputDemand; 3]| {
            let QualityPlanes {
                coverage,
                weight,
                inverse_variance,
                dispersion,
            } = quality(&demand);
            [coverage, weight, inverse_variance || dispersion]
        };
        assert_eq!(planes([Produce, Skip, Skip]), [false, false, false]);
        assert_eq!(planes([Produce, Produce, Skip]), [true, false, false]);
        assert_eq!(planes([Skip, Skip, Produce]), [false, true, false]);
        assert_eq!(planes([Produce, Produce, Produce]), [true, true, false]);
    }

    /// Each fact of the calibration that some light met is one warning with its count, in the
    /// report's order, and one no light met is none; a fitted dark scale and a light taken as mono
    /// are no warning at all. A flat-dark warns when a condition was not compared, not when all
    /// were.
    #[test]
    fn a_calibration_warns_of_each_fact_its_lights_met() {
        assert_eq!(
            calibration_warnings(
                &CalibrationReport {
                    fitted_dark_scales: 4,
                    inferred_mono_lights: 4,
                    flat_dark: Some(DarkComparison {
                        exposure_compared: true,
                        temperature: Some(TemperatureSource::Sensor),
                        temperature_difference: None,
                    }),
                    ..CalibrationReport::default()
                },
                4
            ),
            Vec::<String>::new()
        );
        let report = CalibrationReport {
            unverified_dark_exposures: 1,
            unverified_dark_temperatures: 2,
            unverified_settings: 3,
            filter_differences: 4,
            inferred_mono_lights: 10,
            patternless_masters: 2,
            camera_temperature_darks: 5,
            dark_temperature_differences: 6,
            scaled_darks: 7,
            fitted_dark_scales: 8,
            flat_dark: Some(DarkComparison {
                exposure_compared: false,
                temperature: None,
                temperature_difference: None,
            }),
            floored_flat_pixels: 9,
            masters_share: None,
        };
        assert_eq!(
            calibration_warnings(&report, 10),
            [
                "1 of 10 lights calibrated with a dark whose exposure, or their own, is not stated.",
                "2 of 10 lights calibrated with a dark that shares no temperature reading with them.",
                "3 of 10 lights calibrated with a bias or dark whose gain, ISO, offset or binning \
                 could not be compared in full.",
                "4 of 10 lights calibrated with a flat of another filter.",
                "2 of 10 lights calibrated with a bias or dark whose files name no color pattern, \
                 taken as of the same sensor.",
                "5 of 10 lights calibrated with a dark matched on the camera body's temperature, \
                 not the sensor's.",
                "6 of 10 lights calibrated with a dark of another temperature.",
                "7 of 10 lights calibrated with a dark scaled by the exposure ratio, as too few \
                 hot pixels were there to fit.",
                "The flat-dark against its flat: no temperature compared, exposure not compared.",
                "9 photosites corrected by less than their vignetting asks, as the flat is too \
                 dark there.",
            ]
        );
    }

    #[test]
    fn a_run_states_the_lights_it_took_as_mono() {
        let report = |inferred_mono_lights| CalibrationReport {
            inferred_mono_lights,
            ..CalibrationReport::default()
        };
        assert_eq!(inferred_mono(&report(0), 5), None);
        assert_eq!(
            inferred_mono(&report(3), 5).as_deref(),
            Some("3 of 5 lights name no color pattern and were taken as mono.")
        );
    }

    #[test]
    fn an_unset_reference_is_automatic_and_a_negative_one_is_refused() {
        assert!(matches!(
            reference(&DynamicValue::Unbound),
            Ok(Reference::Auto)
        ));
        assert!(matches!(
            reference(&DynamicValue::from(3_i64)),
            Ok(Reference::Idx(3))
        ));
        assert_eq!(
            reference(&DynamicValue::from(-1_i64))
                .unwrap_err()
                .to_string(),
            "input 5 must be a frame index, got -1"
        );
    }
}
