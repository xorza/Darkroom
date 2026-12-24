//! The light sets, and their calibration, registration and stacking.

use std::mem;
use std::path::Path;

use common::ErrorChain;
use lumos::{
    AlignStackConfig, AlignStackConfigError, AlignStackResult, Anchor, CalibratedLights,
    CalibrationMasters, CalibrationReport, CosmicRayConfig, DrizzleConfig, DrizzleSampling,
    DrizzleScale, DropShape, FrameFilter, FrameRegistration, Framing, LightGroup, LinearImage,
    Pixfrac, ProgressMonitor, QualityPlanes, Reference,
};
use scenarium::async_lambda;
use scenarium::{
    DataType, DynamicValue, FloatSpan, Func, FuncId, InputDecl, IntSpan, Invocation, InvokeError,
    InvokeResult, LibraryBuilder, OutputDecl, OutputDemand,
};

use crate::astro::config::full_scale::FullScale;
use crate::astro::config::preset::Preset;
use crate::astro::config::sensor::SensorChoice;
use crate::astro::config::stacking::{CombineMethodChoice, DetectionPreset, RegistrationPreset};
use crate::astro::light_set::{LIGHT_SET_DATA_TYPE, LightSet, Night};
use crate::astro::masters::MASTERS_DATA_TYPE;
use crate::astro::nodes::io::astro_frame_paths_type;
use crate::astro::nodes::runtime;
use crate::choice::Choice;
use crate::image::{IMAGE_DATA_TYPE, Image};

const LIGHT_SET_FUNC_ID: FuncId = FuncId::literal("63d1035a-dc4a-4ac4-9618-b11fc131767c");
const STACK_LIGHTS_FUNC_ID: FuncId = FuncId::literal("b02f5c42-7bda-48f6-81dd-81338efbb126");

/// The input the reference frame index arrives on.
const REFERENCE: usize = 5;

/// The inputs the drizzle's scale and drop size arrive on.
const DRIZZLE_SCALE: usize = 7;
const DROP_SIZE: usize = 8;

/// The input that asks for the cosmic-ray pass.
const COSMIC_RAYS: usize = 9;

/// The inputs the image to align to, the framing, the filter's limit and the other nights arrive
/// on.
const ALIGN_TO: usize = 10;
const FRAMING: usize = 11;
const QUALITY_LIMIT: usize = 12;
const OTHER_NIGHTS: usize = 13;

/// The input the full scale of the lights arrives on.
const FULL_SCALE: usize = 14;

/// The output the drizzled image leaves by.
const DRIZZLED: usize = 3;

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

/// The image the lights are aligned to in place of one of them, `None` when nothing is wired. It
/// and a reference `idx` each name the grid of the stack, so both are refused.
fn align_to(image: DynamicValue, idx: &DynamicValue) -> InvokeResult<Option<LinearImage>> {
    if matches!(image, DynamicValue::Unbound) {
        return Ok(None);
    }
    if !matches!(idx, DynamicValue::Unbound) {
        return Err(InvokeError::invalid_input(
            ALIGN_TO,
            "unset beside a reference",
            format_args!("an image"),
        ));
    }
    Image::take_planar(image).map(Some).map_err(|error| {
        InvokeError::invalid_input(ALIGN_TO, "an image with no side past 2^30 px", error)
    })
}

/// The filter that leaves out a light past `limit`, in σ of the lights' spread, by either of its
/// measures; none when unset.
fn filter(limit: &DynamicValue) -> InvokeResult<Option<FrameFilter>> {
    if matches!(limit, DynamicValue::Unbound) {
        return Ok(None);
    }
    let limit = limit.required_f64();
    if !(limit.is_finite() && limit > 0.0) {
        return Err(InvokeError::invalid_input(
            QUALITY_LIMIT,
            "a finite limit above 0",
            limit,
        ));
    }
    let limit = Some(limit as f32);
    Ok(Some(FrameFilter {
        max_score_deviation: limit,
        max_eccentricity_deviation: limit,
    }))
}

/// The drizzle after the stack, of square drops at the scale and size the node's inputs state;
/// `None` when nothing reads its image.
fn drizzle(
    demand: &[OutputDemand],
    scale: &DynamicValue,
    drop_size: &DynamicValue,
) -> InvokeResult<Option<DrizzleConfig>> {
    if demand[DRIZZLED].is_skip() {
        return Ok(None);
    }
    let (scale, drop_size) = (scale.required_f64(), drop_size.required_f64());
    let sampling = DrizzleSampling::Drops {
        shape: DropShape::Square,
        scale: DrizzleScale::checked(scale).map_err(|_refused| {
            InvokeError::invalid_input(DRIZZLE_SCALE, "a finite scale above 0", scale)
        })?,
        pixfrac: Pixfrac::checked(drop_size).map_err(|_refused| {
            InvokeError::invalid_input(DROP_SIZE, "a share of a pixel in (0, 1]", drop_size)
        })?,
    };
    Ok(Some(DrizzleConfig {
        sampling,
        ..DrizzleConfig::default()
    }))
}

/// What the run did to its lights, in one line: how many are in the stack, and which one the
/// others are aligned to, or that all are to the image `Align To` holds.
fn summary<P: AsRef<Path>>(result: &AlignStackResult, lights: &[P]) -> String {
    let reference = result.reference();
    let aligned_to = match result.lights()[reference].registration {
        FrameRegistration::Reference { .. } => file_name(&lights[reference]),
        FrameRegistration::Registered { .. } | FrameRegistration::Dropped(_) => {
            "the image given".to_owned()
        }
    };
    format!(
        "Stacked {} of {} lights, aligned to {aligned_to}.",
        result.stacked_count(),
        lights.len(),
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
            FrameRegistration::Dropped(reason) => {
                Some(format!("{}: {}", file_name(light), ErrorChain::new(reason)))
            }
            FrameRegistration::Reference { .. } | FrameRegistration::Registered { .. } => None,
        })
        .collect();
    (!lines.is_empty()).then(|| format!("Left out of the stack:\n{}", lines.join("\n")))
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
            LIGHT_SET_FUNC_ID,
            "Light Set",
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                debug_assert_eq!(inputs.len(), 3);
                debug_assert_eq!(outputs.len(), 1);

                let night = Night::of_inputs(mem::take(&mut inputs[0]), &inputs[1]);
                outputs[0] = DynamicValue::from_custom(LightSet::joined(night, &inputs[2]));
                Ok(())
            }),
        )
        .description(
            "Joins light frames with the masters that calibrate them, for a stack of several \
             nights that each have their own.",
        )
        .category("Astro")
        .pure()
        .input(1, lights_input())
        .input(2, masters_input())
        .input(
            3,
            InputDecl::optional("Other Nights", LIGHT_SET_DATA_TYPE)
                .description("A further light set to stack with this one."),
        )
        .output(
            1,
            OutputDecl::new("Light Set", LIGHT_SET_DATA_TYPE)
                .description("The lights with their masters, for Stack Lights' Other Nights."),
        )
        .build(),
    );
    library.add(
        Func::builder(
            STACK_LIGHTS_FUNC_ID,
            "Stack Lights",
            async_lambda!(move |Invocation { ctx, inputs, demand, outputs, .. }| {
                cancel = ctx.cancel_flag(),
                progress = runtime::step_progress(ctx.steps()),
                quality = quality(demand),
            } => {
                debug_assert_eq!(inputs.len(), 15);
                debug_assert_eq!(outputs.len(), 4);

                let night = Night::of_inputs(mem::take(&mut inputs[0]), &inputs[1]);
                let lights = LightSet::joined(night, &inputs[OTHER_NIGHTS]);
                let mut stack = CombineMethodChoice::resolve(&inputs[4]);
                stack.quality = quality;
                let align_to = align_to(mem::take(&mut inputs[ALIGN_TO]), &inputs[REFERENCE])?;
                let reference = reference(&inputs[REFERENCE])?;
                let drizzle = drizzle(demand, &inputs[DRIZZLE_SCALE], &inputs[DROP_SIZE])?;
                let ingest = SensorChoice::of(&inputs[6])
                    .ingest(FullScale::of(FULL_SCALE, &inputs[FULL_SCALE])?);
                let cosmic_ray = inputs[COSMIC_RAYS].required_bool().then(CosmicRayConfig::default);
                let mut config = AlignStackConfig {
                    detection: DetectionPreset::resolve(&inputs[2]),
                    registration: RegistrationPreset::resolve(&inputs[3]),
                    stack,
                    reference,
                    framing: Framing::of(&inputs[FRAMING]),
                    filter: filter(&inputs[QUALITY_LIMIT])?,
                    drizzle,
                    ..AlignStackConfig::default()
                };

                let (result, lights) = runtime::run_cancellable(cancel, move |cancel| {
                    // Refused: its stars as a value of their own, a second thing to wire that
                    // nobody can look at.
                    if let Some(image) = align_to {
                        let anchor = Anchor::of(&image, &config.detection)
                            .map_err(AlignStackConfigError::Detection)?;
                        config.reference = Reference::Anchor(anchor);
                    }
                    let empty = CalibrationMasters::default();
                    let groups: Vec<LightGroup<'_, String>> = lights
                        .nights
                        .iter()
                        .map(|night| LightGroup {
                            paths: &night.paths,
                            masters: night.masters().map_or(&empty, |masters| &masters.masters),
                        })
                        .collect();
                    config.calibrate_align_stack_paths(
                        CalibratedLights {
                            groups: &groups,
                            cosmic_ray: cosmic_ray.as_ref(),
                        },
                        &ingest,
                        ProgressMonitor::new(progress, cancel),
                    )
                    .map(|result| (result, lights))
                })
                .await?;

                let lights: Vec<&String> = lights.paths().collect();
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
                if let Some(drizzled) = result.drizzled {
                    outputs[DRIZZLED] = DynamicValue::from_custom(Image::from(drizzled.image));
                }
                Ok(())
            }),
        )
        .revision(2)
        .description("Calibrates, aligns, and stacks selected light frames into one image.")
        .category("Astro")
        .pure()
        .input(1, lights_input())
        .input(2, masters_input())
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
        .input(7, SensorChoice::input(SensorChoice::DESCRIPTION))
        .input(
            8,
            InputDecl::required("Drizzle Scale", DataType::Float)
                .description(
                    "How many pixels of the drizzled image a light's pixel spans on each side. \
                     Read only when Drizzled is.",
                )
                .default(DrizzleScale::DEFAULT.get())
                .float_span(FloatSpan::between(0.5, 4.0)),
        )
        .input(
            9,
            InputDecl::required("Drop Size", DataType::Float)
                .description(
                    "The side of the drop each pixel is shrunk to, as a share of the pixel. \
                     Smaller is sharper and needs more dithered lights.",
                )
                .default(Pixfrac::DEFAULT.get())
                .float_span(FloatSpan::between(0.1, 1.0)),
        )
        .input(
            10,
            InputDecl::required("Remove Cosmic Rays", DataType::Bool)
                .description(
                    "Repair cosmic rays in each light before it is stacked: for a few lights, \
                     where the stack has too little to tell a hit by. Not for an X-Trans sensor.",
                )
                .default(false),
        )
        .input(
            11,
            InputDecl::optional("Align To", IMAGE_DATA_TYPE).description(
                "An image whose pixel grid the stack takes, in place of a light's: stacks of \
                 several filters aligned to one image lie on each other. Not beside a reference.",
            ),
        )
        .input(
            12,
            Framing::input(
                "What the stack shows: the reference's frame, the largest rectangle every light \
                 covers, or the box around all of them.",
            ),
        )
        .input(
            13,
            InputDecl::optional("Quality Limit", DataType::Float)
                .description(
                    "Leaves out a light whose stars are wider, fewer or more elongated than the \
                     median light's by over this many standard deviations of the lights; 3 is \
                     common. Unset keeps every light. It judges five lights at least.",
                )
                .float_span(FloatSpan::between(1.0, 10.0)),
        )
        .input(
            14,
            InputDecl::optional("Other Nights", LIGHT_SET_DATA_TYPE).description(
                "Lights with masters of their own, from Light Set nodes, stacked with these.",
            ),
        )
        .input(15, FullScale::input())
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
        .output(
            4,
            OutputDecl::new("Drizzled", IMAGE_DATA_TYPE).description(
                "The lights dropped pixel by pixel onto a finer grid, outliers of the stack left \
                 out: a color camera's own photosites, with nothing interpolated between them. For \
                 dithered lights.",
            ),
        )
        .build(),
    );
}

fn lights_input() -> InputDecl {
    InputDecl::required("Lights", astro_frame_paths_type())
        .description("FITS or camera-RAW light frames to stack.")
}

fn masters_input() -> InputDecl {
    InputDecl::optional("Masters", MASTERS_DATA_TYPE)
        .description("Optional calibration masters. Unwired means no calibration.")
}

#[cfg(test)]
mod tests {
    use imaginarium::{ChannelLayout, PlanarDesc};
    use lumos::{
        CalibrationReport, DarkComparison, DrizzleConfig, DrizzleSampling, DrizzleScale, DropShape,
        FrameFilter, LinearImage, Pixfrac, QualityPlanes, Reference, TemperatureSource,
    };
    use scenarium::{DynamicValue, OutputDemand};

    use crate::image::Image;

    use crate::astro::nodes::stacking::{
        align_to, calibration_warnings, drizzle, filter, inferred_mono, quality, reference,
    };

    /// Each ancillary plane is computed exactly when its output has a reader.
    #[test]
    fn the_stack_computes_the_planes_its_readers_demand() {
        use OutputDemand::{Produce, Skip};
        let planes = |demand: [OutputDemand; 4]| {
            let QualityPlanes {
                coverage,
                weight,
                inverse_variance,
                dispersion,
            } = quality(&demand);
            [coverage, weight, inverse_variance || dispersion]
        };
        assert_eq!(planes([Produce, Skip, Skip, Produce]), [false; 3]);
        assert_eq!(planes([Produce, Produce, Skip, Skip]), [true, false, false]);
        assert_eq!(planes([Skip, Skip, Produce, Skip]), [false, true, false]);
        assert_eq!(planes([Produce; 4]), [true, true, false]);
    }

    /// The lights are drizzled exactly when the output has a reader, by square drops of the scale
    /// and the size the inputs state, each refused by its own input outside its range.
    #[test]
    fn the_stack_drizzles_for_a_reader_at_the_scale_and_size_asked() {
        use OutputDemand::{Produce, Skip};
        let asked = |demand, scale: f64, drop_size: f64| {
            drizzle(
                &[Produce, Produce, Produce, demand],
                &DynamicValue::from(scale),
                &DynamicValue::from(drop_size),
            )
            .map_err(|error| error.to_string())
        };
        assert_eq!(asked(Skip, 3.0, 0.5), Ok(None));
        assert_eq!(
            asked(Produce, 3.0, 0.5),
            Ok(Some(DrizzleConfig {
                sampling: DrizzleSampling::Drops {
                    shape: DropShape::Square,
                    scale: DrizzleScale::new(3.0),
                    pixfrac: Pixfrac::new(0.5),
                },
                ..DrizzleConfig::default()
            }))
        );
        assert_eq!(
            asked(Produce, 0.0, 0.5),
            Err("input 7 must be a finite scale above 0, got 0.0".to_owned())
        );
        assert_eq!(
            asked(Produce, 3.0, 1.5),
            Err("input 8 must be a share of a pixel in (0, 1], got 1.5".to_owned())
        );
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

    /// An image to align to is taken where no reference is named, and refused beside one; unset, it
    /// is none.
    #[test]
    fn an_image_to_align_to_takes_the_place_of_a_reference() {
        let desc = PlanarDesc::new((3, 2), ChannelLayout::Mono);
        let image = || {
            DynamicValue::from_custom(Image::from(LinearImage::from_planar_channels(
                desc,
                [vec![0.5; 6]],
            )))
        };
        let unset = || DynamicValue::Unbound;
        assert!(align_to(unset(), &unset()).unwrap().is_none());
        assert!(
            align_to(unset(), &DynamicValue::from(1_i64))
                .unwrap()
                .is_none()
        );
        let taken = align_to(image(), &unset()).unwrap().unwrap();
        assert_eq!(taken.desc(), desc);
        assert_eq!(
            align_to(image(), &DynamicValue::from(1_i64))
                .unwrap_err()
                .to_string(),
            "input 10 must be unset beside a reference, got an image"
        );
    }

    /// The limit reaches both measures; unset keeps every light, and a limit of 0 is refused.
    #[test]
    fn a_quality_limit_filters_by_both_measures() {
        assert_eq!(filter(&DynamicValue::Unbound).unwrap(), None);
        assert_eq!(
            filter(&DynamicValue::from(2.5)).unwrap(),
            Some(FrameFilter {
                max_score_deviation: Some(2.5),
                max_eccentricity_deviation: Some(2.5),
            })
        );
        assert_eq!(
            filter(&DynamicValue::from(0.0)).unwrap_err().to_string(),
            "input 12 must be a finite limit above 0, got 0.0"
        );
    }
}
