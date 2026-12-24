//! Holds the output of every cached func of the crate to its revision: a value kept on disk outlives
//! the code that made it, and nothing in its key says that the code changed but the revision.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use common::{Buffer2, Libm, Rng, SerdeFormat, TempDir, USize2, env, fs};
use imaginarium::{JpegQuality, PlanarImage};
use lumos::{CfaImage, CfaType, ImageMetadata};
use scenarium::{ConstValue, DynamicValue, Func, FuncBehavior, FuncId, Library};
use serde::{Deserialize, Serialize};

use crate::astro::light_set::LightSet;
use crate::astro::masters::Masters;
use crate::image::{IMAGE_DATA_TYPE, Image};
use crate::internals::{STARS, default_inputs, invoker, write_light};
use crate::{MlModelPaths, astro_library, fs_watch_library, image_library, random_library};

/// The funcs whose output is not held, as each needs a model file this repository does not ship.
/// Whoever changes what one computes raises its revision unasked.
const UNGUARDED: [&str; 2] = ["ML Denoise", "ML Star Removal"];

/// Set to `update`, writes the reference anew where every moved output has its revision raised.
const UPDATE: &str = "LENS_SNAPSHOTS";

/// One func's output on the fixture below.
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
    let mut library = astro_library(&MlModelPaths::default());
    library.merge(image_library());
    library.merge(random_library());
    library.merge(fs_watch_library());
    library.build()
}

/// A linear RGB frame of 384 × 384, three of the background's tiles a side: the star field over a
/// sky that slopes to the right, leans green and is noisy, at `level`.
fn frame(level: f32) -> DynamicValue {
    let size = USize2::new(384, 384);
    let mut rng = Rng::seeded(11);
    let stars: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let (x, y) = ((idx % 384) as f32, (idx / 384) as f32);
            STARS
                .iter()
                .map(|&(sx, sy)| (x - sx, y - sy))
                .filter(|(dx, dy)| dx.abs().max(dy.abs()) < 16.0)
                .map(|(dx, dy)| 0.5 * (-(dx * dx + dy * dy) / 4.5).libm_exp())
                .sum()
        })
        .collect();
    let planes = [1.0_f32, 1.25, 0.875].map(|gain| {
        let pixels = stars
            .iter()
            .enumerate()
            .map(|(idx, star)| {
                let slope = (idx % 384) as f32 / 4096.0;
                gain * (level + slope + 0.004 * rng.unit_f32()) + star
            })
            .collect();
        Buffer2::new(size, pixels)
    });
    DynamicValue::from_custom(Image::from(PlanarImage::new_rgb(planes)))
}

/// A mono calibration frame of 256 × 256 under `dir`: `level`, falling off to 0.8 of it at the
/// corners where `vignetted`, noisy by `seed`, with one hot pixel.
fn write_calibration(dir: &TempDir, name: &str, level: f32, vignetted: bool, seed: u64) -> String {
    let size = USize2::new(256, 256);
    let mut rng = Rng::seeded(seed);
    let mut pixels: Vec<f32> = (0..size.pixel_count())
        .map(|idx| {
            let (x, y) = ((idx % 256) as f32 - 128.0, (idx / 256) as f32 - 128.0);
            let falloff = if vignetted {
                0.2 * (x * x + y * y) / 32768.0
            } else {
                0.0
            };
            level * (1.0 - falloff) + 0.002 * rng.unit_f32()
        })
        .collect();
    pixels[77 * 256 + 91] = 0.75;
    let path = dir.join(name);
    CfaImage::from_plane(
        Buffer2::new(size, pixels),
        CfaType::Mono,
        ImageMetadata::default(),
    )
    .write_fits(&path)
    .unwrap();
    path.display().to_string()
}

/// What the funcs run on, fixed: a func whose output moves here computes something else.
#[derive(Debug)]
struct Fixture {
    dir: TempDir,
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
            dir,
            frame: frame(0.05),
            lights: ConstValue::FsPaths(lights.to_vec()).into(),
            masters: DynamicValue::Unbound,
        };
        let masters = library.by_name("Build Masters").unwrap();
        fixture.masters = fixture.run(masters).await.remove(0);
        fixture
    }

    /// The inputs of `func`: its defaults, but where one is unset, a file, or leaves an image as it
    /// is.
    fn inputs(&self, func: &Func) -> Vec<DynamicValue> {
        let mut inputs = default_inputs(func);
        let float = |value: f64| ConstValue::Float(value).into();
        let path = |name: &str| ConstValue::FsPath(self.dir.join(name).display().to_string());
        let values = match func.name() {
            "Load Image" => {
                let desc = imaginarium::InterleavedDesc::new(
                    USize2::new(16, 8),
                    imaginarium::ColorFormat::RGB_U16,
                );
                let bytes = (0..desc.byte_len())
                    .map(|idx| (idx * 37 % 251) as u8)
                    .collect();
                let image = imaginarium::InterleavedImage::new_with_data(desc, bytes).unwrap();
                let file = self.dir.join("raster.png");
                let mut encoded = Cursor::new(Vec::new());
                imaginarium::RasterFormat::Png
                    .encode(&image, JpegQuality::default(), &mut encoded)
                    .unwrap();
                fs::write(&file, encoded.into_inner()).unwrap();
                vec![path("raster.png").into()]
            }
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
                let mode = ConstValue::Enum("Screen".to_owned()).into();
                vec![self.frame.clone(), frame(0.2), mode, float(0.5)]
            }
            "Brightness / Contrast" => vec![self.frame.clone(), float(0.1), float(1.5)],
            "Transform" => {
                let affine = [1.25, 0.75, 0.3, 2.5, -1.5].map(float);
                [vec![self.frame.clone()], affine.to_vec()].concat()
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

    async fn run(&self, func: &Func) -> Vec<DynamicValue> {
        invoker()
            .call(func, self.inputs(func))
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
        let output = fixture.digest(&fixture.run(func).await);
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
