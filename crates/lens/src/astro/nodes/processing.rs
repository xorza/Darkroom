//! Per-frame nodes accept a preset or wired config. Simple operations expose their controls
//! directly.

use std::{fmt, mem};

use common::Introspect;
use lumos::{
    AutoStretch, BgMode, ColorBalance, Denoise, ExtractBg, Hdr, LinearImage, LocalContrast,
    NeutralizeBg, OpError, Scnr, ScnrProtection, Stretch,
};
use scenarium::{
    FuncBuilder, FuncId, FuncLambda, Invocation, LibraryBuilder, OutputDecl, async_lambda,
};

use crate::astro::config::preset::Preset;
use crate::astro::config::processing::{ColorBalanceKnobs, HyperbolicStretchKnobs};
use crate::astro::nodes::runtime;
use crate::config_node::{FieldInputs, declare_fields};
use crate::image::{IMAGE_DATA_TYPE, Image};
use crate::node_listing::NodeListing;

const AUTO_STRETCH_FUNC_ID: FuncId = FuncId::literal("c15248e0-006a-4a4a-9aae-b1fc7886dea1");
const HYPERBOLIC_STRETCH_FUNC_ID: FuncId = FuncId::literal("0123d4af-6eeb-403c-b052-b2f3b65b46ce");
const EXTRACT_BG_FUNC_ID: FuncId = FuncId::literal("e27c2a02-ec2a-4c6d-afea-60d1276ff8e1");
const DENOISE_FUNC_ID: FuncId = FuncId::literal("61c17dfa-8369-446b-b6e7-d91d62d344ee");
const SCNR_FUNC_ID: FuncId = FuncId::literal("ef0c2661-8553-4302-9251-95b2d383af19");
const COLOR_BALANCE_FUNC_ID: FuncId = FuncId::literal("f6b2434f-d654-478b-91c9-f2a71e94fdcb");
const NEUTRALIZE_BG_FUNC_ID: FuncId = FuncId::literal("5a8c9043-61ca-4a5a-8e55-ce27c804e84b");
const HDR_COMPRESSION_FUNC_ID: FuncId = FuncId::literal("300a2ec5-0ccd-47ec-b282-030eea41441c");
const LOCAL_CONTRAST_FUNC_ID: FuncId = FuncId::literal("6a28b732-2704-454b-8afd-0a91d385458a");

pub(crate) fn register(library: &mut LibraryBuilder) {
    library.add(preset_func::<AutoStretch>(
        NodeListing {
            id: AUTO_STRETCH_FUNC_ID,
            name: "Auto Stretch",
            description: "Auto-stretches a linear frame to a viewable image (display tone curve).",
        },
        "Method",
        Stretch::apply,
    )
    .revision(3)
    .build());
    let hyperbolic = fields_func::<HyperbolicStretchKnobs>(
        library,
        NodeListing {
            id: HYPERBOLIC_STRETCH_FUNC_ID,
            name: "Hyperbolic Stretch",
            description: "Stretches a linear image by hand: the most contrast at the symmetry point, the shadows and highlights kept outside the protection points.",
        },
        |knobs, image| Stretch::from(knobs).apply(image),
    );
    library.add(hyperbolic.revision(1).build());
    library.add(
        preset_func::<BgMode>(
            NodeListing {
                id: EXTRACT_BG_FUNC_ID,
                name: "Extract Background",
                description: "Fits and removes a smooth sky-background gradient.",
            },
            "Mode",
            ExtractBg::apply,
        )
        .revision(3)
        .build(),
    );
    library.add(
        preset_func::<ScnrProtection>(
            NodeListing {
                id: SCNR_FUNC_ID,
                name: "SCNR",
                description: "Removes the residual green cast (SCNR) of a stretched image.",
            },
            "Protection",
            Scnr::apply,
        )
        .revision(2)
        .build(),
    );
    let denoise = fields_func::<Denoise>(
        library,
        NodeListing {
            id: DENOISE_FUNC_ID,
            name: "Denoise",
            description: "Wavelet denoise (starlet coefficient thresholding).",
        },
        Denoise::apply,
    );
    library.add(denoise.revision(2).build());
    let hdr = fields_func::<Hdr>(
        library,
        NodeListing {
            id: HDR_COMPRESSION_FUNC_ID,
            name: "HDR Compression",
            description: "Compresses the large-scale dynamic range of a stretched image (multiscale HDR).",
        },
        Hdr::apply,
    );
    library.add(hdr.revision(3).build());
    let local_contrast = fields_func::<LocalContrast>(
        library,
        NodeListing {
            id: LOCAL_CONTRAST_FUNC_ID,
            name: "Local Contrast",
            description: "Enhances the local contrast of a stretched image (CLAHE).",
        },
        LocalContrast::apply,
    );
    library.add(local_contrast.revision(2).build());
    let color_balance = fields_func::<ColorBalanceKnobs>(
        library,
        NodeListing {
            id: COLOR_BALANCE_FUNC_ID,
            name: "Color Balance",
            description: "Scales each channel to the camera's white balance, or by gains of your own. Runs on a linear image, before Neutralize Background.",
        },
        |knobs, image| ColorBalance::from(knobs).apply(image),
    );
    library.add(color_balance.revision(1).build());
    library.add(
        processing_builder(
            NodeListing {
                id: NEUTRALIZE_BG_FUNC_ID,
                name: "Neutralize Background",
                description: "Shifts each channel so the background reads neutral.",
            },
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                let value = mem::take(&mut inputs[0]);
                outputs[0] =
                    runtime::run_frame_op(value, |image| NeutralizeBg.apply(image)).await?;
                Ok(())
            }),
        )
        .revision(2)
        .build(),
    );
}

/// A `lumos` op that rewrites a frame in place: its config's `apply`.
type FrameOp<C> = fn(&C, &mut LinearImage) -> Result<(), OpError>;

/// A node over `P`'s configs: the image, and `P`'s input named `name`, each config run by `op`.
fn preset_func<P>(spec: NodeListing, name: &str, op: FrameOp<P::Config>) -> FuncBuilder
where
    P: Preset,
    P::Config: Send + 'static,
{
    processing_builder(
        spec,
        async_lambda!(move |Invocation {
                                inputs, outputs, ..
                            }| {
            let config = P::resolve(&inputs[1]);
            let value = mem::take(&mut inputs[0]);
            outputs[0] = runtime::run_frame_op(value, move |image| op(&config, image)).await?;
            Ok(())
        }),
    )
    .input(2, P::input(name))
}

/// A node over a `T` of a few plain knobs: the image, and `T`'s fields as inputs at the op's
/// defaults, the config run by `op`.
fn fields_func<T>(library: &mut LibraryBuilder, spec: NodeListing, op: FrameOp<T>) -> FuncBuilder
where
    T: Introspect + Clone + fmt::Debug + Send + Sync + 'static,
{
    let fields = FieldInputs::<T>::new(library);
    let builder = processing_builder(
        spec,
        async_lambda!(move |Invocation {
                                inputs, outputs, ..
                            }| {
            fields = fields.clone(),
        } => {
            let config = fields.build(inputs, 1)?;
            let value = mem::take(&mut inputs[0]);
            outputs[0] = runtime::run_frame_op(value, move |image| op(&config, image)).await?;
            Ok(())
        }),
    );
    declare_fields::<T>(builder)
}

/// What every node here declares: the image as input 1 and the processed image as output 1, for
/// the caller to add its config inputs to and build.
fn processing_builder(spec: NodeListing, lambda: FuncLambda) -> FuncBuilder {
    spec.builder(lambda)
        .category("Astro")
        .pure()
        .input(1, Image::input("Image"))
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Processed image."),
        )
}
