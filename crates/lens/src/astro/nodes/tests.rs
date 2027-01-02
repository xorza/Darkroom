//! The astro library's node shapes, its path types, and the builder
//! nodes' invocation at the input boundary.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use common::{ErrorChain, MutexExt, TempDir, fs};
use imaginarium::{ChannelLayout, PlanarDesc, RasterFormat};
use lumos::{
    AutoStretch, BgMode, CFA_EXTENSIONS, ColorBalance, ColorMode, Denoise, DrizzleScale, ExtractBg,
    Hdr, LinearImage, LocalContrast, NeutralizeBg, OnnxRuntime, OpError, PREVIEW_IMAGE_EXTENSIONS,
    Pixfrac, Scnr, ScnrProtection, SigmaThreshold, SourceProvenance, Stretch, StretchMethod,
    Threshold,
};
use scenarium::internals::func_invoker::FuncInvoker;
use scenarium::{
    ConstValue, DataType, DynamicValue, EnumVariant, FileMode, Func, FuncBehavior, Library,
    LogLevel, OutputDemand,
};

use crate::astro::config::preset::Preset;
use crate::astro::light_set::{LIGHT_SET_DATA_TYPE, LightSet};
use crate::astro::masters::{MASTERS_DATA_TYPE, Masters};
use crate::astro::nodes::astro_library;
use crate::astro::nodes::io::{astro_frame_paths_type, astro_image_path_type};
use crate::astro::nodes::ml_model::MlModelPaths;
use crate::config_node::config_data_type;
use crate::image::nodes::image_library;
use crate::image::{IMAGE_DATA_TYPE, Image};
use crate::test_internals::{
    STARS, default_inputs, frame, invoker, write_calibration, write_light,
};

/// The astro library as the editor composes it, over the image library.
fn library(model_paths: &MlModelPaths) -> Library {
    let mut library = astro_library(model_paths, &OnnxRuntime::default());
    library.merge(image_library());
    library.build()
}

/// The astro library registers the file kinds its ports name: an astro image is every file a
/// preview opens, one at a time, and astro frames are a camera's FITS and RAW, several at a time.
/// Frames lie within the astro image kind, so a frames port feeds a load.
#[test]
fn the_astro_file_ports_name_their_registered_kinds() {
    let library = library(&MlModelPaths::default());
    let kind = |data_type: DataType| {
        let DataType::File { kind, mode } = data_type else {
            panic!("{data_type:?} is a file type");
        };
        let kind = library.file_kind(kind).expect("the kind is registered");
        (kind.name().to_owned(), kind.extensions().to_vec(), mode)
    };
    let extensions = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        kind(astro_image_path_type()),
        (
            "Astro Image".to_owned(),
            extensions(PREVIEW_IMAGE_EXTENSIONS),
            FileMode::Open
        )
    );
    assert_eq!(
        kind(astro_frame_paths_type()),
        (
            "Astro Frames".to_owned(),
            extensions(CFA_EXTENSIONS),
            FileMode::OpenMany
        )
    );
    assert_eq!(library.type_name(astro_frame_paths_type()), "Astro Frames");
    let file_kind = |data_type| match data_type {
        DataType::File { kind, .. } => library.file_kind(kind).unwrap(),
        _ => unreachable!("both are file types"),
    };
    assert!(file_kind(astro_frame_paths_type()).within(file_kind(astro_image_path_type())));
    assert!(!file_kind(astro_image_path_type()).within(file_kind(astro_frame_paths_type())));
    let frames = file_kind(astro_frame_paths_type()).extensions();
    for (extension, taken) in [("fits", true), ("fz", true), ("raf", true), ("png", false)] {
        assert_eq!(
            frames.iter().any(|frame| frame == extension),
            taken,
            "{extension}"
        );
    }
}

/// The node keeps what the decoder stated, in planes for either file: a FITS's header and
/// provenance, and a TIFF's provenance, which states no header.
#[tokio::test]
async fn load_astro_image_keeps_the_decoded_metadata() {
    let dir = TempDir::new("lens-load-astro-image");
    let mut image = LinearImage::from_planar_channels(
        PlanarDesc::new((2, 1), ChannelLayout::Mono),
        [vec![0.25, 0.5]],
    );
    image.metadata.header.object = Some("M31".to_owned());
    let (fits, tiff) = (dir.join("light.fits"), dir.join("light.tiff"));
    image.write_fits(&fits).unwrap();
    image.write_raster(&tiff).unwrap();

    let library = library(&MlModelPaths::default());
    let load = library.by_name("Load Astro Image").unwrap();
    for (path, object, from_fits) in [(&fits, Some("M31"), true), (&tiff, None, false)] {
        let path = path.display().to_string();
        let outputs = run_on(load, &path, []).await.unwrap();
        let loaded = outputs[0].as_custom::<Image>().unwrap();
        assert!(
            matches!(loaded.planar(), Cow::Borrowed(_)),
            "{path:?} decodes to planes"
        );
        let planar = Image::take_planar(outputs[0].clone()).unwrap();
        let metadata = &planar.metadata;
        assert_eq!(metadata.header.object.as_deref(), object, "{path:?}");
        let source = metadata
            .derived
            .provenance()
            .map(|provenance| &provenance.source);
        if from_fits {
            assert!(
                matches!(source, Some(SourceProvenance::Fits(_))),
                "{source:?}"
            );
        } else {
            assert!(
                matches!(
                    source,
                    Some(SourceProvenance::Raster {
                        format: RasterFormat::Tiff,
                        ..
                    })
                ),
                "{source:?}"
            );
        }
    }
}

/// A one-plane floating-point FITS file of `samples`, `width` a row, with the cards `stated` and no
/// other: no `DATAMAX`, as a program that states no scale writes one.
fn fits(width: usize, samples: &[f32], stated: &[&str]) -> Vec<u8> {
    let mut file: Vec<u8> = [
        "SIMPLE  =                    T".to_owned(),
        "BITPIX  =                  -32".to_owned(),
        "NAXIS   =                    2".to_owned(),
        format!("NAXIS1  = {width:>20}"),
        format!("NAXIS2  = {:>20}", samples.len() / width),
    ]
    .into_iter()
    .chain(stated.iter().map(ToString::to_string))
    .chain(["END".to_owned()])
    .flat_map(|card| format!("{card:<80}").into_bytes())
    .collect();
    file.resize(2880, b' ');
    file.extend(samples.iter().flat_map(|sample| sample.to_be_bytes()));
    file.resize(file.len().next_multiple_of(2880), 0);
    file
}

/// What a run of `func` makes of `path`, as one file or as each of three frames, with `picks` in
/// the inputs they name; its error as a report prints it.
async fn run_on(
    func: &Func,
    path: &str,
    picks: impl IntoIterator<Item = (&str, ConstValue)>,
) -> Result<Vec<DynamicValue>, String> {
    let mut inputs = default_inputs(func);
    inputs[0] = match func.name() {
        "Load Astro Image" => ConstValue::FsPath(path.to_owned()),
        _ => ConstValue::FsPaths(vec![path.to_owned(); 3]),
    }
    .into();
    if func.name() == "Build Masters" {
        // Kept nowhere, so each run reads the frames.
        inputs[5] = ConstValue::Bool(false).into();
    }
    for (name, value) in picks {
        let idx = func.inputs().iter().position(|input| input.name == name);
        inputs[idx.unwrap()] = value.into();
    }
    invoker()
        .call(func, inputs)
        .await
        .map_err(|error| ErrorChain::new(&error).to_string())
}

/// A frame whose header names no pattern is refused by each node that loads files where its pixels
/// show one, and opens as mono where Sensor says so. `BAYERPAT = 'TRUE'` states a mosaic of no
/// phase, which Sensor gives.
#[tokio::test]
async fn the_sensor_reads_the_files_that_name_no_pattern() {
    let dir = TempDir::new("lens-sensor");
    // A sky of 0.25, 0.5, 0.5 and 0.375 over a 2 × 2 cell.
    let sky: Vec<f32> = (0..64 * 64)
        .map(|idx| [0.25, 0.5, 0.5, 0.375][idx % 2 + 2 * (idx / 64 % 2)])
        .collect();
    let file = |name: &str, stated: &[&str]| {
        let path = dir.join(name);
        fs::write(&path, fits(64, &sky, stated)).unwrap();
        path.display().to_string()
    };
    let (silent, unphased) = (
        file("silent.fits", &[]),
        file("unphased.fits", &["BAYERPAT= 'TRUE    '"]),
    );
    let sensor = |pick: &str| [("Sensor", ConstValue::Enum(pick.to_owned()))];
    let library = library(&MlModelPaths::default());
    for name in ["Load Astro Image", "Build Masters", "Stack Lights"] {
        let func = library.by_name(name).unwrap();
        let refused = run_on(func, &silent, []).await.unwrap_err();
        assert!(
            refused.contains("names no color pattern"),
            "{name}: {refused}"
        );
        let refused = run_on(func, &unphased, []).await.unwrap_err();
        let advice = "set the sensor to its Bayer pattern";
        assert!(refused.contains(advice), "{name}: {refused}");
    }
    let load = library.by_name("Load Astro Image").unwrap();
    for (path, pick, channels) in [(&silent, "mono", 1), (&unphased, "grbg", 3)] {
        let loaded = run_on(load, path, sensor(pick)).await.unwrap();
        let image = Image::take_planar(loaded[0].clone()).unwrap();
        assert_eq!(image.channel_count(), channels, "{pick}");
    }
}

/// Samples of 0 and 65535 in a file that states no scale are refused by each node that loads files,
/// in words that name the input to set; at 65535 they read 0 and 1. Two pixels hold no stars, so the
/// stack still fails, past its load.
#[tokio::test]
async fn a_full_scale_reads_the_files_that_state_none() {
    let dir = TempDir::new("lens-full-scale");
    let path = dir.join("adu.fits");
    fs::write(&path, fits(2, &[0.0, 65_535.0], &[])).unwrap();
    let path = path.display().to_string();
    let library = library(&MlModelPaths::default());
    let run = async |name: &str, scale: Option<f64>| {
        let picks = scale.map(|scale| ("Full Scale", ConstValue::Float(scale)));
        run_on(library.by_name(name).unwrap(), &path, picks).await
    };
    let refusal = "floating-point samples reach 65535, and the file does not state their full scale; \
                   set Full Scale (65535 for 16-bit data)";
    for name in ["Load Astro Image", "Build Masters", "Stack Lights"] {
        let refused = run(name, None).await.unwrap_err();
        assert!(refused.contains(refusal), "{name}: {refused}");
    }
    let loaded = run("Load Astro Image", Some(65_535.0)).await.unwrap();
    let image = Image::take_planar(loaded[0].clone()).unwrap();
    assert_eq!(image.channel(0).pixels(), [0.0, 1.0]);
    let built = run("Build Masters", Some(65_535.0)).await.unwrap();
    let masters = built[0].required_custom::<Masters>();
    assert_eq!(
        masters.masters.components().count(),
        2,
        "the dark and its defects"
    );
    let stacked = run("Stack Lights", Some(65_535.0)).await.unwrap_err();
    assert!(!stacked.contains("full scale"), "{stacked}");
}

/// Every preset input is one required, wireable input of its detailed config's wire type,
/// holding a pick by default: on the three preset processing nodes and the stacking node's
/// three stages.
#[test]
fn every_preset_input_takes_a_pick_or_its_builders_config() {
    let lib = library(&MlModelPaths::default());
    // (node, input index, input name, builder)
    let cases = [
        ("Auto Stretch", 1, "Method", "Build Stretch Config"),
        ("Extract Background", 1, "Mode", "Build Background Config"),
        ("SCNR", 1, "Protection", "Build SCNR Config"),
        ("Stack Lights", 2, "Detection", "Build Detection Config"),
        (
            "Stack Lights",
            3,
            "Registration",
            "Build Registration Config",
        ),
        ("Stack Lights", 4, "Combine", "Build Combine Config"),
    ];
    for (node, idx, name, builder) in cases {
        let input = &lib.by_name(node).unwrap().inputs()[idx];
        assert_eq!(input.name, name, "{node}");
        assert!(input.required && !input.const_only, "{node} {name}");
        let picks = lib.variants(input.data_type).unwrap();
        assert_eq!(
            input.default_value,
            Some(ConstValue::Enum(picks[0].name.to_string())),
            "{node} {name} starts on its first pick"
        );
        let built = lib.by_name(builder).unwrap();
        assert_eq!(built.outputs()[0].data_type, input.data_type, "{builder}");
    }
}

/// An op of a few plain knobs takes them as inputs after the image, at the op's defaults, with no
/// config builder.
#[test]
fn a_few_knobs_are_the_nodes_own_inputs() {
    let lib = library(&MlModelPaths::default());
    // The labels are the lumos field names title-cased.
    for (node, labels, builder) in [
        (
            "Denoise",
            &["Scales", "K", "Threshold", "Strength"][..],
            "Build Denoise Config",
        ),
        (
            "Color Balance",
            &["Source", "Red", "Green", "Blue"],
            "Build Color Balance Config",
        ),
        ("HDR Compression", &["Scales", "Amount"], "Build HDR Config"),
        (
            "Hyperbolic Stretch",
            &[
                "Strength",
                "Local Intensity",
                "Symmetry Point",
                "Shadow Protection",
                "Highlight Protection",
                "Black Point",
                "Color",
            ],
            "Build Hyperbolic Stretch Config",
        ),
        (
            "Local Contrast",
            &["Tiles", "Clip Limit", "Strength"],
            "Build Local Contrast Config",
        ),
    ] {
        let inputs = &lib.by_name(node).unwrap().inputs()[1..];
        let names: Vec<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
        assert_eq!(names, labels, "{node}");
        assert!(
            inputs.iter().all(|input| input.default_value.is_some()),
            "{node}"
        );
        assert!(lib.by_name(builder).is_none(), "{builder}");
    }

    // The strength each starts at is the op's own default.
    let default = |node: &str, name: &str| {
        lib.by_name(node)
            .unwrap()
            .inputs()
            .iter()
            .find(|input| input.name == name)
            .unwrap()
            .default_value
            .clone()
    };
    assert_eq!(
        default("Denoise", "Strength"),
        Some(ConstValue::Float(f64::from(Denoise::default().strength)))
    );
    assert_eq!(
        default("HDR Compression", "Amount"),
        Some(ConstValue::Float(f64::from(Hdr::default().amount)))
    );
    assert_eq!(
        default("Local Contrast", "Strength"),
        Some(ConstValue::Float(f64::from(
            LocalContrast::default().strength
        )))
    );
}

/// Each input a config's field makes says what it does, and a number with ends holds a constant to
/// them; an enum's variants show their labels.
#[test]
fn a_configs_inputs_carry_its_help_spans_and_labels() {
    let lib = library(&MlModelPaths::default());
    let nodes: Vec<_> = lib
        .iter()
        .filter(|func| func.name().starts_with("Build ") && func.name().ends_with(" Config"))
        .chain(
            [
                "Denoise",
                "HDR Compression",
                "Local Contrast",
                "Color Balance",
                "Hyperbolic Stretch",
            ]
            .map(|name| lib.by_name(name).unwrap()),
        )
        .collect();
    assert_eq!(nodes.len(), 11);
    for func in nodes {
        for input in func.inputs() {
            assert!(
                input
                    .description
                    .as_ref()
                    .is_some_and(|help| !help.is_empty()),
                "{} {}",
                func.name(),
                input.name
            );
        }
    }

    let input = |node: &str, name: &str| {
        let inputs = lib.by_name(node).unwrap().inputs();
        inputs.iter().find(|input| input.name == name).unwrap()
    };
    let admits = |node: &str, name: &str, value: ConstValue| {
        let mut input = input(node, name).clone();
        input.default_value = Some(value);
        lib.admits_default(&input)
    };
    for (strength, admitted) in [(0.0, true), (1.0, true), (1.5, false), (-0.1, false)] {
        assert_eq!(
            admits("Denoise", "Strength", ConstValue::Float(strength)),
            admitted,
            "{strength}"
        );
    }
    for (degree, admitted) in [(0, false), (1, true), (4, true), (5, false)] {
        assert_eq!(
            admits("Build Background Config", "Degree", ConstValue::Int(degree)),
            admitted,
            "{degree}"
        );
    }
    assert!(!admits(
        "Build Background Config",
        "Iterations",
        ConstValue::Int(-1)
    ));

    let DataType::Enum(protection) = input("Build SCNR Config", "Protection").data_type else {
        panic!("a protection is an enum");
    };
    assert_eq!(
        lib.enum_type(protection).unwrap().variants(),
        [
            ("average_neutral", "Average Neutral"),
            ("additive_mask", "Additive Mask"),
            ("maximum_neutral", "Maximum Neutral"),
            ("maximum_mask", "Maximum Mask"),
        ]
        .map(EnumVariant::from)
    );
}

#[tokio::test]
async fn build_background_config_reflects_fields_and_rejects_invalid_values() {
    let lib = library(&MlModelPaths::default());
    // One input per BackgroundConfig field, in struct order, all required.
    let builder = lib.by_name("Build Background Config").unwrap();
    assert_eq!(builder.category(), "Astro");
    let labels: Vec<&str> = builder.inputs().iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Tile Size",
            "Degree",
            "Mode",
            "Reject Above",
            "Reject Below",
            "Iterations",
            "Divide Floor"
        ]
    );
    assert!(builder.inputs().iter().all(|i| i.required));
    assert_eq!(builder.outputs()[0].name, "Config");
    assert_eq!(
        builder.outputs()[0].data_type,
        config_data_type::<ExtractBg>()
    );

    let inputs = default_inputs(builder);
    for (idx, value, refused) in [
        (
            0,
            ConstValue::Int(-1),
            "input 0 must be a whole number of at least 0, got -1",
        ),
        (
            3,
            ConstValue::Float(1e300),
            "input 3 must be a finite number a 32-bit float holds, got 1e300",
        ),
    ] {
        let mut inputs = inputs.clone();
        inputs[idx] = value.into();
        let error = FuncInvoker::default()
            .call(builder, inputs)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), refused);
    }

    // Where the image comes first, a field's input is one further.
    let denoise = lib.by_name("Denoise").unwrap();
    let mut inputs = default_inputs(denoise);
    inputs[1] = ConstValue::Int(-3).into();
    let error = FuncInvoker::default()
        .call(denoise, inputs)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "input 1 must be a whole number of at least 0, got -3"
    );
}

/// Each astro node is registered in the Astro category with its inputs and outputs, every output
/// an image but Build Masters' and Light Set's, and states its picker types, optional sets,
/// defaults and purity.
#[test]
fn astro_nodes_are_registered_with_their_ports() {
    let lib = library(&MlModelPaths::default());
    let rows: [(&str, &[&str], &[&str]); 14] = [
        (
            "Load Astro Image",
            &["Path", "Full Scale", "Sensor"],
            &["Image"],
        ),
        (
            "Build Masters",
            &[
                "Darks",
                "Flats",
                "Bias",
                "Flat Darks",
                "Sigma",
                "Cache",
                "Sensor",
                "Full Scale",
            ],
            &["Masters"],
        ),
        (
            "Light Set",
            &["Lights", "Masters", "Other Nights"],
            &["Light Set"],
        ),
        (
            "Stack Lights",
            &[
                "Lights",
                "Masters",
                "Detection",
                "Registration",
                "Combine",
                "Reference",
                "Sensor",
                "Drizzle Scale",
                "Drop Size",
                "Remove Cosmic Rays",
                "Align To",
                "Framing",
                "Quality Limit",
                "Other Nights",
                "Full Scale",
            ],
            &["Image", "Coverage", "Weight", "Drizzled"],
        ),
        (
            "Hyperbolic Stretch",
            &[
                "Image",
                "Strength",
                "Local Intensity",
                "Symmetry Point",
                "Shadow Protection",
                "Highlight Protection",
                "Black Point",
                "Color",
            ],
            &["Image"],
        ),
        ("Extract Background", &["Image", "Mode"], &["Image"]),
        (
            "Denoise",
            &["Image", "Scales", "K", "Threshold", "Strength"],
            &["Image"],
        ),
        ("SCNR", &["Image", "Protection"], &["Image"]),
        (
            "Color Balance",
            &["Image", "Source", "Red", "Green", "Blue"],
            &["Image"],
        ),
        ("Neutralize Background", &["Image"], &["Image"]),
        (
            "HDR Compression",
            &["Image", "Scales", "Amount"],
            &["Image"],
        ),
        (
            "Local Contrast",
            &["Image", "Tiles", "Clip Limit", "Strength"],
            &["Image"],
        ),
        ("ML Denoise", &["Image", "Model"], &["Image"]),
        (
            "ML Star Removal",
            &["Image", "Model"],
            &["Starless", "Stars"],
        ),
    ];
    for (name, inputs, outputs) in rows {
        let f = lib.by_name(name).unwrap();
        assert_eq!(f.category(), "Astro", "{name}");
        let input_names: Vec<&str> = f.inputs().iter().map(|i| i.name.as_str()).collect();
        assert_eq!(input_names, inputs, "{name} inputs");
        let output_names: Vec<&str> = f.outputs().iter().map(|o| o.name.as_str()).collect();
        assert_eq!(output_names, outputs, "{name} outputs");
        if inputs[0] == "Image" {
            assert_eq!(f.inputs()[0].data_type, IMAGE_DATA_TYPE, "{name}");
            assert!(f.inputs()[0].required, "{name} image required");
        }
        let output_type = match name {
            "Build Masters" => MASTERS_DATA_TYPE,
            "Light Set" => LIGHT_SET_DATA_TYPE,
            _ => IMAGE_DATA_TYPE,
        };
        assert!(
            f.outputs().iter().all(|o| o.data_type == output_type),
            "{name} output types"
        );
    }

    let load = lib.by_name("Load Astro Image").unwrap();
    assert_eq!(load.inputs()[0].data_type, astro_image_path_type());

    // Pure: the digest folds each selected calibration file's identity.
    let masters = lib.by_name("Build Masters").unwrap();
    assert_eq!(masters.behavior(), FuncBehavior::Pure);
    for input in &masters.inputs()[..4] {
        assert!(!input.required, "calibration frame sets are optional");
        assert_eq!(input.data_type, astro_frame_paths_type());
    }
    assert_eq!(masters.inputs()[4].data_type, DataType::Float);
    assert_eq!(
        masters.inputs()[4].default_value,
        Some(ConstValue::Float(f64::from(SigmaThreshold::DEFAULT.get()))),
    );
    assert_eq!(masters.inputs()[5].data_type, DataType::Bool);
    assert_eq!(
        masters.inputs()[5].default_value,
        Some(ConstValue::Bool(true))
    );

    // Pure: the digest folds exactly the selected light files. Masters are optional, and an unset
    // reference picks the sharpest frame with enough stars, with no sentinel standing in for it.
    let stack = lib.by_name("Stack Lights").unwrap();
    assert_eq!(stack.behavior(), FuncBehavior::Pure);
    assert_eq!(stack.inputs()[0].data_type, astro_frame_paths_type());
    assert!(stack.inputs()[0].required, "light frames are required");
    assert_eq!(stack.inputs()[1].data_type, MASTERS_DATA_TYPE);
    assert!(!stack.inputs()[1].required, "masters are optional");
    assert!(!stack.inputs()[5].required);
    assert_eq!(stack.inputs()[5].default_value, None);
    assert_eq!(
        stack.inputs()[7].default_value,
        Some(ConstValue::Float(DrizzleScale::DEFAULT.get()))
    );
    assert_eq!(
        stack.inputs()[8].default_value,
        Some(ConstValue::Float(Pixfrac::DEFAULT.get()))
    );
    // Aligned to one of its lights, on that light's frame, every light kept, one night alone.
    for (idx, data_type) in [
        (10, IMAGE_DATA_TYPE),
        (12, DataType::Float),
        (13, LIGHT_SET_DATA_TYPE),
    ] {
        assert!(!stack.inputs()[idx].required, "input {idx}");
        assert_eq!(stack.inputs()[idx].data_type, data_type, "input {idx}");
        assert_eq!(stack.inputs()[idx].default_value, None, "input {idx}");
    }
    assert_eq!(
        stack.inputs()[11].default_value,
        Some(ConstValue::Enum("reference".to_owned()))
    );

    // No model is set by default, so the model input declares no default; a set one is the
    // default of its node alone.
    let set = library(&MlModelPaths {
        denoise: Some("d.onnx".into()),
        star_removal: None,
    });
    for (name, model) in [("ML Denoise", Some("d.onnx")), ("ML Star Removal", None)] {
        assert_eq!(
            lib.by_name(name).unwrap().inputs()[1].default_value,
            None,
            "{name}"
        );
        let f = set.by_name(name).unwrap();
        let DataType::File { kind, mode } = f.inputs()[1].data_type else {
            panic!("{name}: the model is a file path");
        };
        assert_eq!(mode, FileMode::Open, "{name}");
        assert_eq!(
            lib.file_kind(kind).unwrap().extensions(),
            ["onnx"],
            "{name}"
        );
        assert_eq!(
            f.inputs()[1].default_value,
            model.map(|model| ConstValue::FsPath(model.to_owned())),
            "{name}"
        );
    }
}

/// What a stack of fewer lights than its rejection needs says.
const TOO_FEW_LIGHTS: &str = "Too few lights to reject outliers: the stack is their median, or \
                              their mean where two or fewer reached.";

fn logs(node: &FuncInvoker) -> Vec<(LogLevel, &str)> {
    node.logs()
        .iter()
        .map(|entry| (entry.level, entry.message.as_str()))
        .collect()
}

/// Three mono lights: a field of 12 stars, the same field 3 px right and 2 px down, and a
/// blank. The run says the two are stacked, and one warning names the blank and why registration
/// refused it; no masters are wired, so nothing is said of a calibration. The stack is of the
/// lights' size, and the drizzled image, at the default scale, twice it a side. The node counts each
/// stage of it as its steps; a named reference takes each light through registration as it is
/// prepared, so none is counted for it.
#[tokio::test]
async fn a_run_names_each_light_it_leaves_out() {
    let dir = TempDir::new("lens-stack-log");
    let lights = vec![
        write_light(&dir, "first.fits", &STARS, (0.0, 0.0)),
        write_light(&dir, "blank.fits", &[], (0.0, 0.0)),
        write_light(&dir, "second.fits", &STARS, (3.0, 2.0)),
    ];
    let library = library(&MlModelPaths::default());
    let stack = library.by_name("Stack Lights").unwrap();
    let mut inputs = default_inputs(stack);
    inputs[0] = ConstValue::FsPaths(lights).into();
    inputs[5] = ConstValue::Int(0).into();
    let mut node = invoker();
    let steps = Arc::new(Mutex::new(Vec::new()));
    node.ctx_mut().set_step_sink({
        let steps = Arc::clone(&steps);
        move |_, step| steps.lock_unpoisoned().push(step)
    });
    let outputs = node.call(stack, inputs).await.unwrap();
    let steps = steps.lock_unpoisoned();
    let counts: Vec<_> = steps
        .iter()
        .filter(|step| step.label == "Preparing")
        .map(|step| (step.done, step.total))
        .collect();
    assert_eq!(counts, [(1, 3), (2, 3), (3, 3)]);
    let mut stages: Vec<_> = steps.iter().map(|step| step.label).collect();
    stages.dedup();
    assert_eq!(stages, ["Preparing", "Combining", "Drizzling"]);
    let side = |output: usize| {
        let image = outputs[output].as_custom::<Image>().unwrap();
        image.desc().width()
    };
    assert_eq!([side(0), side(3)], [256, 512]);
    assert_eq!(
        logs(&node),
        [
            (
                LogLevel::Info,
                "Stacked 2 of 3 lights, aligned to first.fits."
            ),
            (
                LogLevel::Warn,
                "Left out of the stack:\nblank.fits: target catalog has 0 stars, and \
                 registration needs 8"
            ),
            (LogLevel::Warn, TOO_FEW_LIGHTS),
        ]
    );
}

/// One light on the node and one on each of two chained light sets, over the box around all: the
/// lights lie at (0, 0), (4, 0) and (0, 6), so the box is 260 × 262. Aligned to an image of
/// 256 × 256, the stack is of its size and the run says so.
#[tokio::test]
async fn a_run_stacks_the_nights_of_its_light_sets() {
    let dir = TempDir::new("lens-stack-nights");
    let night = |name: &str, shift| {
        ConstValue::FsPaths(vec![write_light(&dir, name, &STARS, shift)]).into()
    };
    let library = library(&MlModelPaths::default());
    let set = library.by_name("Light Set").unwrap();
    let mut others = DynamicValue::Unbound;
    for (name, shift) in [("second.fits", (4.0, 0.0)), ("third.fits", (0.0, 6.0))] {
        let inputs = vec![night(name, shift), DynamicValue::Unbound, others];
        let mut outputs = invoker().call(set, inputs).await.unwrap();
        others = outputs.remove(0);
    }
    assert_eq!(
        others.as_custom::<LightSet>().unwrap().to_string(),
        "lights: 2, nights: 2"
    );

    let stack = library.by_name("Stack Lights").unwrap();
    let mut inputs = default_inputs(stack);
    inputs[0] = night("first.fits", (0.0, 0.0));
    inputs[5] = ConstValue::Int(0).into();
    inputs[11] = ConstValue::Enum("union".to_owned()).into();
    inputs[13] = others;
    let mut node = invoker();
    let outputs = node.call(stack, inputs.clone()).await.unwrap();
    let size = |outputs: &[DynamicValue]| {
        let desc = outputs[0].as_custom::<Image>().unwrap().desc();
        (desc.width(), desc.height())
    };
    assert_eq!(size(&outputs), (260, 262));
    assert_eq!(
        logs(&node),
        [
            (
                LogLevel::Info,
                "Stacked 3 of 3 lights, aligned to first.fits."
            ),
            (LogLevel::Warn, TOO_FEW_LIGHTS),
        ]
    );

    let load = library.by_name("Load Astro Image").unwrap();
    let path = dir.join("first.fits").display().to_string();
    inputs[10] = run_on(load, &path, []).await.unwrap().remove(0);
    inputs[5] = DynamicValue::Unbound;
    inputs[11] = ConstValue::Enum("reference".to_owned()).into();
    let mut node = invoker();
    let outputs = node.call(stack, inputs).await.unwrap();
    assert_eq!(size(&outputs), (256, 256));
    assert_eq!(
        logs(&node),
        [
            (
                LogLevel::Info,
                "Stacked 3 of 3 lights, aligned to the image given."
            ),
            (LogLevel::Warn, TOO_FEW_LIGHTS),
        ]
    );
}

/// A `lumos` op under one config.
type FrameOp = Box<dyn Fn(&mut LinearImage) -> Result<(), OpError>>;

/// A node over one frame, a pick or a few knobs from its second input on, and the op it runs.
struct OpCase {
    node: &'static str,
    knobs: Vec<ConstValue>,
    op: FrameOp,
}

/// Each processing node hands its op the config its inputs state: under each of two, the output is
/// the op's own on the same frame, and the two differ.
#[tokio::test]
async fn a_processing_node_runs_its_op_under_its_inputs() {
    fn case(
        node: &'static str,
        knobs: impl Into<Vec<ConstValue>>,
        op: impl Fn(&mut LinearImage) -> Result<(), OpError> + 'static,
    ) -> OpCase {
        OpCase {
            node,
            knobs: knobs.into(),
            op: Box::new(op),
        }
    }
    fn picked<P>(
        node: &'static str,
        pick: P,
        name: &str,
        op: fn(&P::Config, &mut LinearImage) -> Result<(), OpError>,
    ) -> OpCase
    where
        P: Preset,
        P::Config: 'static,
    {
        let config = pick.config();
        case(node, [ConstValue::Enum(name.to_owned())], move |image| {
            op(&config, image)
        })
    }
    let pick = |name: &str| ConstValue::Enum(name.to_owned());
    let denoise = |k: f32, threshold, name: &str, strength: f32| {
        let op = Denoise {
            scales: 3,
            k,
            threshold,
            strength,
        };
        let knobs = [
            ConstValue::Int(3),
            ConstValue::Float(k.into()),
            pick(name),
            ConstValue::Float(strength.into()),
        ];
        case("Denoise", knobs, move |image| op.apply(image))
    };
    let hdr = |scales: u8, amount: f32| {
        let op = Hdr {
            scales: scales.into(),
            amount,
        };
        let knobs = [
            ConstValue::Int(scales.into()),
            ConstValue::Float(amount.into()),
        ];
        case("HDR Compression", knobs, move |image| op.apply(image))
    };
    let contrast = |tiles: u8, clip_limit: f32, strength: f32| {
        let op = LocalContrast {
            tiles: tiles.into(),
            clip_limit,
            strength,
        };
        let knobs = [
            ConstValue::Int(tiles.into()),
            ConstValue::Float(clip_limit.into()),
            ConstValue::Float(strength.into()),
        ];
        case("Local Contrast", knobs, move |image| op.apply(image))
    };
    let balance = |[red, green, blue]: [f32; 3]| {
        let op = ColorBalance::Gains { red, green, blue };
        let gains = [red, green, blue].map(|gain| ConstValue::Float(gain.into()));
        let knobs = [vec![pick("gains")], gains.to_vec()].concat();
        case("Color Balance", knobs, move |image| op.apply(image))
    };
    let hyperbolic = |[strength, local_intensity]: [f32; 2]| {
        let points = [0.05, 0.01, 0.9, 0.02];
        let [
            symmetry_point,
            shadow_protection,
            highlight_protection,
            black_point,
        ] = points;
        let op = Stretch {
            method: StretchMethod::Ghs {
                black_point,
                strength,
                local_intensity,
                symmetry_point,
                shadow_protection,
                highlight_protection,
            },
            color: ColorMode::ColorPreserving,
        };
        let numbers = [&[strength, local_intensity][..], &points].concat();
        let mut knobs: Vec<ConstValue> = numbers
            .into_iter()
            .map(|value| ConstValue::Float(value.into()))
            .collect();
        knobs.push(pick("color_preserving"));
        case("Hyperbolic Stretch", knobs, move |image| op.apply(image))
    };
    let cases = [
        [hyperbolic([3.0, 2.0]), hyperbolic([5.0, -1.0])],
        [
            picked("Auto Stretch", AutoStretch::Asinh, "asinh", Stretch::apply),
            picked("Auto Stretch", AutoStretch::Stf, "stf", Stretch::apply),
        ],
        [
            picked(
                "Extract Background",
                BgMode::Subtract,
                "subtract",
                ExtractBg::apply,
            ),
            picked(
                "Extract Background",
                BgMode::Divide,
                "divide",
                ExtractBg::apply,
            ),
        ],
        [
            picked(
                "SCNR",
                ScnrProtection::AverageNeutral,
                "average_neutral",
                Scnr::apply,
            ),
            picked(
                "SCNR",
                ScnrProtection::MaximumMask,
                "maximum_mask",
                Scnr::apply,
            ),
        ],
        [
            denoise(2.5, Threshold::Soft, "soft", 0.75),
            denoise(1.5, Threshold::Hard, "hard", 0.5),
        ],
        [hdr(4, 0.75), hdr(5, 0.25)],
        [contrast(4, 3.0, 0.75), contrast(6, 2.0, 0.5)],
        [balance([1.25, 1.0, 0.75]), balance([0.75, 1.25, 1.0])],
    ];

    let library = library(&MlModelPaths::default());
    let digest = |image: &Image| {
        let mut hasher = blake3::Hasher::new();
        image.hash_into(&mut hasher);
        hasher.finalize()
    };
    let frame = frame(0.05);
    let run = async |node: &str, knobs: &[ConstValue]| {
        let func = library.by_name(node).unwrap();
        let mut inputs = default_inputs(func);
        inputs[0] = frame.clone();
        assert_eq!(inputs.len(), 1 + knobs.len(), "{node}");
        for (input, knob) in inputs[1..].iter_mut().zip(knobs) {
            *input = knob.into();
        }
        let outputs = invoker().call(func, inputs).await.unwrap();
        digest(outputs[0].required_custom::<Image>())
    };
    let applied = |op: &FrameOp| {
        let mut image = Image::take_planar(frame.clone()).unwrap();
        op(&mut image).unwrap();
        digest(&Image::from(image))
    };
    for pair in cases {
        let mut digests = Vec::new();
        for OpCase { node, knobs, op } in &pair {
            let got = run(node, knobs).await;
            assert_eq!(got, applied(op), "{node} {knobs:?}");
            digests.push(got);
        }
        assert_ne!(digests[0], digests[1], "{}", pair[0].node);
    }
    let neutralized: FrameOp = Box::new(|image| NeutralizeBg.apply(image));
    let got = run("Neutralize Background", &[]).await;
    assert_eq!(got, applied(&neutralized));
    assert_ne!(got, digest(frame.required_custom::<Image>()));
}

/// Hyperbolic Stretch opens on the curve that changes nothing, over a ramp of `[0, 1]`, and refuses
/// a shadow protection above its symmetry point by the setting's name.
#[tokio::test]
async fn hyperbolic_stretch_opens_unchanged_and_names_a_setting_out_of_range() {
    let library = library(&MlModelPaths::default());
    let func = library.by_name("Hyperbolic Stretch").unwrap();
    let ramp: Vec<f32> = (0..=256).map(|step| step as f32 / 256.0).collect();
    let desc = PlanarDesc::new((257, 1), ChannelLayout::Mono);
    let image = Image::from(LinearImage::from_interleaved(desc, ramp.clone()));
    let mut inputs = default_inputs(func);
    inputs[0] = DynamicValue::from_custom(image);
    let outputs = invoker().call(func, inputs.clone()).await.unwrap();
    let kept = Image::take_planar(outputs[0].clone()).unwrap();
    assert_eq!(kept.channel(0).pixels(), ramp);

    (inputs[3], inputs[4]) = (ConstValue::Float(0.5).into(), ConstValue::Float(0.6).into());
    let error = invoker().call(func, inputs).await.unwrap_err();
    let message = ErrorChain::new(&error).to_string();
    assert!(message.contains("shadow_protection"), "{message}");
    assert!(message.contains("symmetry_point"), "{message}");
}

/// Three frames wired to a role make that role's master and no other: a dark at input 0, a flat at
/// 1 with the bias at 2 or the flat-dark at 3, one of which it needs; the flat-dark is spent on it.
/// The one hot pixel each frame has is 1 of 65 536, 0.0015 %.
#[tokio::test]
async fn build_masters_takes_each_role_from_its_own_input() {
    let dir = TempDir::new("lens-build-masters");
    let library = library(&MlModelPaths::default());
    let build = library.by_name("Build Masters").unwrap();
    let frames: Vec<ConstValue> = [("dark", 0.02), ("flat", 0.5), ("bias", 0.01), ("fd", 0.015)]
        .into_iter()
        .map(|(role, level)| {
            let paths = (0..3)
                .map(|idx| {
                    let name = format!("{role}{idx}.fits");
                    write_calibration(&dir, &name, level, role == "flat", 20 + idx)
                })
                .collect();
            ConstValue::FsPaths(paths)
        })
        .collect();
    for (wired, want) in [
        (&[0][..], "dark, defects; 1 defective pixel, 0.002%"),
        (&[1, 2], "flat, bias, defects; 1 defective pixel, 0.002%"),
        (&[2], "bias"),
        (&[1, 3], "flat, defects; 1 defective pixel, 0.002%"),
    ] {
        let mut inputs = default_inputs(build);
        for &idx in wired {
            inputs[idx] = (&frames[idx]).into();
        }
        inputs[5] = ConstValue::Bool(false).into();
        let outputs = invoker().call(build, inputs).await.unwrap();
        let masters = outputs[0].required_custom::<Masters>().to_string();
        assert_eq!(masters, format!("masters: {want}"), "{wired:?}");
    }
}

/// A master that cannot be kept is told to the node, once for the role, and the node still gives
/// it: darks of two folders. In one folder it is kept in silence. That the darks are too few to
/// reject outliers from is told each time, of a master read back from its folder too.
#[tokio::test]
async fn build_masters_warns_of_a_master_it_cannot_keep() {
    let dir = TempDir::new("lens-build-uncached");
    let library = library(&MlModelPaths::default());
    let build = library.by_name("Build Masters").unwrap();
    for folder in ["one", "two"] {
        fs::create_dir(dir.join(folder)).unwrap();
    }
    let write = |name: &str, seed| write_calibration(&dir, name, 0.02, false, seed);
    let darks = [
        write("one/a.fits", 20),
        write("one/b.fits", 21),
        write("two/c.fits", 22),
    ];
    let apart = format!(
        "a master is cached only when its frames share one folder, and '{}' and '{}' do not",
        darks[0], darks[2]
    );
    let too_few = (
        LogLevel::Warn,
        "Too few darks to reject outliers: the stack is their median, or their mean where two or \
         fewer reached.",
    );
    for (frames, warned, kept) in [
        (
            &darks[..],
            &[(LogLevel::Warn, apart.as_str()), too_few][..],
            false,
        ),
        (&darks[..2], &[too_few], true),
        (&darks[..2], &[too_few], true),
    ] {
        let mut inputs = default_inputs(build);
        inputs[0] = ConstValue::FsPaths(frames.to_vec()).into();
        let mut node = invoker();
        let outputs = node.call(build, inputs).await.unwrap();
        assert!(outputs[0].as_custom::<Masters>().is_some());
        assert_eq!(logs(&node), warned);
        assert_eq!(fs::exists(dir.join("one/masters/master_dark.fits")), kept);
    }
}

/// The masters wired to the stack calibrate its lights, and the run says what of the calibration it
/// could not check. An output nothing reads is not made.
#[tokio::test]
async fn a_run_calibrates_with_the_masters_wired_to_it() {
    let dir = TempDir::new("lens-stack-masters");
    let library = library(&MlModelPaths::default());
    let build = library.by_name("Build Masters").unwrap();
    let mut inputs = default_inputs(build);
    let darks = (0..3)
        .map(|idx| write_calibration(&dir, &format!("dark{idx}.fits"), 0.02, false, 20 + idx))
        .collect();
    inputs[0] = ConstValue::FsPaths(darks).into();
    inputs[5] = ConstValue::Bool(false).into();
    let masters = invoker().call(build, inputs).await.unwrap().remove(0);

    let stack = library.by_name("Stack Lights").unwrap();
    let mut inputs = default_inputs(stack);
    let lights = [("a.fits", (0.0, 0.0)), ("b.fits", (3.0, 2.0))]
        .map(|(name, shift)| write_light(&dir, name, &STARS, shift));
    inputs[0] = ConstValue::FsPaths(lights.to_vec()).into();
    inputs[1] = masters;
    inputs[5] = ConstValue::Int(0).into();
    let mut node = invoker();
    let demand = [
        OutputDemand::Produce,
        OutputDemand::Skip,
        OutputDemand::Skip,
        OutputDemand::Skip,
    ];
    let outputs = node.call_demanding(stack, inputs, &demand).await.unwrap();
    assert!(outputs[0].as_custom::<Image>().is_some());
    assert!(
        outputs[1..]
            .iter()
            .all(|output| matches!(output, DynamicValue::Unbound))
    );
    let warned = |how: &str| format!("2 of 2 lights calibrated with {how}.");
    assert_eq!(
        logs(&node),
        [
            (LogLevel::Info, "Stacked 2 of 2 lights, aligned to a.fits."),
            (LogLevel::Warn, TOO_FEW_LIGHTS),
            (
                LogLevel::Warn,
                &warned("a dark whose exposure, or their own, is not stated")
            ),
            (
                LogLevel::Warn,
                &warned("a dark that shares no temperature reading with them")
            ),
            (
                LogLevel::Warn,
                &warned(
                    "a bias or dark whose gain, ISO, offset or binning could not be compared in \
                     full"
                )
            ),
        ]
    );
}
