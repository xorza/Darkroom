//! Runtime presentation resources for the values preview nodes publish.
//!
//! The store is the sole owner of preview-card and viewer textures. A published value is converted
//! on the thread of its [`Conversions`] and lands on a later frame: an image as a small thumbnail,
//! its source kept for the image's life so a viewer's full texture and a lost device's textures
//! convert from it; a non-image as formatted text. Until then the card shows what it showed before.
//!
//! The store changes only through `&mut`, in an update, which starts the full texture of each image
//! a viewer on screen shows. Refused: a `RefCell` and a job sender in each image, which let the
//! record pass change the store it reads.

mod conversions;
pub(crate) mod error;
pub(crate) mod job;
mod job_queue;

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU32;

use common::{ErrorChain, USize2};
use glam::{USizeVec2, UVec2};
use imaginarium::{ColorFormat, InterleavedDesc, PixelSample};
use lens::{DisplayStretch, Image};
use palantir::{Assets, Image as Raster, ImageHandle, ImageState};
use scenarium::{DynamicValue, ProgramId};

use crate::core::document::Document;
use crate::core::runtime_host::value_news::ValueNews;
use crate::core::wake::Wake;
use crate::gui::state::preview_store::conversions::Conversions;
use crate::gui::state::preview_store::error::DrawablePreviewError;
use crate::gui::state::preview_store::job::{
    Card, Converted, Job, Outcome, Thumbnail, Ticket, Work,
};
use crate::gui::state::preview_store::job_queue::Retired;

/// Longest edge of a preview card's thumbnail. A viewer's texture takes the source's own size,
/// capped only by the device's texture limit.
const PREVIEW_TEXTURE_DIM: NonZeroU32 = NonZeroU32::new(256).unwrap();

/// The most the full textures hold together: past it the least recently viewed go, and those on
/// screen stay. Five of 24 megapixels.
const FULL_BYTES_MAX: usize = 512 << 20;

#[derive(Debug)]
pub(crate) struct PreviewStore {
    entries: HashMap<ProgramId, StoredContent>,
    conversions: Conversions,
    /// How many times [`Self::reconcile`] ran: the clock of [`DrawablePreview::last_viewed`].
    syncs: u64,
}

#[derive(Debug)]
pub(crate) enum StoredContent {
    Text(String),
    Image(DrawablePreview),
    /// An image its node's Display stretch found nothing to stretch in: the source stays, so a
    /// change of the stretch converts it again with no run.
    Unstretched(UnstretchedPreview),
    Error(DrawablePreviewError),
}

/// An image's source, and the stretch its picture was converted under.
#[derive(Clone, Copy, Debug)]
struct Stretched<'a> {
    source: &'a DynamicValue,
    stretch: DisplayStretch,
}

/// An image with no picture under the stretch it was converted under.
#[derive(Debug)]
pub(crate) struct UnstretchedPreview {
    pub(crate) error: DrawablePreviewError,
    source: DynamicValue,
    stretch: DisplayStretch,
}

impl StoredContent {
    /// The image behind this value; `None` for a non-image or one that failed to prepare.
    pub(crate) const fn image(&self) -> Option<&DrawablePreview> {
        match self {
            Self::Image(image) => Some(image),
            Self::Text(_) | Self::Unstretched(_) | Self::Error(_) => None,
        }
    }

    /// The text shown in place of an image; `None` exactly when [`Self::image`] answers.
    pub(crate) const fn message(&self) -> Option<PreviewMessage<'_>> {
        match self {
            Self::Text(text) => Some(PreviewMessage::Text(text.as_str())),
            Self::Error(error) | Self::Unstretched(UnstretchedPreview { error, .. }) => {
                Some(PreviewMessage::Failure(error))
            }
            Self::Image(_) => None,
        }
    }

    /// The source an image keeps and the stretch it was converted under.
    const fn stretched(&self) -> Option<Stretched<'_>> {
        match self {
            Self::Image(image) => Some(Stretched {
                source: &image.source,
                stretch: image.stretch,
            }),
            Self::Unstretched(unstretched) => Some(Stretched {
                source: &unstretched.source,
                stretch: unstretched.stretch,
            }),
            Self::Text(_) | Self::Error(_) => None,
        }
    }

    /// What an image leaves to free: its source, retired as no frame frees one.
    fn into_retired(self) -> Option<Retired> {
        match self {
            Self::Image(DrawablePreview { source, .. })
            | Self::Unstretched(UnstretchedPreview { source, .. }) => Some(Retired::Source(source)),
            Self::Text(_) | Self::Error(_) => None,
        }
    }
}

/// A line drawn where a preview image would be, by the preview card and a viewer pane.
///
/// `Display` rather than a `String`: both record every frame and the line goes straight into the
/// text arena, so only a reader holding a failure pays to render it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PreviewMessage<'a> {
    /// A formatted non-image value, or a reader's own invitation before any value has arrived.
    Text(&'a str),
    Failure(&'a DrawablePreviewError),
}

impl fmt::Display for PreviewMessage<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Failure(error) => write!(f, "{}", ErrorChain::new(*error)),
        }
    }
}

#[derive(Debug)]
pub(crate) struct DrawablePreview {
    /// The card's thumbnail; holds the native metadata the full texture shares.
    pub(crate) preview: DrawableImage,
    full: FullTexture,
    /// The size of the full texture, which the device's texture limit caps. A device that replaces
    /// a lost one lands the image again, at its own limit.
    full_texels: UVec2,
    /// The store's count of syncs when a viewer last showed the image; 0 for one none showed.
    last_viewed: u64,
    /// The published value both textures are converted from. A lost device takes every texture, and
    /// the image publishes this again to make both anew, as Blender rebuilds an image's GPU texture
    /// from its buffer (`BKE_image_get_gpu_texture`). An `Arc`, so a conversion clones it. Refused:
    /// CPU copies of the rasters, which palantir's device-loss decision refuses, and running the
    /// preview nodes again, which costs a run.
    source: DynamicValue,
    /// The stretch both textures are converted under.
    stretch: DisplayStretch,
    pub(crate) source_bytes: usize,
    /// The publish this image came from; a full raster names it.
    ticket: Ticket,
}

/// An image's full-resolution texture: nothing until a viewer shows the image, its raster being
/// converted, the texture the raster goes to over several frames, or why there will never be one. A
/// texture let go is unasked again.
#[derive(Debug)]
enum FullTexture {
    Unasked,
    Converting,
    Held(ImageHandle),
    Failed(DrawablePreviewError),
}

/// What a viewer draws for a stored image: the full-resolution texture, or, until that lands, the
/// thumbnail at the same `texels`, so the framing does not move when it arrives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FullView<'a> {
    pub(crate) handle: &'a ImageHandle,
    /// The size of the full texture, which the thumbnail draws at too.
    pub(crate) texels: UVec2,
    pub(crate) native_size: UVec2,
    pub(crate) native_format: ColorFormat,
    /// Whether the full texture is still on its way.
    pub(crate) is_coming: bool,
}

/// A registered texture plus its source's size and format before the downscale.
#[derive(Debug)]
pub(crate) struct DrawableImage {
    pub(crate) handle: ImageHandle,
    pub(crate) native_size: UVec2,
    pub(crate) native_format: ColorFormat,
}

impl PreviewStore {
    pub(crate) fn in_flight(&self) -> bool {
        !self.conversions.is_empty()
            || self.entries.values().any(|content| {
                content.image().is_some_and(|image| match &image.full {
                    FullTexture::Converting => true,
                    FullTexture::Held(full) => full.state() == ImageState::Streaming,
                    FullTexture::Unasked | FullTexture::Failed(_) => false,
                })
            })
    }

    pub(crate) fn new(wake: Wake) -> Self {
        Self {
            entries: HashMap::new(),
            conversions: Conversions::new(wake),
            syncs: 0,
        }
    }

    pub(crate) fn get(&self, program_id: ProgramId) -> Option<&StoredContent> {
        self.entries.get(&program_id)
    }

    /// Whether `program_id` has a value here, or one converting.
    pub(crate) fn holds(&self, program_id: ProgramId) -> bool {
        self.entries.contains_key(&program_id) || self.converts(program_id)
    }

    /// Whether a newer value of `program_id` than the shown one is on its way.
    pub(crate) fn converts(&self, program_id: ProgramId) -> bool {
        self.conversions.holds(program_id)
    }

    /// Take in what the worker's word did to the values. One of a node `document` lost since, or
    /// that no viewer shows any more, shows nothing, so it converts for none, and is freed off the
    /// frame.
    pub(crate) fn take(&mut self, news: ValueNews, document: &Document) {
        let ValueNews {
            evicted,
            published,
            unshown,
        } = news;
        for program_id in evicted {
            self.remove(program_id);
        }
        let mut released = unshown;
        for (program_id, value) in published {
            if document.shows_value(program_id) {
                self.publish(program_id, value, document.preview_stretch(program_id));
            } else {
                released.push(value);
            }
        }
        let released = released.into_iter().map(Retired::Source);
        self.conversions.jobs().retire(released);
    }

    /// Queue a preview node's published value for conversion under `stretch`, its node's Display.
    /// The card keeps what it shows until [`Self::land`] lands the result.
    ///
    /// No retention filter on the way in; `reconcile` drops the value once its node is gone.
    pub(crate) fn publish(
        &mut self,
        program_id: ProgramId,
        value: DynamicValue,
        stretch: DisplayStretch,
    ) {
        self.conversions.publish(program_id, value, stretch);
    }

    /// Register every conversion finished since the last frame. A card replaces what the node
    /// showed unless its value was removed since publish; a full raster goes to the image that
    /// asked for it unless that image was replaced, or let it go, meanwhile.
    ///
    /// First, an image whose thumbnail a lost device took publishes its source again. The thumbnail
    /// answers for both textures, as it is there before the full one. Its full texture comes back
    /// unasked, so one on screen converts it again at the new device's texture limit. An image
    /// whose node already converts waits for that conversion.
    pub(crate) fn land(&mut self, assets: &mut Assets) {
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each image publishes under its own node, so the order changes no result"
        )]
        for (&program_id, content) in &self.entries {
            let StoredContent::Image(image) = content else {
                continue;
            };
            let is_lost = image.preview.handle.state() == ImageState::Lost;
            if is_lost && !self.conversions.holds(program_id) {
                self.conversions
                    .publish(program_id, image.source.clone(), image.stretch);
            }
        }
        while let Some(converted) = self.conversions.next_ready() {
            self.accept(assets, converted);
        }
    }

    /// Land one finished conversion, or retire it when it no longer has a place.
    fn accept(&mut self, assets: &mut Assets, converted: Converted) {
        let Converted {
            program_id,
            ticket,
            outcome,
        } = converted;
        match outcome {
            Outcome::Card(card) => self.land_card(assets, program_id, ticket, card),
            Outcome::Full(raster) => match self.entries.get_mut(&program_id) {
                Some(StoredContent::Image(image))
                    if image.ticket == ticket && matches!(image.full, FullTexture::Converting) =>
                {
                    image.land_full(assets, raster);
                }
                _ => {
                    let raster = raster.ok().map(Retired::Full);
                    self.conversions.jobs().retire(raster);
                }
            },
        }
    }

    /// Land `program_id`'s card from publish `ticket`, where that publish still has a place.
    fn land_card(
        &mut self,
        assets: &mut Assets,
        program_id: ProgramId,
        ticket: Ticket,
        card: Card,
    ) {
        let lands = self.conversions.end(program_id, ticket);
        let jobs = self.conversions.jobs();
        if !lands {
            jobs.retire(card.into_source().map(Retired::Source));
            return;
        }
        let content = match card {
            Card::Text(text) => StoredContent::Text(text),
            Card::Failed(error) => StoredContent::Error(error),
            Card::Unstretched {
                error,
                source,
                stretch,
            } => StoredContent::Unstretched(UnstretchedPreview {
                error,
                source,
                stretch,
            }),
            Card::Image {
                thumbnail,
                source,
                stretch,
            } => {
                let Thumbnail {
                    raster,
                    native_size,
                    native_format,
                } = thumbnail;
                match assets.load_image(&raster) {
                    Ok(handle) => StoredContent::Image(DrawablePreview {
                        preview: DrawableImage {
                            handle,
                            native_size,
                            native_format,
                        },
                        source_bytes: source.ram_bytes(),
                        full_texels: capped_target(native_size, assets.max_image_dimension()),
                        full: FullTexture::Unasked,
                        last_viewed: 0,
                        source,
                        stretch,
                        ticket,
                    }),
                    Err(error) => {
                        jobs.retire([Retired::Source(source)]);
                        StoredContent::Error(error.into())
                    }
                }
            }
        };
        let replaced = self.entries.insert(program_id, content);
        jobs.retire(replaced.and_then(StoredContent::into_retired));
    }

    /// Start the full texture of each image a viewer on screen shows and none was started for, its
    /// longest edge capped to what a texture holds. The thumbnail stands in until it lands.
    ///
    /// Only for what is on screen, as the full raster is the source's own resolution (hundreds of
    /// MiB of RGBA8 for a full-sensor frame).
    pub(crate) fn convert_viewed(&mut self, document: &Document) {
        let Self {
            entries,
            conversions,
            syncs,
        } = self;
        for (program_id, image) in images_mut(entries) {
            if !matches!(image.full, FullTexture::Unasked)
                || !document.workspace().viewed(program_id)
            {
                continue;
            }
            image.full = FullTexture::Converting;
            image.last_viewed = *syncs;
            conversions.jobs().send(Job {
                program_id,
                ticket: image.ticket,
                stretch: image.stretch,
                work: Work::Full {
                    source: image.source.clone(),
                    texels: image.full_texels,
                },
            });
        }
    }

    /// Drop `program_id`'s value, and void its conversions in flight.
    pub(crate) fn remove(&mut self, program_id: ProgramId) {
        let removed = self.entries.remove(&program_id);
        self.conversions.retain(|held| held != program_id);
        let removed = removed.and_then(StoredContent::into_retired);
        self.conversions.jobs().retire(removed);
        self.drop_unwanted_jobs();
    }

    /// Drop every value, and every conversion still in flight.
    pub(crate) fn clear(&mut self) {
        self.conversions.retain(|_| false);
        let dropped = self.entries.drain();
        let dropped = dropped.filter_map(|(_, content)| content.into_retired());
        self.conversions.jobs().retire(dropped);
        self.drop_unwanted_jobs();
    }

    /// Release every presentation resource the document no longer retains.
    ///
    /// Runs once a frame: a lookup per stored value is cheaper than a dirty flag every edit path
    /// would raise, and `land` writes outside the frame. A preview's own node is its retention; see
    /// `Document::shows_value` for why this cache is stricter than the others.
    ///
    /// An image whose node's Display moved converts again under the new stretch, so a change shows
    /// with no run. One still converting waits for it, since converting its older source now would
    /// land after it and show the older value.
    pub(crate) fn reconcile(&mut self, document: &Document) {
        let gone = self
            .entries
            .extract_if(|program_id, _| !document.shows_value(*program_id));
        self.conversions
            .jobs()
            .retire(gone.filter_map(|(_, content)| content.into_retired()));
        self.conversions
            .retain(|program_id| document.shows_value(program_id));
        self.syncs += 1;
        self.note_viewed(document);
        self.drop_unwanted_jobs();
        self.free_full(FULL_BYTES_MAX);
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each image publishes under its own node, so the order changes no result"
        )]
        for (&program_id, content) in &self.entries {
            let Some(Stretched { source, stretch }) = content.stretched() else {
                continue;
            };
            let wanted = document.preview_stretch(program_id);
            if wanted != stretch && !self.conversions.holds(program_id) {
                self.conversions.publish(program_id, source.clone(), wanted);
            }
        }
    }

    /// Mark the images a viewer on screen shows as viewed at this sync.
    fn note_viewed(&mut self, document: &Document) {
        let syncs = self.syncs;
        for (program_id, image) in images_mut(&mut self.entries) {
            if document.workspace().viewed(program_id) {
                image.last_viewed = syncs;
            }
        }
    }

    /// Drop the conversions still waiting that no one will show: a card's whose value was voided,
    /// and a full raster's whose image went or is behind every viewer, which is unasked again.
    fn drop_unwanted_jobs(&mut self) {
        let Self {
            entries,
            conversions,
            syncs,
        } = self;
        conversions.jobs().retain(|job| match job.work {
            Work::Thumbnail(_) => conversions.holds(job.program_id),
            Work::Full { .. } => {
                let Some(StoredContent::Image(image)) = entries.get_mut(&job.program_id) else {
                    return false;
                };
                if image.ticket != job.ticket {
                    return false;
                }
                let viewed = image.last_viewed == *syncs;
                if !viewed {
                    image.full = FullTexture::Unasked;
                }
                viewed
            }
        });
    }

    /// Let go of the full textures least recently viewed until they hold at most `bytes_max`, those
    /// viewed at this sync aside; one on its way counts as its whole.
    fn free_full(&mut self, bytes_max: usize) {
        let syncs = self.syncs;
        let mut held: usize = images_mut(&mut self.entries)
            .map(|(_, image)| image.full_byte_count())
            .sum();
        while held > bytes_max {
            let Some((_, oldest)) = images_mut(&mut self.entries)
                .filter(|(_, image)| image.last_viewed != syncs && image.full_byte_count() > 0)
                .min_by_key(|(program_id, image)| (image.last_viewed, *program_id))
            else {
                return;
            };
            held -= oldest.full_byte_count();
            oldest.full = FullTexture::Unasked;
        }
    }
}

fn images_mut(
    entries: &mut HashMap<ProgramId, StoredContent>,
) -> impl Iterator<Item = (ProgramId, &mut DrawablePreview)> {
    entries
        .iter_mut()
        .filter_map(|(&program_id, content)| match content {
            StoredContent::Image(image) => Some((program_id, image)),
            _ => None,
        })
}

impl DrawablePreview {
    /// What a viewer draws.
    ///
    /// A failure is stored, so a broken image is diagnosed once, not retried every frame.
    pub(crate) fn full(&self) -> Result<FullView<'_>, &DrawablePreviewError> {
        let ready = match &self.full {
            FullTexture::Failed(error) => return Err(error),
            FullTexture::Held(handle) => Some(handle).filter(|h| h.state() == ImageState::Ready),
            FullTexture::Unasked | FullTexture::Converting => None,
        };
        let DrawableImage {
            handle,
            native_size,
            native_format,
        } = &self.preview;
        Ok(FullView {
            handle: ready.unwrap_or(handle),
            texels: self.full_texels,
            native_size: *native_size,
            native_format: *native_format,
            is_coming: ready.is_none(),
        })
    }

    /// What the full texture takes on the GPU as RGBA8, its whole while it is on its way.
    const fn full_byte_count(&self) -> usize {
        match self.full {
            FullTexture::Unasked | FullTexture::Failed(_) => 0,
            FullTexture::Converting | FullTexture::Held(_) => {
                4 * self.full_texels.x as usize * self.full_texels.y as usize
            }
        }
    }

    /// The source's pixel at `pos`, or `None` outside it.
    pub(crate) fn sample(&self, pos: USizeVec2) -> Option<PixelSample> {
        self.source
            .as_custom::<Image>()
            .expect("an image is stored only from an image's value")
            .sample(pos)
    }

    /// Upload the raster over the next frames, as a whole one would hold this frame.
    fn land_full(&mut self, assets: &mut Assets, raster: Result<Raster, DrawablePreviewError>) {
        self.full = match raster.and_then(|raster| Ok(assets.stream_image(raster)?)) {
            Ok(handle) => FullTexture::Held(handle),
            Err(error) => FullTexture::Failed(error),
        };
    }
}

/// The texel size of an image `desc` describes, or why no texture holds it.
fn native_size(desc: InterleavedDesc) -> Result<UVec2, DrawablePreviewError> {
    let (Ok(x), Ok(y)) = (
        u32::try_from(desc.size().width),
        u32::try_from(desc.size().height),
    ) else {
        return Err(DrawablePreviewError::EdgeTooLong { size: desc.size() });
    };
    Ok(UVec2::new(x, y))
}

/// Downscale to `target` and convert to RGBA8 through `stretch` — the one place pixels are
/// produced, and so the seam a test asserts exact output on.
fn rgba8_raster(
    image: &Image,
    target: UVec2,
    stretch: DisplayStretch,
) -> Result<Raster, DrawablePreviewError> {
    let rgba = image
        .preview_rgba8(USize2::new(target.x as usize, target.y as usize), stretch)
        .map_err(DrawablePreviewError::Stretch)?;
    let desc = rgba.desc();
    debug_assert_eq!(desc.color_format(), ColorFormat::RGBA_U8);
    let pixels = rgba.into_bytes();
    debug_assert_eq!(pixels.len(), desc.row_byte_len() * desc.size().height);
    Ok(
        Raster::from_srgba8(target, pixels)
            .expect("a non-zero target the converter filled exactly"),
    )
}

/// `native` scaled to fit `max_dim` on its longest edge, aspect preserved and never upscaled;
/// `None` is no ceiling.
#[expect(
    clippy::cast_sign_loss,
    reason = "each edge is rounded and clamped to at least 1 before the cast"
)]
fn capped_target(native: UVec2, max_dim: Option<NonZeroU32>) -> UVec2 {
    let Some(max_dim) = max_dim else {
        return native;
    };
    let scale = (max_dim.get() as f32 / native.x.max(native.y) as f32).min(1.0);
    UVec2::new(
        (native.x as f32 * scale).round().max(1.0) as u32,
        (native.y as f32 * scale).round().max(1.0) as u32,
    )
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use super::*;

    impl PreviewStore {
        pub(crate) fn full_landed(&self, program_id: ProgramId) -> bool {
            matches!(
                self.entries.get(&program_id),
                Some(StoredContent::Image(image)) if matches!(image.full(), Ok(view) if !view.is_coming)
            )
        }

        /// Land `card` as `program_id`'s newest publish on the calling thread, for a bench timing
        /// the landing alone.
        pub(crate) fn land_converted(
            &mut self,
            assets: &mut Assets,
            program_id: ProgramId,
            card: Card,
        ) {
            let ticket = self.conversions.begin(program_id);
            self.land_card(assets, program_id, ticket, card);
        }
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use super::*;
    use imaginarium::InterleavedImage;

    impl PreviewStore {
        /// Wait for every conversion in flight, and land each.
        pub(crate) fn settle(&mut self, assets: &mut Assets) {
            while self.in_flight() {
                self.land_next(assets);
            }
        }

        pub(crate) fn land_next(&mut self, assets: &mut Assets) {
            let converted = self.conversions.wait();
            self.accept(assets, converted);
        }

        pub(crate) fn seed(&mut self, program_id: ProgramId, content: StoredContent) {
            self.entries.insert(program_id, content);
        }

        /// How many publishes the store has queued, a lost device's included.
        pub(crate) const fn publishes(&self) -> u64 {
            self.conversions.publishes()
        }

        pub(crate) fn image_count(&self) -> usize {
            self.entries
                .values()
                .filter(|content| content.image().is_some())
                .count()
        }
    }

    impl DrawablePreview {
        pub(crate) fn is_full_ready(&self) -> bool {
            matches!(self.full(), Ok(view) if !view.is_coming)
        }
    }

    pub(crate) fn image_value(size: USize2, format: ColorFormat) -> DynamicValue {
        let raw = InterleavedImage::new_zeroed(InterleavedDesc::new(size, format));
        DynamicValue::from_custom(Image::from(raw))
    }

    /// The smallest opaque image a preview card renders, 2×1 RGB8. A card takes no click
    /// until a value is published, so tests of the chip or its viewer tab publish and settle this.
    pub(crate) fn opaque_image_value() -> DynamicValue {
        image_value(USize2::new(2, 1), ColorFormat::RGB_U8)
    }
}

#[cfg(test)]
mod tests;
