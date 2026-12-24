//! Assembly for the standard image node library.

mod error;
mod io;
mod processing;

use imaginarium::{BlendMode, Clamp};
use scenarium::{EnumType, LibraryBuilder};

use crate::choice::Choice;
use crate::image::IMAGE_TYPE_ID;
use crate::image::codec::image_type;
use crate::image::format::{CONVERSION_FORMAT_TYPE_ID, ConversionFormat};

pub fn image_library() -> LibraryBuilder {
    let mut library = LibraryBuilder::default();
    io::register(&mut library);
    processing::register(&mut library);
    library.add_custom_type(IMAGE_TYPE_ID, image_type());
    BlendMode::register(&mut library);
    Clamp::register(&mut library);
    library.add_enum(
        CONVERSION_FORMAT_TYPE_ID,
        EnumType::new("Conversion Format", ConversionFormat::NAMES),
    );
    library
}

#[cfg(test)]
mod tests;
