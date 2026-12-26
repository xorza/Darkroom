//! The `image` domain: `imaginarium`-backed nodes and types, and [`Image`], the [`CustomValue`]
//! every image port passes.

mod codec;
pub(crate) mod display_stretch;
mod format;
pub(crate) mod nodes;

use std::borrow::Cow;
use std::fmt;
use std::fmt::{Display, Formatter};

use common::USize2;
use glam::USizeVec2;
use imaginarium::{ChannelLayout, ColorFormat, PixelSample, PlanarDesc, PlanarImage};
use lumos::{
    FrameDescError, FrameGain, FrameParts, ImageMetadata, LinearImage, PixelFlags, frame_desc,
};
use scenarium::{CustomTypeId, CustomValue, DataType, DynamicValue, InputDecl, RamCounter};

use crate::image::display_stretch::{DisplayStretch, DisplayStretchError};

pub const IMAGE_TYPE_ID: CustomTypeId =
    CustomTypeId::literal("a69f9a9c-3be7-4d8b-abb1-dbd5c9ee4da2");

pub(crate) const IMAGE_DATA_TYPE: DataType = DataType::Custom(IMAGE_TYPE_ID);

/// A CPU image keeps its producer's layout until a node needs the other one. `imaginarium` uses
/// interleaved samples and `lumos` uses planar [`LinearImage`] data. Repacking on ownership
/// transfer needs no lock.
///
/// Metadata, flags and flat gain describe mono or RGB channels, excluding alpha. They survive
/// repacking. An `imaginarium` operation takes samples alone and produces none of this extra data.
#[derive(Debug)]
pub struct Image {
    pixels: Pixels,
    metadata: ImageMetadata,
    flags: Option<PixelFlags>,
    flat_gain: Option<FrameGain>,
}

/// The layouts an [`Image`]'s samples can be in.
#[derive(Debug)]
enum Pixels {
    /// One `f32` plane per channel: what the `lumos` astro ops read and write.
    Planar(PlanarImage),
    /// Interleaved samples in any of the nine formats: what the `imaginarium` ops take.
    Interleaved(imaginarium::InterleavedImage),
}

impl Image {
    pub(crate) fn input(name: &str) -> InputDecl {
        InputDecl::required(name, IMAGE_DATA_TYPE).description("Image to process.")
    }

    /// The interleaved pixels of a required image input, owned: moved out when the value is
    /// their last holder and copied when it is not, repacked from planes if need be.
    pub(crate) fn take_interleaved(value: DynamicValue) -> imaginarium::InterleavedImage {
        match value.into_custom::<Self>() {
            Ok(image) => image.into_interleaved(),
            Err(value) => match value.required_custom::<Self>().interleaved() {
                Cow::Borrowed(image) => image.par_clone(),
                Cow::Owned(image) => image,
            },
        }
    }

    /// [`take_interleaved`](Self::take_interleaved)'s planar counterpart, with the metadata, the
    /// flags and the flat gain. A planar last holder is moved untouched. An image with a side past
    /// [`frame_desc::MAX_SIDE`] is no `lumos` frame, and is refused.
    pub(crate) fn take_planar(value: DynamicValue) -> Result<LinearImage, FrameDescError> {
        match value.into_custom::<Self>() {
            Ok(image) => image.into_planar(),
            Err(value) => value.required_custom::<Self>().to_planar(),
        }
    }

    /// Takes the interleaved form, repacking from planes if need be. The metadata, flags and flat
    /// gain stay behind.
    fn into_interleaved(self) -> imaginarium::InterleavedImage {
        match self.pixels {
            Pixels::Interleaved(image) => image,
            Pixels::Planar(planes) => imaginarium::InterleavedImage::from(planes),
        }
    }

    /// Takes the planes, deinterleaving if need be, with the metadata, flags and flat gain.
    fn into_planar(self) -> Result<LinearImage, FrameDescError> {
        frame_desc_of(self.desc())?;
        let pixels = match self.pixels {
            Pixels::Planar(planes) => planes,
            Pixels::Interleaved(image) => PlanarImage::without_alpha(&image),
        };
        Ok(LinearImage::from(FrameParts {
            samples: pixels,
            metadata: self.metadata,
            flags: self.flags,
            flat_gain: self.flat_gain,
        }))
    }

    /// [`Self::into_planar`] for an image still shared with other consumers, which therefore has to
    /// be copied rather than taken.
    fn to_planar(&self) -> Result<LinearImage, FrameDescError> {
        frame_desc_of(self.desc())?;
        Ok(LinearImage::from(FrameParts {
            samples: match self.planar() {
                Cow::Borrowed(planes) => planes.par_clone(),
                Cow::Owned(planes) => planes,
            },
            metadata: self.metadata.clone(),
            flags: self.flags.clone(),
            flat_gain: self.flat_gain.clone(),
        }))
    }

    /// The interleaved samples, borrowed when held and repacked when not, for readers that only
    /// get a `&Image`.
    pub fn interleaved(&self) -> Cow<'_, imaginarium::InterleavedImage> {
        match &self.pixels {
            Pixels::Interleaved(image) => Cow::Borrowed(image),
            Pixels::Planar(planes) => Cow::Owned(imaginarium::InterleavedImage::from(planes)),
        }
    }

    /// This image in `format`, read where it lies: planes are interleaved a row at a time.
    pub(crate) fn converted(&self, format: ColorFormat) -> imaginarium::InterleavedImage {
        match &self.pixels {
            Pixels::Interleaved(image) => image.convert_to(format),
            Pixels::Planar(planes) => planes.convert_to(format),
        }
    }

    /// [`Self::interleaved`]'s planar counterpart; an alpha channel is dropped when deinterleaving.
    pub(crate) fn planar(&self) -> Cow<'_, PlanarImage> {
        match &self.pixels {
            Pixels::Planar(planes) => Cow::Borrowed(planes),
            Pixels::Interleaved(image) => Cow::Owned(PlanarImage::without_alpha(image)),
        }
    }

    /// The `RGBA_U8` preview of this image at `size` — see [`imaginarium::Preview`] — through
    /// `stretch`. Auto takes its statistics from the whole image, so they are the image's own at
    /// any `size`, and the card and the viewer agree, then stretches a row at a time.
    ///
    /// # Errors
    ///
    /// Under [`DisplayStretch::Auto`] alone, for an image whose background the stretch cannot
    /// place.
    pub fn preview_rgba8(
        &self,
        size: USize2,
        stretch: DisplayStretch,
    ) -> Result<imaginarium::InterleavedImage, DisplayStretchError> {
        let preview = imaginarium::Preview::new(size);
        match stretch {
            DisplayStretch::Linear => Ok(match &self.pixels {
                Pixels::Interleaved(image) => preview.to_rgba8(image),
                Pixels::Planar(planes) => preview.planes_to_rgba8(planes),
            }),
            DisplayStretch::Auto => {
                let planes = self.planar();
                let facts = &self.metadata.derived;
                let curves =
                    DisplayStretch::AUTO.fit_channels(&planes, self.flags.as_ref(), facts)?;
                Ok(
                    preview.mapped_planes_to_rgba8(&planes, |channel, src, out| {
                        curves.map_row(channel, src, out);
                    }),
                )
            }
        }
    }

    /// The pixel at `pos` in the samples' own type, read where they lie, or `None` outside the
    /// image: planes read as `f32`, as they hold it.
    pub fn sample(&self, pos: USizeVec2) -> Option<PixelSample> {
        match &self.pixels {
            Pixels::Interleaved(image) => image.sample(pos),
            Pixels::Planar(planes) => planes.sample(pos),
        }
    }

    pub fn desc(&self) -> imaginarium::InterleavedDesc {
        match &self.pixels {
            Pixels::Interleaved(image) => image.desc(),
            Pixels::Planar(planes) => imaginarium::InterleavedDesc::from(planes.desc()),
        }
    }
}

/// The descriptor of the `lumos` frame an image of `desc` makes, or why it makes none: a side
/// past [`frame_desc::MAX_SIDE`].
fn frame_desc_of(desc: imaginarium::InterleavedDesc) -> Result<PlanarDesc, FrameDescError> {
    frame_desc::checked(desc.size(), plane_layout(desc.color_format()))
}

/// The planes an image of `format` has, which its flags and flat gain cover: alpha left out.
fn plane_layout(format: ColorFormat) -> ChannelLayout {
    ChannelLayout::try_from(format.without_alpha().channel_count.count())
        .expect("a format without alpha is mono or RGB")
}

impl CustomValue for Image {
    fn custom_type_id(&self) -> CustomTypeId {
        IMAGE_TYPE_ID
    }

    /// The samples, the flag plane and the flat gain, one other images hold too counted as shared;
    /// the same sum in either layout. Metadata is negligible.
    fn count_ram(&self, ram: &mut RamCounter) {
        let samples = match &self.pixels {
            Pixels::Planar(planes) => planes.desc().byte_len(),
            Pixels::Interleaved(image) => image.bytes().len(),
        };
        let flags = self.flags.as_ref().map_or(0, |flags| flags.bytes().len());
        ram.add(samples + flags);
        match &self.flat_gain {
            Some(FrameGain::Shared(gain)) => {
                ram.share(gain, |gain, ram| ram.add(gain.ram_bytes()));
            }
            Some(FrameGain::Own(gain)) => ram.add(gain.ram_bytes()),
            None => {}
        }
    }
}

impl Display for Image {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.desc())
    }
}

impl From<imaginarium::InterleavedImage> for Image {
    fn from(image: imaginarium::InterleavedImage) -> Self {
        Self {
            pixels: Pixels::Interleaved(image),
            metadata: ImageMetadata::default(),
            flags: None,
            flat_gain: None,
        }
    }
}

impl From<PlanarImage> for Image {
    fn from(pixels: PlanarImage) -> Self {
        Self {
            pixels: Pixels::Planar(pixels),
            metadata: ImageMetadata::default(),
            flags: None,
            flat_gain: None,
        }
    }
}

impl From<LinearImage> for Image {
    fn from(image: LinearImage) -> Self {
        let FrameParts {
            samples: pixels,
            metadata,
            flags,
            flat_gain,
        } = FrameParts::from(image);
        Self {
            pixels: Pixels::Planar(pixels),
            metadata,
            flags,
            flat_gain,
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use common::{Buffer2, SerdeFormat};

    use crate::image::{Image, Pixels};

    impl Image {
        /// Folds all this image holds into `hasher`, the same on every system: a NaN of its planes
        /// as one pattern, as a new one's bits differ by architecture.
        pub(crate) fn hash_into(&self, hasher: &mut blake3::Hasher) {
            hasher.update(format!("{} {:?}", self.desc(), self.metadata).as_bytes());
            match &self.pixels {
                Pixels::Planar(planes) => {
                    for sample in planes.planes().iter().flat_map(Buffer2::pixels) {
                        let sample = if sample.is_nan() { f32::NAN } else { *sample };
                        hasher.update(&sample.to_le_bytes());
                    }
                }
                Pixels::Interleaved(image) => {
                    hasher.update(image.bytes());
                }
            }
            if let Some(flags) = &self.flags {
                hasher.update(flags.bytes());
            }
            if let Some(gain) = &self.flat_gain {
                hasher.update(&SerdeFormat::Bitcode.serialize(&**gain).unwrap());
            }
        }
    }
}

#[cfg(test)]
mod tests;
