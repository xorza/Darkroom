//! The file formats: FITS, camera RAW and the formats imaginarium reads, decoded into the
//! [`image`](crate::image) types and written back from them.

pub(crate) mod allocation;
pub(crate) mod decode_config;
pub(crate) mod decoder;
pub(crate) mod error;
pub(crate) mod fits;
pub(crate) mod header_text;
pub(crate) mod input_format;
pub(crate) mod load_ctx;
pub(crate) mod null_policy;
pub(crate) mod raster;
pub(crate) mod raw;
pub(crate) mod sample_scale;

#[cfg(feature = "internals")]
pub(crate) mod bench;
#[cfg(test)]
mod tests;
