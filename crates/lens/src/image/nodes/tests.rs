use std::f64::consts::FRAC_PI_2;
use std::iter;
use std::path::Path;

use common::{Buffer2, ErrorChain, SystemMemory, TempDir, USize2, fs};
use scenarium::internals::func_invoker::FuncInvoker;

use imaginarium::{ColorFormat, InterleavedDesc, InterleavedImage, JpegQuality, PlanarImage};
use scenarium::{ConstValue, DynamicValue, InvokeError, InvokeResult};

use crate::image::format::{AS_IS, CONVERSION_FORMAT_DATATYPE};
use crate::image::nodes::image_library;
use crate::image::{IMAGE_DATA_TYPE, Image};

#[test]
fn enum_defaults_are_exact() {
    let library = image_library().build();
    let convert = library.by_name("Convert").unwrap();
    assert_eq!(convert.inputs()[0].data_type, IMAGE_DATA_TYPE);
    assert_eq!(convert.inputs()[1].data_type, CONVERSION_FORMAT_DATATYPE);
    assert_eq!(
        convert.inputs()[1].default_value,
        Some(ConstValue::Enum("RGB u8".to_string())),
    );

    let save = library.by_name("Save Image").unwrap();
    let names: Vec<&str> = save
        .inputs()
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    assert_eq!(names, ["Image", "Path", "Format", "Quality"]);
    assert_eq!(
        save.inputs()[2].default_value,
        Some(ConstValue::Enum(AS_IS.to_string())),
    );
    assert_eq!(save.inputs()[3].default_value, Some(ConstValue::Int(85)));
    assert_eq!(JpegQuality::default().get(), 85);

    let blend = library.by_name("Blend").unwrap();
    assert_eq!(blend.inputs()[2].name, "Mode");
    assert_eq!(
        blend.inputs()[2].default_value,
        Some(ConstValue::Enum("normal".to_string())),
    );

    for (name, idx) in [("Brightness / Contrast", 3), ("Blend", 4)] {
        let func = library.by_name(name).unwrap();
        assert_eq!(func.inputs()[idx].name, "Clamp", "{name}");
        assert_eq!(
            func.inputs()[idx].default_value,
            Some(ConstValue::Enum("black".to_string())),
            "{name}"
        );
    }
}

#[tokio::test]
async fn load_and_save_round_trip_exact_pixels() {
    let dir = TempDir::new("lens-image-io");
    let path = dir.join("roundtrip.png");
    let desc = InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGB_U8);
    let pixels = vec![10, 20, 30, 40, 50, 60];
    let image = InterleavedImage::new_with_data(desc, pixels.clone()).unwrap();
    let library = image_library().build();

    let mut invoker = FuncInvoker::default();
    invoker
        .call(
            library.by_name("Save Image").unwrap(),
            [
                DynamicValue::from_custom(Image::from(image)),
                ConstValue::FsPath(path.display().to_string()).into(),
                ConstValue::Enum(AS_IS.to_string()).into(),
                ConstValue::Int(85).into(),
            ],
        )
        .await
        .unwrap();
    let outputs = invoker
        .call(
            library.by_name("Load Image").unwrap(),
            [ConstValue::FsPath(path.display().to_string()).into()],
        )
        .await
        .unwrap();
    let loaded = outputs[0].as_custom::<Image>().unwrap();
    let cpu = loaded.interleaved();
    assert_eq!(cpu.desc(), desc);
    assert_eq!(cpu.bytes(), pixels);

    // A planar image saved as another format is interleaved and converted on the way out: RGB
    // f32 planes of 0, 1 and 0.2 store as the bytes 0, 255 and round(0.2 · 255) = 51.
    let planes =
        PlanarImage::new_rgb([0.0, 1.0, 0.2].map(|level| Buffer2::new_filled((2, 1), level)));
    let converted = dir.join("converted.png");
    invoker
        .call(
            library.by_name("Save Image").unwrap(),
            [
                DynamicValue::from_custom(Image::from(planes)),
                ConstValue::FsPath(converted.display().to_string()).into(),
                ConstValue::Enum(ColorFormat::RGB_U8.to_string()).into(),
                ConstValue::Int(85).into(),
            ],
        )
        .await
        .unwrap();
    let outputs = invoker
        .call(
            library.by_name("Load Image").unwrap(),
            [ConstValue::FsPath(converted.display().to_string()).into()],
        )
        .await
        .unwrap();
    let cpu = outputs[0]
        .as_custom::<Image>()
        .unwrap()
        .interleaved()
        .into_owned();
    assert_eq!(cpu.desc(), desc);
    assert_eq!(cpu.bytes(), [0, 255, 51, 0, 255, 51]);

    // A wired quality no JPEG has fails the node and leaves the file that was there; a PNG has no
    // quality, so its save reads none.
    let jpeg = dir.join("quality.jpg");
    fs::write(&jpeg, b"before").unwrap();
    for quality in [0, 101] {
        let mut save = async |path: &Path| {
            let inputs = [
                outputs[0].clone(),
                ConstValue::FsPath(path.display().to_string()).into(),
                ConstValue::Enum(AS_IS.to_string()).into(),
                ConstValue::Int(quality).into(),
            ];
            invoker
                .call(library.by_name("Save Image").unwrap(), inputs)
                .await
        };
        assert_eq!(
            save(&jpeg).await.unwrap_err().to_string(),
            format!("input 3 must be a JPEG quality from 1 to 100, got {quality}")
        );
        let png = dir.join(format!("quality{quality}.png"));
        save(&png).await.unwrap();
        assert_eq!(fs::read(&png).unwrap(), fs::read(&converted).unwrap());
    }
    assert_eq!(fs::read(&jpeg).unwrap(), b"before");
}

/// A TIFF whose header states 2³⁰ × 2³⁰ mono bytes, 2⁶⁰ of them, past the RAM of any machine, is
/// refused for its size before its samples are read.
#[tokio::test]
async fn an_image_past_the_machines_ram_is_refused() {
    let dir = TempDir::new("lens-image-oversized");
    let path = dir.join("oversized.tiff");
    let (short, long) = (3_u16, 4_u16);
    let entries = [
        (256_u16, long, 1_u32 << 30), // width
        (257, long, 1 << 30),         // height
        (258, short, 8),              // bits per sample
        (259, short, 1),              // no compression
        (262, short, 1),              // black is zero
        (273, long, 0),               // strip offset
        (279, long, 1 << 30),         // strip bytes
    ];
    let mut tiff = b"II\x2a\0\x08\0\0\0".to_vec();
    tiff.extend(u16::try_from(entries.len()).unwrap().to_le_bytes());
    for (tag, kind, value) in entries {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend(1_u32.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tiff.extend([0; 4]);
    fs::write(&path, tiff).unwrap();

    let library = image_library().build();
    let refused = FuncInvoker::default()
        .call(
            library.by_name("Load Image").unwrap(),
            [ConstValue::FsPath(path.display().to_string()).into()],
        )
        .await
        .unwrap_err();
    assert_eq!(
        ErrorChain::new(&refused).to_string(),
        format!(
            "the file states {} bytes of samples, past the {} a decode may take",
            1_u64 << 60,
            SystemMemory::total()
        )
    );
}

/// Validate independent wires before the kernel can assert. Alpha must be finite and in `[0, 1]` to
/// avoid extrapolation.
#[tokio::test]
async fn blend_refuses_a_mismatched_destination_and_an_alpha_out_of_range() {
    let library = image_library().build();
    let image = |width, format| {
        DynamicValue::from_custom(Image::from(InterleavedImage::new_zeroed(
            InterleavedDesc::new(USize2::new(width, 2), format),
        )))
    };
    let blend = |source: DynamicValue, destination: DynamicValue, alpha: f64| {
        let inputs = [
            source,
            destination,
            ConstValue::Enum("normal".to_owned()).into(),
            ConstValue::Float(alpha).into(),
            ConstValue::Enum("black".to_owned()).into(),
        ];
        let blend = library.by_name("Blend").unwrap();
        async move { FuncInvoker::default().call(blend, inputs).await }
    };
    let rgb = || image(2, ColorFormat::RGB_U8);

    for (destination, got) in [
        (image(3, ColorFormat::RGB_U8), "3x2 RGB u8, not 2x2 RGB u8"),
        (
            image(2, ColorFormat::RGBA_U8),
            "2x2 RGBA u8, not 2x2 RGB u8",
        ),
    ] {
        assert_eq!(
            blend(rgb(), destination, 0.5)
                .await
                .unwrap_err()
                .to_string(),
            format!("input 1 must be an image with the source's size and format, got {got}")
        );
    }
    for alpha in [-0.1, 1.5, f64::NAN] {
        assert!(
            matches!(
                blend(rgb(), rgb(), alpha).await,
                Err(InvokeError::InvalidInput { idx: 3, .. })
            ),
            "alpha {alpha}"
        );
    }
    for alpha in [0.0, 0.5, 1.0] {
        assert!(blend(rgb(), rgb(), alpha).await.is_ok(), "alpha {alpha}");
    }
}

/// Each image op reads each of its inputs, by numbers no two of which could change places: contrast
/// 2 and brightness 0.125 take 0.25 to 0.5 · (1 − 2) + 0.125 + 0.25 · 2 = 0.125; 0.75 over 0.25 at
/// a quarter is 0.1875 + 0.1875 = 0.375, and 0.25 taken from 0.75 is 0.5.
#[tokio::test]
async fn an_image_op_reads_each_input_in_its_place() {
    let library = image_library().build();
    let image = |value: f32| DynamicValue::from_custom(Image::from(mono_f32(1, vec![value; 3])));
    let float = |value: f64| DynamicValue::from(ConstValue::Float(value));
    let pick = |name: &str| DynamicValue::from(ConstValue::Enum(name.to_owned()));
    for (node, inputs, want) in [
        (
            "Brightness / Contrast",
            vec![image(0.25), float(0.125), float(2.0), pick("black")],
            0.125,
        ),
        (
            "Blend",
            vec![
                image(0.75),
                image(0.25),
                pick("normal"),
                float(0.25),
                pick("black"),
            ],
            0.375,
        ),
        (
            "Blend",
            vec![
                image(0.25),
                image(0.75),
                pick("subtract"),
                float(1.0),
                pick("black"),
            ],
            0.5,
        ),
    ] {
        let outputs = FuncInvoker::default()
            .call(library.by_name(node).unwrap(), inputs)
            .await
            .unwrap();
        assert_eq!(f32_samples(&outputs[0]), [want; 3], "{node}");
    }

    let desc = InterleavedDesc::new((1, 1), ColorFormat::RGB_U8);
    let rgb = InterleavedImage::new_with_data(desc, vec![0, 255, 51]).unwrap();
    for (format, converted, bytes) in [
        ("RGBA u8", ColorFormat::RGBA_U8, &[0, 255, 51, 255][..]),
        (AS_IS, ColorFormat::RGB_U8, &[0, 255, 51]),
    ] {
        let image = DynamicValue::from_custom(Image::from(rgb.clone()));
        let outputs = FuncInvoker::default()
            .call(library.by_name("Convert").unwrap(), [image, pick(format)])
            .await
            .unwrap();
        let image = outputs[0].required_custom::<Image>().interleaved();
        assert_eq!(image.desc().color_format(), converted, "{format}");
        assert_eq!(image.bytes(), bytes, "{format}");
    }
}

/// The lower layer is blended in place where the node alone holds it, and copied where another
/// wire does: 0.25 over 0.75 at a quarter is 0.625 in both, and the held one keeps its 0.75.
#[tokio::test]
async fn blend_leaves_a_destination_held_elsewhere() {
    let library = image_library().build();
    let image = |value: f32| DynamicValue::from_custom(Image::from(mono_f32(1, vec![value; 6])));
    let held = image(0.75);
    for destination in [held.clone(), image(0.75)] {
        let outputs = FuncInvoker::default()
            .call(
                library.by_name("Blend").unwrap(),
                [
                    image(0.25),
                    destination,
                    ConstValue::Enum("normal".to_owned()).into(),
                    ConstValue::Float(0.25).into(),
                    ConstValue::Enum("black".to_owned()).into(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(f32_samples(&outputs[0]), [0.625; 6]);
    }
    assert_eq!(f32_samples(&held), [0.75; 6]);
}

/// A mono `f32` image of `height` rows.
fn mono_f32(height: usize, samples: Vec<f32>) -> InterleavedImage {
    let size = USize2::new(samples.len() / height, height);
    let bytes = samples.into_iter().flat_map(f32::to_ne_bytes).collect();
    InterleavedImage::new_with_data(InterleavedDesc::new(size, ColorFormat::MONO_F32), bytes)
        .unwrap()
}

fn f32_samples(image: &DynamicValue) -> Vec<f32> {
    let image = image.required_custom::<Image>().interleaved();
    let (samples, _) = image.bytes().as_chunks();
    samples.iter().copied().map(f32::from_ne_bytes).collect()
}

/// The Transform node over the scale, the rotation and the shift in `values`.
async fn transform(image: InterleavedImage, values: [f64; 5]) -> InvokeResult<DynamicValue> {
    let library = image_library().build();
    let inputs = iter::once(DynamicValue::from_custom(Image::from(image)))
        .chain(values.map(|value| ConstValue::Float(value).into()))
        .collect::<Vec<_>>();
    let mut outputs = FuncInvoker::default()
        .call(library.by_name("Transform").unwrap(), inputs)
        .await?;
    Ok(outputs.remove(0))
}

/// The image scales and turns about its center and shifts after that, over the rows 10 20 30,
/// 40 50 60, 70 80 90. A quarter turn takes the left column to the top row, bottom end first:
/// 70 40 10, 80 50 20, 90 60 30, and a shift then leaves an empty edge. A third of the size is the
/// middle pixel alone. Twice the size steps half a pixel at a time, and shifted by one it starts
/// between 10 and 40, at 25.
#[tokio::test]
async fn transform_scales_and_turns_about_the_center_then_shifts() {
    let image = || mono_f32(3, (1..=9_u8).map(|idx| f32::from(10 * idx)).collect());
    for (values, want) in [
        (
            [1.0, 1.0, 0.0, 1.0, 0.0],
            [0.0, 10.0, 20.0, 0.0, 40.0, 50.0, 0.0, 70.0, 80.0],
        ),
        (
            [1.0, 1.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0],
        ),
        (
            [1.0, 1.0, FRAC_PI_2, 1.0, 0.0],
            [0.0, 70.0, 40.0, 0.0, 80.0, 50.0, 0.0, 90.0, 60.0],
        ),
        (
            [1.0, 1.0, FRAC_PI_2, 0.0, 1.0],
            [0.0, 0.0, 0.0, 70.0, 40.0, 10.0, 80.0, 50.0, 20.0],
        ),
        (
            [1.0 / 3.0, 1.0 / 3.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0, 50.0, 0.0, 0.0, 0.0, 0.0],
        ),
        (
            [2.0, 2.0, 0.0, 1.0, 0.0],
            [25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0],
        ),
    ] {
        let got = f32_samples(&transform(image(), values).await.unwrap());
        for (got, want) in got.iter().zip(want) {
            // The cosine of π/2 as an `f32` is −4.4e-8 and a third is not exact, so a point is off
            // by some 1e-7 of a pixel, and 90 a pixel is the steepest edge.
            assert!((got - want).abs() < 1e-4, "{values:?}: {got} for {want}");
        }
    }
}

/// A brightness or a contrast that is no number an `f32` holds fails the node on its input; 1e39 is
/// past the largest, 3.4e38.
#[tokio::test]
async fn an_adjustment_refuses_what_is_not_finite() {
    let library = image_library().build();
    for (brightness, contrast, refused) in [
        (0.0, f64::NAN, (2, "NaN")),
        (0.0, f64::INFINITY, (2, "inf")),
        (0.0, 1e39, (2, "1e39")),
        (f64::NEG_INFINITY, 1.0, (1, "-inf")),
    ] {
        let inputs = [
            DynamicValue::from_custom(Image::from(mono_f32(1, vec![0.5]))),
            ConstValue::Float(brightness).into(),
            ConstValue::Float(contrast).into(),
            ConstValue::Enum("black".to_owned()).into(),
        ];
        let error = FuncInvoker::default()
            .call(library.by_name("Brightness / Contrast").unwrap(), inputs)
            .await
            .unwrap_err();
        let (idx, value) = refused;
        assert_eq!(
            error.to_string(),
            format!("input {idx} must be a finite number a 32-bit float holds, got {value}")
        );
    }
}

/// A zero or non-finite scale, and a non-finite rotation or shift, fail the node with an error on
/// the input at fault instead of crashing the worker; the identity runs. A scale of 1e-39 is not
/// zero, and no `f32` holds its inverse. Of two scales the one farther from 1 is at fault, the
/// first where both are as far.
#[tokio::test]
async fn transform_refuses_a_transform_with_no_inverse() {
    let image = || mono_f32(2, vec![0.0; 4]);
    for (values, fault) in [
        ([0.0, 1.0, 0.0, 0.0, 0.0], 1),
        ([1.0, 0.0, 0.0, 0.0, 0.0], 2),
        ([1.0, f64::NAN, 0.0, 0.0, 0.0], 2),
        ([0.0, 1.0, f64::INFINITY, 0.0, 0.0], 3),
        ([1.0, 1.0, 0.0, 0.0, f64::NAN], 5),
        ([1e-39, 1.0, 0.0, 0.0, 0.0], 1),
        ([1.0, 1e-39, 0.0, 0.0, 0.0], 2),
        ([1e-30, 1e-30, 0.0, 0.0, 0.0], 1),
    ] {
        match transform(image(), values).await.unwrap_err() {
            InvokeError::InvalidInput { idx, .. } => assert_eq!(idx, fault, "{values:?}"),
            error => panic!("{values:?}: {error}"),
        }
    }
    let unmoved = transform(image(), [1.0, 1.0, 0.0, 0.0, 0.0]).await;
    assert_eq!(f32_samples(&unmoved.unwrap()), [0.0; 4]);
}
