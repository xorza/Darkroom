//! In-memory image adjustment, conversion, blending, and transform nodes.

use glam::Vec2;
use imaginarium::{AffineWarp, Blend, BlendMode, Clamp, ColorFormat, ContrastBrightness};
use scenarium::FuncId;
use scenarium::Invocation;
use scenarium::async_lambda;
use scenarium::{ConstValue, DataType, DynamicValue, InvokeError, LibraryBuilder};
use scenarium::{FloatSpan, Func, InputDecl, OutputDecl};

use crate::image::format::{CONVERSION_FORMAT_DATATYPE, ConversionFormat};
use crate::image::nodes::{BLENDMODE_DATATYPE, CLAMP_DATATYPE};
use crate::image::{IMAGE_DATA_TYPE, Image};
use std::mem;

const BRIGHTNESS_CONTRAST_FUNC_ID: FuncId = FuncId::literal("ebe9a4d0-2cb1-4354-b66e-8e7bee7cb860");
const CONVERT_FUNC_ID: FuncId = FuncId::literal("80aa1ee7-3b75-4200-b480-b9db913bd6eb");
const BLEND_FUNC_ID: FuncId = FuncId::literal("975cc74b-8412-4293-b2cb-ef8d41fdd9b3");
const TRANSFORM_FUNC_ID: FuncId = FuncId::literal("c99c2613-a381-4ef1-9fca-b75aa9656cd2");

pub(super) fn register(library: &mut LibraryBuilder) {
    register_brightness(library);
    register_convert(library);
    register_blend(library);
    register_transform(library);
}

fn register_brightness(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            BRIGHTNESS_CONTRAST_FUNC_ID,
            "Brightness / Contrast",
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                debug_assert_eq!(inputs.len(), 4);
                debug_assert_eq!(outputs.len(), 1);
                let value = mem::take(&mut inputs[0]);
                let brightness = inputs[1].required_f64() as f32;
                let contrast = inputs[2].required_f64() as f32;
                let clamp = inputs[3].required_enum_as::<Clamp>();
                let image = adjust_image(
                    ContrastBrightness::new(contrast, brightness).clamp(clamp),
                    value,
                );
                outputs[0] = DynamicValue::from_custom(image);
                Ok(())
            }),
        )
        .description("Adjusts the brightness and contrast of an image.")
        .category("Image")
        .pure()
        .input(
            1,
            InputDecl::required("Image", IMAGE_DATA_TYPE).description("Image to adjust."),
        )
        .input(
            2,
            InputDecl::required("Brightness", DataType::Float)
                .description("Brightness offset. 0 leaves it unchanged.")
                .float_span(FloatSpan::between(-1.0, 1.0))
                .default(0.0),
        )
        .input(
            3,
            InputDecl::required("Contrast", DataType::Float)
                .description("Contrast multiplier. 1 leaves it unchanged.")
                .default(1.0),
        )
        .input(4, clamp_input())
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Adjusted image."),
        )
        .build(),
    );
}

/// The `Clamp` input both color ops take, at [`Clamp::DEFAULT`].
fn clamp_input() -> InputDecl {
    InputDecl::required("Clamp", CLAMP_DATATYPE)
        .default(ConstValue::Enum(Clamp::DEFAULT.name().to_owned()))
        .description(
            "The ends of [0, 1] a float result is held to. An integer image saturates to its \
             range whatever this is.",
        )
}

fn register_convert(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            CONVERT_FUNC_ID,
            "Convert",
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                debug_assert_eq!(inputs.len(), 2);
                debug_assert_eq!(outputs.len(), 1);
                let value = mem::take(&mut inputs[0]);
                let format = inputs[1].required_enum_as::<ConversionFormat>();
                let converted = {
                    let image = value.required_custom::<Image>();
                    format
                        .target(image.desc().color_format())
                        .map(|target| image.interleaved().convert_to(target))
                };
                outputs[0] = match converted {
                    Some(image) => DynamicValue::from_custom(Image::from(image)),
                    None => value,
                };
                Ok(())
            }),
        )
        .description("Converts an image to a different color format.")
        .category("Image")
        .pure()
        .input(
            1,
            InputDecl::required("Image", IMAGE_DATA_TYPE).description("Image to convert."),
        )
        .input(
            2,
            InputDecl::required("Format", CONVERSION_FORMAT_DATATYPE)
                .default(ConstValue::Enum(ColorFormat::RGB_U8.name().to_string()))
                .description("Target color format."),
        )
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Converted image."),
        )
        .build(),
    );
}

fn register_blend(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            BLEND_FUNC_ID,
            "Blend",
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                debug_assert_eq!(inputs.len(), 5);
                debug_assert_eq!(outputs.len(), 1);
                let source = inputs[0].required_custom::<Image>();
                let destination = inputs[1].required_custom::<Image>();
                let mode = inputs[2].required_enum_as::<BlendMode>();
                let alpha = inputs[3].required_f64() as f32;
                let clamp = inputs[4].required_enum_as::<Clamp>();
                // Past [0, 1] the mix extrapolates beyond both images.
                if !(0.0..=1.0).contains(&alpha) {
                    return Err(InvokeError::invalid_input(3, "an alpha in [0, 1]", alpha));
                }
                // Two independent wires: a different size or format is the user's graph, not a
                // broken invariant, and the blend kernel asserts on it.
                if destination.desc() != source.desc() {
                    return Err(InvokeError::invalid_input(
                        1,
                        "an image with the source's size and format",
                        destination.desc(),
                    ));
                }
                let mut blended = Image::take_interleaved(mem::take(&mut inputs[1]));
                Blend::new(mode, alpha).clamp(clamp).apply_cpu(
                    &inputs[0].required_custom::<Image>().interleaved(),
                    &mut blended,
                );
                outputs[0] = DynamicValue::from_custom(Image::from(blended));
                Ok(())
            }),
        )
        .description("Blends two images using the selected blend mode.")
        .category("Image")
        .pure()
        .input(
            1,
            InputDecl::required("Source", IMAGE_DATA_TYPE)
                .description("Top image (the blend source)."),
        )
        .input(
            2,
            InputDecl::required("Destination", IMAGE_DATA_TYPE)
                .description("Bottom image (the blend backdrop)."),
        )
        .input(
            3,
            InputDecl::required("Mode", BLENDMODE_DATATYPE)
                .default(ConstValue::Enum(BlendMode::default().name().to_owned()))
                .description("Blend mode."),
        )
        .input(
            4,
            InputDecl::required("Alpha", DataType::Float)
                .description("Blend strength. 1 is full source.")
                .float_span(FloatSpan::between(0.0, 1.0))
                .default(1.0),
        )
        .input(5, clamp_input())
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Blended image."),
        )
        .build(),
    );
}

fn register_transform(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            TRANSFORM_FUNC_ID,
            "Transform",
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                debug_assert_eq!(inputs.len(), 6);
                debug_assert_eq!(outputs.len(), 1);
                let image = inputs[0].required_custom::<Image>();
                let scalar = |idx: usize| inputs[idx].required_f64() as f32;
                let center = Vec2::new(
                    image.desc().size().width as f32 / 2.0,
                    image.desc().size().height as f32 / 2.0,
                );
                let scale = Vec2::new(scalar(1), scalar(2));
                let warp = AffineWarp::new()
                    .scale_around(scale, center)
                    .rotate_around(scalar(3), center)
                    .translate(Vec2::new(scalar(4), scalar(5)));
                if !warp.is_invertible() {
                    // The input at fault: one that is no number, else a scale of zero, else a scale
                    // whose inverse no `f32` holds.
                    let idx = (1..6)
                        .find(|&idx| !scalar(idx).is_finite())
                        .or_else(|| (1..3).find(|&idx| scalar(idx) == 0.0))
                        .unwrap_or(1);
                    return Err(InvokeError::invalid_input(
                        idx,
                        "a value that makes an invertible transform",
                        scalar(idx),
                    ));
                }
                let mut output = imaginarium::InterleavedImage::new_zeroed(image.desc());
                warp.apply_cpu(&image.interleaved(), &mut output);
                outputs[0] = DynamicValue::from_custom(Image::from(output));
                Ok(())
            }),
        )
        .description("Scales, then rotates, then translates an image.")
        .category("Image")
        .pure()
        .revision(1)
        .input(
            1,
            InputDecl::required("Image", IMAGE_DATA_TYPE).description("Image to transform."),
        )
        .input(
            2,
            InputDecl::required("Scale X", DataType::Float)
                .description(
                    "Horizontal scale factor, about the image center. 1 leaves width unchanged.",
                )
                .default(1.0),
        )
        .input(
            3,
            InputDecl::required("Scale Y", DataType::Float)
                .description(
                    "Vertical scale factor, about the image center. 1 leaves height unchanged.",
                )
                .default(1.0),
        )
        .input(
            4,
            InputDecl::required("Rotation", DataType::Float)
                .description("Rotation in radians, about the image center.")
                .default(0.0),
        )
        .input(
            5,
            InputDecl::required("Translate X", DataType::Float)
                .description("Horizontal shift in pixels, after the scale and rotation.")
                .default(0.0),
        )
        .input(
            6,
            InputDecl::required("Translate Y", DataType::Float)
                .description("Vertical shift in pixels, after the scale and rotation.")
                .default(0.0),
        )
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Transformed image."),
        )
        .build(),
    );
}

fn adjust_image(op: ContrastBrightness, value: DynamicValue) -> Image {
    // Works in place: only a value still shared with other consumers is copied first.
    let mut image = Image::take_interleaved(value);
    op.apply_cpu(&mut image);
    Image::from(image)
}

#[cfg(test)]
mod tests {
    use common::USize2;
    use imaginarium::{ColorFormat, ContrastBrightness};
    use scenarium::DynamicValue;

    use crate::image::Image;
    use crate::image::nodes::processing::adjust_image;

    #[test]
    fn adjust_image_runs_in_place_only_for_unique_cpu_inputs() {
        let desc = imaginarium::InterleavedDesc::new(USize2::new(9, 4), ColorFormat::RGBA_U8);
        let op = ContrastBrightness::new(1.5, 0.1);
        let pattern: Vec<u8> = (0..desc.byte_len())
            .map(|idx| u8::try_from(idx % 251).unwrap())
            .collect();
        let patterned_image = || {
            let mut image = imaginarium::InterleavedImage::new_zeroed(desc);
            image.bytes_mut().copy_from_slice(&pattern);
            image
        };

        let image = patterned_image();
        let unique_ptr = image.bytes().as_ptr();
        let unique = DynamicValue::from_custom(Image::from(image));
        let adjusted = adjust_image(op, unique);
        let adjusted_cpu = adjusted.interleaved();
        assert_eq!(adjusted_cpu.bytes().as_ptr(), unique_ptr);
        assert_ne!(adjusted_cpu.bytes(), pattern.as_slice());

        let image = patterned_image();
        let shared_ptr = image.bytes().as_ptr();
        let shared = DynamicValue::from_custom(Image::from(image));
        let holder = shared.clone();
        let adjusted_shared = adjust_image(op, shared);
        let shared_cpu = adjusted_shared.interleaved();
        assert_ne!(shared_cpu.bytes().as_ptr(), shared_ptr);
        let original = holder.as_custom::<Image>().unwrap();
        let original_cpu = original.interleaved();
        assert_eq!(original_cpu.bytes().as_ptr(), shared_ptr);
        assert_eq!(original_cpu.bytes(), pattern.as_slice());
        assert_eq!(adjusted_cpu.bytes(), shared_cpu.bytes());
    }
}
