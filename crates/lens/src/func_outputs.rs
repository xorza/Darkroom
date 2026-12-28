//! Holds the output of every cached func of the crate to its revision: a value kept on disk outlives
//! the code that made it, and nothing in its key says that the code changed but the revision.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use common::{CancelToken, SerdeFormat, TempDir, USize2, env, fs};
use imaginarium::{ColorFormat, InterleavedDesc, InterleavedImage, JpegQuality, RasterFormat};
use lumos::{DecodeConfig, FloatScale, LoadCtx, OnnxRuntime, Pedestal};
use scenarium::{
    ConstValue, DataType, DynamicValue, Func, FuncBehavior, FuncId, InputDecl, Library, Numbered,
};
use serde::{Deserialize, Serialize};

use crate::astro::light_set::LightSet;
use crate::astro::masters::Masters;
use crate::image::{IMAGE_DATA_TYPE, Image};
use crate::test_internals::{
    STARS, default_inputs, frame, invoker, write_calibration, write_light,
};
use crate::{MlModelPaths, astro_library, fs_watch_library, image_library, random_library};

/// The funcs whose output is not held, as each needs a model file this repository does not ship.
/// Whoever changes what one computes raises its revision unasked.
const UNGUARDED: [&str; 2] = ["ML Denoise", "ML Star Removal"];

/// Set to `update`, writes the reference anew where every moved output has its revision raised.
const UPDATE: &str = "LENS_SNAPSHOTS";

/// One func's output, that of every case the fixture below runs it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FuncOutput {
    name: String,
    revision: u32,
    #[serde(with = "common::hex_bytes")]
    output: [u8; 32],
}

type Reference = BTreeMap<FuncId, FuncOutput>;

/// The names whose output moved while its revision did not.
fn unraised<'r>(outputs: &'r Reference, reference: &Reference) -> Vec<&'r str> {
    outputs
        .iter()
        .filter(|(id, now)| {
            reference
                .get(*id)
                .is_some_and(|was| was.revision == now.revision && was.output != now.output)
        })
        .map(|(_, now)| now.name.as_str())
        .collect()
}

/// Every func of the crate, as the editor registers them.
fn library() -> Library {
    let mut library = astro_library(&MlModelPaths::default(), &OnnxRuntime::default());
    library.merge(image_library());
    library.merge(random_library());
    library.merge(fs_watch_library());
    library.build()
}

/// What the funcs run on, fixed: a func whose output moves here computes something else.
#[derive(Debug)]
struct Fixture {
    dir: TempDir,
    /// The synthetic frame, its unit worth 65535 ADU over no pedestal, so an op that leaves its
    /// scale wrong moves its output.
    frame: DynamicValue,
    lights: DynamicValue,
    masters: DynamicValue,
}

impl Fixture {
    async fn new(library: &Library) -> Self {
        let dir = TempDir::new("lens-func-outputs");
        let lights = [
            ("a.fits", (0.0, 0.0)),
            ("b.fits", (3.0, 2.0)),
            ("c.fits", (-2.0, 4.0)),
        ]
        .map(|(name, shift)| write_light(&dir, name, &STARS, shift));
        let mut fixture = Self {
            frame: declared(&dir, frame(0.05)),
            dir,
            lights: ConstValue::FsPaths(lights.to_vec()).into(),
            masters: DynamicValue::Unbound,
        };
        let masters = library.by_name("Build Masters").unwrap();
        let inputs = fixture.base_case(masters);
        fixture.masters = fixture.run(masters, inputs).await.remove(0);
        fixture
    }

    /// The inputs of each case `func` runs on: [`Self::base_case`], one a variant of each enum
    /// input and one over an image with an alpha where it takes an image from memory, and one a
    /// file format where it loads one.
    fn cases(&self, library: &Library, func: &Func) -> Vec<Vec<DynamicValue>> {
        let base = self.base_case(func);
        if func.name() == "Load Image" {
            return RasterFormat::ALL
                .map(|format| vec![self.raster(format)])
                .to_vec();
        }
        let takes_image = |input: &Numbered<InputDecl>| input.data_type == IMAGE_DATA_TYPE;
        if !func.inputs().first().is_some_and(takes_image) {
            return vec![base];
        }
        let mut cases = vec![base.clone()];
        for (idx, input) in func.inputs().iter().enumerate() {
            let DataType::Enum(id) = input.data_type else {
                continue;
            };
            for variant in library.enum_type(id).unwrap().variants() {
                let mut case = base.clone();
                case[idx] = ConstValue::Enum(variant.name.to_string()).into();
                cases.push(case);
            }
        }
        let mut with_alpha = base;
        for (idx, _) in (func.inputs().iter().enumerate()).filter(|(_, input)| takes_image(input)) {
            with_alpha[idx] = with_mixed_alpha(&with_alpha[idx], idx);
        }
        cases.push(with_alpha);
        cases
    }

    /// A file of `format` that holds a small image.
    fn raster(&self, format: RasterFormat) -> DynamicValue {
        let desc = InterleavedDesc::new(USize2::new(16, 8), ColorFormat::RGB_U8);
        let bytes = (0..desc.byte_len())
            .map(|idx| (idx * 37 % 251) as u8)
            .collect();
        let image = InterleavedImage::new_with_data(desc, bytes).unwrap();
        let mut encoded = Cursor::new(Vec::new());
        format
            .encode(&image, JpegQuality::default(), &mut encoded)
            .unwrap();
        let file = self
            .dir
            .join("raster")
            .with_extension(format.extensions()[0]);
        fs::write(&file, encoded.into_inner()).unwrap();
        ConstValue::FsPath(file.display().to_string()).into()
    }

    /// The defaults of `func`, but where one is unset, a file, or leaves an image as it is.
    fn base_case(&self, func: &Func) -> Vec<DynamicValue> {
        let mut inputs = default_inputs(func);
        let float = |value: f64| ConstValue::Float(value).into();
        let path = |name: &str| ConstValue::FsPath(self.dir.join(name).display().to_string());
        let values = match func.name() {
            "Load Astro Image" => vec![path("a.fits").into()],
            "Build Masters" => {
                let frames = |kind: &str, level, vignetted| {
                    let paths = (0..3)
                        .map(|idx| {
                            let name = format!("{kind}{idx}.fits");
                            write_calibration(&self.dir, &name, level, vignetted, 20 + idx)
                        })
                        .collect();
                    ConstValue::FsPaths(paths).into()
                };
                inputs[5] = ConstValue::Bool(false).into();
                vec![
                    frames("dark", 0.02, false),
                    frames("flat", 0.5, true),
                    frames("bias", 0.01, false),
                ]
            }
            "Light Set" | "Stack Lights" => {
                vec![self.lights.clone(), self.masters.clone()]
            }
            "Blend" => {
                let mode = ConstValue::Enum("screen".to_owned()).into();
                vec![self.frame.clone(), frame(0.2), mode, float(0.5)]
            }
            "Brightness / Contrast" => vec![self.frame.clone(), float(0.1), float(1.5)],
            "Transform" => {
                let affine = [1.25, 0.75, 0.3, 2.5, -1.5].map(float);
                [vec![self.frame.clone()], affine.to_vec()].concat()
            }
            "Hyperbolic Stretch" => {
                let knobs = [3.0, 2.0, 0.05, 0.01, 0.9, 0.02].map(float);
                [vec![self.frame.clone()], knobs.to_vec()].concat()
            }
            "Color Balance" => {
                let source = ConstValue::Enum("gains".to_owned()).into();
                let gains = [1.25, 1.0, 0.75].map(float);
                [vec![self.frame.clone(), source], gains.to_vec()].concat()
            }
            _ if func.inputs()[0].data_type == IMAGE_DATA_TYPE => vec![self.frame.clone()],
            _ => Vec::new(),
        };
        for (input, value) in inputs.iter_mut().zip(values) {
            *input = value;
        }
        inputs
    }

    async fn run(&self, func: &Func, inputs: Vec<DynamicValue>) -> Vec<DynamicValue> {
        invoker()
            .call(func, inputs)
            .await
            .unwrap_or_else(|error| panic!("{}: {error:?}", func.name()))
    }

    /// The digest of `outputs`, all that each holds.
    fn digest(&self, outputs: &[DynamicValue]) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        for output in outputs {
            if let Some(image) = output.as_custom::<Image>() {
                image.hash_into(&mut hasher);
            } else if let Some(masters) = output.as_custom::<Masters>() {
                let bundle = self.dir.join("bundle.fits");
                masters.masters.write_bundle(&bundle).unwrap();
                hasher.update(&fs::read(&bundle).unwrap());
            } else if let Some(lights) = output.as_custom::<LightSet>() {
                for night in &lights.nights {
                    for path in &night.paths {
                        let name = Path::new(path).file_name().unwrap();
                        hasher.update(name.as_encoded_bytes());
                    }
                    hasher.update(&[u8::from(night.masters().is_some())]);
                }
            } else {
                // A config, which prints every field.
                hasher.update(output.to_string().as_bytes());
            }
        }
        hasher.finalize().into()
    }
}

/// `image` with an alpha that runs through clear, a quarter, a half and opaque, `offset` pixels on.
fn with_mixed_alpha(image: &DynamicValue, offset: usize) -> DynamicValue {
    let mut image = image
        .required_custom::<Image>()
        .interleaved()
        .convert_to(ColorFormat::RGBA_F32);
    let (pixels, _) = image.bytes_mut().as_chunks_mut::<16>();
    for (idx, pixel) in pixels.iter_mut().enumerate() {
        let alpha: f32 = [0.0, 0.25, 0.5, 1.0][(idx + offset) % 4];
        pixel[12..].copy_from_slice(&alpha.to_ne_bytes());
    }
    DynamicValue::from_custom(Image::from(image))
}

/// `frame` as a file that states no scale holds it, read as normalized from 65535 ADU, with a
/// camera's white balance.
fn declared(dir: &TempDir, frame: DynamicValue) -> DynamicValue {
    let path = dir.join("frame.fits");
    let mut image = Image::take_planar(frame).unwrap();
    image.metadata.header.camera_white_balance = Some([2.0, 1.0, 1.5, 1.0]);
    image.write_fits(&path).unwrap();
    let mut decode = DecodeConfig {
        float_scale: FloatScale::Normalized {
            unit: Some(65_535.0),
        },
        ..DecodeConfig::default()
    };
    decode.fits.pedestal = Pedestal::Removed;
    let image = LoadCtx::new(decode, CancelToken::never())
        .linear(&path)
        .unwrap();
    DynamicValue::from_custom(Image::from(image))
}

/// Every pure func's output is the reference's, or its revision is not. A func with no reference
/// yet, or a raised revision, takes `LENS_SNAPSHOTS=update`, which refuses while an output moved
/// under its old revision; a reference is deleted by hand only where this fixture changed.
#[tokio::test]
async fn a_moved_output_has_its_revision_raised() {
    let library = library();
    let fixture = Fixture::new(&library).await;
    let mut outputs = Reference::new();
    for func in &library {
        if func.behavior() != FuncBehavior::Pure || UNGUARDED.contains(&func.name()) {
            continue;
        }
        let mut hasher = blake3::Hasher::new();
        for case in fixture.cases(&library, func) {
            hasher.update(&fixture.digest(&fixture.run(func, case).await));
        }
        let output = hasher.finalize().into();
        outputs.insert(
            func.id(),
            FuncOutput {
                name: func.name().to_owned(),
                revision: func.revision(),
                output,
            },
        );
    }

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("snapshots/func_outputs.ron");
    let reference: Reference = fs::read(&path).map_or_else(
        |_missing| Reference::new(),
        |bytes| SerdeFormat::Ron.deserialize(&bytes).unwrap(),
    );
    let unraised = unraised(&outputs, &reference);
    assert!(
        unraised.is_empty(),
        "these funcs compute something else: raise the revision of each: {unraised:?}"
    );
    if outputs != reference && env::var_os(UPDATE).is_some_and(|mode| mode == "update") {
        fs::write(&path, SerdeFormat::Ron.serialize(&outputs).unwrap()).unwrap();
        return;
    }
    assert_eq!(
        outputs, reference,
        "with each revision right, {UPDATE}=update writes the reference"
    );
}

/// An output that moved is named only while its revision stands; a func the reference does not hold
/// is not.
#[test]
fn a_moved_output_is_named_until_its_revision_is_raised() {
    let id = FuncId::unique();
    let row = |revision, output| {
        let row = FuncOutput {
            name: "F".to_owned(),
            revision,
            output: [output; 32],
        };
        Reference::from([(id, row)])
    };
    let reference = row(3, 1);
    assert!(unraised(&row(3, 1), &reference).is_empty());
    assert_eq!(unraised(&row(3, 2), &reference), ["F"]);
    assert!(unraised(&row(4, 2), &reference).is_empty());
    assert!(unraised(&row(3, 2), &Reference::new()).is_empty());
}
