//! Standard image load and save nodes.

use scenarium::FuncId;
use scenarium::async_lambda;
use std::io::BufReader;
use std::mem;
use std::path::{Path, PathBuf};

use common::{SystemMemory, fs};
use imaginarium::{JpegQuality, RasterFormat, SUPPORTED_EXTENSIONS};
use scenarium::{
    ConstValue, DataType, DynamicValue, FileKind, FileKindId, FileMode, IntSpan, InvokeError,
    InvokeResult, LibraryBuilder,
};
use scenarium::{Func, InputDecl, OutputDecl};

use crate::blocking;
use crate::image::format::{AS_IS, CONVERSION_FORMAT_DATATYPE, ConversionFormat};
use crate::image::nodes::error::RasterFileError;
use crate::image::{IMAGE_DATA_TYPE, Image};
use scenarium::Invocation;

const LOAD_IMAGE_FUNC_ID: FuncId = FuncId::literal("a4d9bf87-9d98-44f1-a162-7483c298be3d");
const SAVE_IMAGE_FUNC_ID: FuncId = FuncId::literal("0c17bcbe-d757-43be-b184-27b429e8b434");

/// The raster images imaginarium reads and writes.
const IMAGE_FILE: FileKindId = FileKindId::literal("404e04fb-f5c4-43dd-9ee0-684ab9b16200");

pub(super) fn register(library: &mut LibraryBuilder) {
    library.add_file_kind(IMAGE_FILE, FileKind::new("Image", SUPPORTED_EXTENSIONS));
    register_load(library);
    register_save(library);
}

/// The image in the file at `path`, in the format its extension names, refused when its header
/// states more samples than the machine holds in RAM. Refused: the memory free now, under which a
/// file loads in one run and fails in the next; a fixed limit, as Pillow's
/// [`MAX_IMAGE_PIXELS`](https://pillow.readthedocs.io/en/stable/reference/limits.html), which
/// refuses a large mosaic the machine holds.
fn read(path: &Path) -> Result<imaginarium::InterleavedImage, RasterFileError> {
    let format = raster_format(path)?;
    Ok(format.decode(BufReader::new(fs::open(path)?), SystemMemory::total())?)
}

/// `image` written to `path` in `format`, published durably: a reader sees the old file or the new
/// one.
fn save(
    image: &imaginarium::InterleavedImage,
    format: RasterFormat,
    quality: JpegQuality,
    path: &Path,
) -> Result<(), RasterFileError> {
    fs::publish(path, fs::PublicationMode::Durable, |file| {
        Ok(format.encode(image, quality, file)?)
    })
}

/// The format the extension of `path` names.
fn raster_format(path: &Path) -> Result<RasterFormat, RasterFileError> {
    RasterFormat::from_path(path).ok_or_else(|| RasterFileError::Extension {
        path: path.to_path_buf(),
    })
}

/// The quality in Save Image's input 3, read for a JPEG alone: the other formats have none.
fn jpeg_quality(value: &DynamicValue) -> InvokeResult<JpegQuality> {
    let quality = value.required_i64();
    JpegQuality::checked(quality)
        .map_err(|_refused| InvokeError::invalid_input(3, "a JPEG quality from 1 to 100", quality))
}

fn register_load(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(
            LOAD_IMAGE_FUNC_ID,
            "Load Image",
            async_lambda!(move |Invocation {
                                    inputs, outputs, ..
                                }| {
                debug_assert_eq!(inputs.len(), 1);
                debug_assert_eq!(outputs.len(), 1);
                let path = PathBuf::from(inputs[0].required_fs_path());
                let image = blocking::run(move || read(&path)).await?;
                outputs[0] = DynamicValue::from_custom(Image::from(image));
                Ok(())
            }),
        )
        .description("Loads an image from a file on disk, turned the way the file says it is seen.")
        .category("Image")
        .pure()
        .revision(2)
        .input(
            1,
            InputDecl::required("Path", image_file(FileMode::Open))
                .description("Image file to load."),
        )
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Loaded image."),
        )
        .build(),
    );
}

fn register_save(library: &mut LibraryBuilder) {
    library.add(
        Func::builder(SAVE_IMAGE_FUNC_ID, "Save Image", async_lambda!(move |Invocation { inputs, .. }| {
                    debug_assert_eq!(inputs.len(), 4);
                    let value = mem::take(&mut inputs[0]);
                    let path = PathBuf::from(
                        inputs[1]
                            .required_fs_path(),
                    );
                    let file_format = raster_format(&path).map_err(InvokeError::external)?;
                    let format = inputs[2].required_enum_as::<ConversionFormat>();
                    let quality = match file_format {
                        RasterFormat::Jpeg => jpeg_quality(&inputs[3])?,
                        RasterFormat::Png | RasterFormat::Tiff => JpegQuality::default(),
                    };
                    // Read where it lies: a conversion copies no image first, and only planes saved
                    // as they are get interleaved whole.
                    blocking::run(move || {
                        let image = value.required_custom::<Image>();
                        match format.target(image.desc().color_format()) {
                            Some(target) => {
                                save(&image.converted(target), file_format, quality, &path)
                            }
                            None => save(&image.interleaved(), file_format, quality, &path),
                        }
                    })
                    .await
                }))
            .description("Writes an image to a file on disk.")
            .category("Image")
            .sink()
            .input(
                1, InputDecl::required("Image", IMAGE_DATA_TYPE).description("Image to save."),
            )
            .input(
                2, InputDecl::required("Path", image_file(FileMode::Save))
                    .description("Destination file; the extension picks the container."),
            )
            .input(
                3, InputDecl::required("Format", CONVERSION_FORMAT_DATATYPE)
                    .default(ConstValue::Enum(AS_IS.to_string()))
                    .description(
                        "Convert to this color format before saving; \"As Is\" keeps the source format.",
                    ),
            )
            .input(
                4, InputDecl::required("Quality", DataType::Int)
                    .int_span(IntSpan::between(1, 100))
                    .default(ConstValue::Int(i64::from(JpegQuality::default().get())))
                    .description(
                        "JPEG quality, 1 to 100: higher keeps more and writes a larger file. PNG \
                         and TIFF are lossless and do not read it.",
                    ),
            )
            .build(),
    );
}

const fn image_file(mode: FileMode) -> DataType {
    DataType::File {
        kind: IMAGE_FILE,
        mode,
    }
}
