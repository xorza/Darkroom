//! Astro path types and image loading.

use lumos::{CFA_EXTENSIONS, LoadCtx, PREVIEW_IMAGE_EXTENSIONS};
use scenarium::{
    DataType, DynamicValue, FileKind, FileKindId, FileMode, Func, FuncId, InputDecl, Invocation,
    LibraryBuilder, OutputDecl, async_lambda,
};

use crate::astro::config::fits_full_scale::FitsFullScale;
use crate::astro::config::sensor::SensorChoice;
use crate::blocking;
use crate::choice::Choice;
use crate::image::{IMAGE_DATA_TYPE, Image};

const LOAD_ASTRO_IMAGE_FUNC_ID: FuncId = FuncId::literal("fbcc8899-efc3-40e0-a6fd-8743f86edbd3");

/// The files a preview opens: FITS, camera RAW and every raster format.
const ASTRO_IMAGE_FILE: FileKindId = FileKindId::literal("5009fdc9-bc05-4fe1-acaf-8e13bce260bf");
/// The files a camera's frames come in: FITS and camera RAW.
const ASTRO_FRAMES_FILE: FileKindId = FileKindId::literal("b706b5f0-5364-4ecc-a873-916e0dee8035");

/// One image file of a format a preview opens.
pub(super) const fn astro_image_path_type() -> DataType {
    DataType::File {
        kind: ASTRO_IMAGE_FILE,
        mode: FileMode::Open,
    }
}

/// Camera frames, one or more.
pub(super) const fn astro_frame_paths_type() -> DataType {
    DataType::File {
        kind: ASTRO_FRAMES_FILE,
        mode: FileMode::OpenMany,
    }
}

pub(crate) fn register(library: &mut LibraryBuilder) {
    library.add_file_kind(
        ASTRO_IMAGE_FILE,
        FileKind::new("Astro Image", PREVIEW_IMAGE_EXTENSIONS.iter().copied()),
    );
    library.add_file_kind(
        ASTRO_FRAMES_FILE,
        FileKind::new("Astro Frames", CFA_EXTENSIONS.iter().copied()),
    );
    library.add(
        Func::builder(
            LOAD_ASTRO_IMAGE_FUNC_ID,
            "Load Astro Image",
            async_lambda!(move |Invocation { ctx, inputs, outputs, .. }| {
                cancel = ctx.cancel_flag(),
            } => {
                debug_assert_eq!(inputs.len(), 3);
                debug_assert_eq!(outputs.len(), 1);

                let path = inputs[0].required_fs_path().to_owned();
                let decode = SensorChoice::of(&inputs[2]).decode(FitsFullScale::of(1, &inputs[1])?);
                let image = blocking::run_cancellable(cancel, move |cancel| {
                    let ctx = LoadCtx::new(decode, cancel);
                    ctx.preview(&path)
                })
                .await?;

                outputs[0] = DynamicValue::from_custom(Image::from(image));
                Ok(())
            }),
        )
        .description("Loads a FITS/RAW/standard astronomical image.")
        .category("Astro")
        .pure()
        .revision(6)
        .input(
            1,
            InputDecl::required("Path", astro_image_path_type())
                .description("FITS, camera-RAW, or standard image file to load."),
        )
        .input(2, FitsFullScale::input())
        .input(3, SensorChoice::input(SensorChoice::DESCRIPTION))
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Decoded frame."),
        )
        .build(),
    );
}
