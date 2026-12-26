//! Open camera RAW files from memory, unpack sensor data and run LibRaw processing. [`Libraw`] owns
//! the handle and exposes its state as plain Rust values. All unsafe calls stay inside this crate.

mod capture;
mod codec_facts;
mod color_data;
mod error;
mod image_data;
#[cfg(feature = "internals")]
pub mod internals;
mod libraw;
mod process_params;
mod processed_image;
mod sensor_data;
mod sensor_layout;
mod shim;
#[expect(
    clippy::allow_attributes,
    reason = "the lints the bindings trip change with the bindgen version that regenerates them \
              and with clippy's own, so an `expect` there goes unfulfilled on some regeneration"
)]
#[allow(
    warnings,
    clippy::all,
    reason = "bindgen output, named after LibRaw's C headers"
)]
mod sys;

pub use crate::capture::Capture;
pub use crate::codec_facts::{CodecFacts, CrxCoding};
pub use crate::color_data::ColorData;
pub use crate::error::{LibrawCode, LibrawError};
pub use crate::image_data::ImageData;
pub use crate::libraw::Libraw;
pub use crate::process_params::ProcessParams;
pub use crate::processed_image::{ProcessedImage, ProcessedSamples};
pub use crate::sensor_layout::SensorLayout;

/// Whether LibRaw was built with OpenMP, and so decodes Canon CR3, compressed Fuji and Panasonic
/// v8 frames on several threads. The build script turns it on wherever the toolchain links an
/// OpenMP runtime; on macOS, that is Homebrew's libomp.
pub const OPENMP: bool = cfg!(libraw_openmp);

/// The length of LibRaw's `cblack` table: four channel values, the spatial pattern's height and
/// width, and the pattern.
pub const CBLACK_LEN: usize = sys::LIBRAW_CBLACK_SIZE as usize;

/// The length of LibRaw's linearization curve: a value for each 16-bit raw code.
pub const CURVE_LEN: usize = 1 << 16;

/// LibRaw's `filters` word for the 6 × 6 X-Trans layout, which it keeps apart in
/// [`ImageData::xtrans`].
pub const XTRANS_FILTERS: u32 = sys::LIBRAW_XTRANS;
