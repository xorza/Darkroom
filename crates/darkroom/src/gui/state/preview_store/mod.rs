//! Runtime presentation resources for the values preview nodes publish.
//!
//! The store is the sole owner of preview-card and viewer textures. A published value is converted
//! on the [`PreviewConverter`]'s thread and lands on a later frame: an image as a small thumbnail,
//! its source kept for the image's life so a viewer's full texture and a lost device's textures
//! convert from it; a non-image as formatted text. Until then the card shows what it showed before.
//!
//! The store changes only through `&mut`. A viewer that finds its full texture unasked raises a
//! command the app applies in its next update. Refused: a `RefCell` and a job sender in each
//! image, which let the record pass change the store it reads.
//!
//! [`PreviewConverter`]: preview_converter::PreviewConverter

pub(crate) mod error;
mod job_queue;
pub(crate) mod preview_converter;

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU32;

use common::{ErrorChain, USize2};
use glam::{USizeVec2, UVec2};
use imaginarium::{ColorFormat, InterleavedDesc, PixelSample};
use lens::{DisplayStretch, Image};
use palantir::{Assets, Image as Raster, ImageHandle};
use scenarium::{DynamicValue, ProgramId};

use crate::core::document::Document;
use crate::core::wake::Wake;
use crate::gui::state::preview_store::error::DrawablePreviewError;
use crate::gui::state::preview_store::job_queue::{Jobs, Retired};
use crate::gui::state::preview_store::preview_converter::{
    Card, Converted, Job, Outcome, PreviewConverter, Thumbnail, Ticket, Work,
};

/// Longest edge of a preview card's thumbnail. A viewer's texture takes the source's own size,
/// capped only by the device's texture limit.
const PREVIEW_TEXTURE_DIM: NonZeroU32 = NonZeroU32::new(256).unwrap();

/// The most the full textures hold together: past it the least recently viewed go, and those on
/// screen stay. Five of 24 megapixels.
const FULL_BYTES_MAX: usize = 512 << 20;

#[derive(Debug)]
pub(crate) struct PreviewStore {
    entries: HashMap<ProgramId, StoredContent>,
    /// The publishes of each node still converting for its card.
    converting: HashMap<ProgramId, Converting>,
    last_ticket: Ticket,
    /// How many times [`Self::reconcile`] ran: the clock of [`DrawablePreview::last_viewed`].
    syncs: u64,
    converter: PreviewConverter,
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
    error: DrawablePreviewError,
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
    full: FullImage,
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

/// The publishes of one node still converting: every ticket from `oldest` to `newest`.
///
/// A node's results arrive in publish order, so a result in this span is newer than what the card
/// shows and lands even while a newer publish converts. Waiting for the newest alone would starve a
/// node that publishes faster than its frames convert.
#[derive(Debug, Clone, Copy)]
struct Converting {
    oldest: Ticket,
    newest: Ticket,
}

/// What a stored image holds for a viewer: nothing until one asks for it at full resolution, the
/// raster being converted at `texels`, the texture its raster uploads to over several frames, the
/// whole texture from then on, or why there will never be one. A texture let go is unasked again.
#[derive(Debug)]
enum FullImage {
    Unasked,
    Converting { texels: UVec2 },
    Uploading(ImageHandle),
    Resident(ImageHandle),
    Failed(DrawablePreviewError),
}

/// What a viewer draws for a stored image: the full-resolution texture, or, until that lands,
/// the thumbnail at the same `texels`, so the framing does not move when it arrives.
#[derive(Clone, Debug)]
pub(crate) enum FullView {
    Ready(DrawableImage),
    /// The full texture converts or uploads.
    Coming(DrawableImage),
    /// No viewer asked yet: the one that draws this asks through [`PreviewStore::convert_full`].
    Unasked(DrawableImage),
}

impl FullView {
    pub(crate) const fn image(&self) -> &DrawableImage {
        match self {
            Self::Ready(image) | Self::Coming(image) | Self::Unasked(image) => image,
        }
    }
}

/// A registered texture plus its source's size and format before the downscale.
#[derive(Clone, Debug)]
pub(crate) struct DrawableImage {
    pub(crate) handle: ImageHandle,
    /// The size of the texture this draws: the handle's own, or the coming full texture's for the
    /// thumbnail standing in.
    pub(crate) texels: UVec2,
    pub(crate) native_size: UVec2,
    pub(crate) native_format: ColorFormat,
}

impl PreviewStore {
    pub(crate) fn in_flight(&self) -> bool {
        !self.converting.is_empty()
            || self.entries.values().any(|content| {
                content.image().is_some_and(|image| {
                    matches!(
                        image.full,
                        FullImage::Converting { .. } | FullImage::Uploading(_)
                    )
                })
            })
    }

    pub(crate) fn new(wake: Wake) -> Self {
        Self {
            entries: HashMap::new(),
            converting: HashMap::new(),
            last_ticket: Ticket::default(),
            syncs: 0,
            converter: PreviewConverter::new(wake),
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
        self.converting.contains_key(&program_id)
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
        Publisher {
            converting: &mut self.converting,
            last_ticket: &mut self.last_ticket,
            converter: &self.converter,
        }
        .card(program_id, value, stretch);
    }

    /// Register every conversion finished since the last frame. A card replaces what the node
    /// showed unless its value was removed since publish; a full raster goes to the image that
    /// asked for it unless that image was replaced, or let it go, meanwhile. A full texture whose
    /// upload ended is the image's from here on.
    ///
    /// First, an image a lost device took a texture of publishes its source again, as palantir asks
    /// of an app whose [`ImageHandle::is_resident`] reads false. Its full texture comes back
    /// unasked, so a viewer asks again at the new device's texture limit. An image whose node
    /// already converts waits for that conversion.
    pub(crate) fn land(&mut self, assets: &mut Assets) {
        let Self {
            entries,
            converting,
            last_ticket,
            converter,
            syncs: _,
        } = self;
        let mut publisher = Publisher {
            converting,
            last_ticket,
            converter,
        };
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each image publishes under its own node, so the order changes no result"
        )]
        for (&program_id, content) in entries.iter_mut() {
            let StoredContent::Image(image) = content else {
                continue;
            };
            image.settle_upload();
            if image.is_lost() && !publisher.converting.contains_key(&program_id) {
                publisher.card(program_id, image.source.clone(), image.stretch);
            }
        }
        let Publisher { converting, .. } = publisher;
        for converted in converter.ready() {
            accept(
                Landing {
                    entries,
                    converting,
                    jobs: converter.jobs(),
                },
                assets,
                converted,
            );
        }
    }

    /// Queue the full-resolution conversion of `program_id`'s image, its longest edge capped to
    /// what a texture holds, as a viewer asks for one it found [`FullView::Unasked`]. Does nothing
    /// for an image asked already, or a value that is no image or is gone.
    ///
    /// Lazy because the full raster is the source's own resolution (hundreds of MiB of RGBA8 for a
    /// full-sensor frame).
    pub(crate) fn convert_full(&mut self, program_id: ProgramId) {
        let Some(StoredContent::Image(image)) = self.entries.get_mut(&program_id) else {
            return;
        };
        if !matches!(image.full, FullImage::Unasked) {
            return;
        }
        let texels = image.full_texels;
        image.full = FullImage::Converting { texels };
        self.converter.jobs().send(Job {
            program_id,
            ticket: image.ticket,
            stretch: image.stretch,
            work: Work::Full {
                source: image.source.clone(),
                texels,
            },
        });
    }

    /// Drop `program_id`'s value, and void its conversions in flight.
    pub(crate) fn remove(&mut self, program_id: ProgramId) {
        let removed = self.entries.remove(&program_id);
        self.converting.remove(&program_id);
        let jobs = self.converter.jobs();
        jobs.retire(removed.and_then(StoredContent::into_retired));
        jobs.retain(|job| job.program_id != program_id);
    }

    /// Drop every value, and every conversion still in flight.
    pub(crate) fn clear(&mut self) {
        self.converting.clear();
        let jobs = self.converter.jobs();
        let dropped = self.entries.drain();
        jobs.retire(dropped.filter_map(|(_, content)| content.into_retired()));
        jobs.retain(|_| false);
    }

    /// Release every presentation resource the document no longer retains.
    ///
    /// Runs once a frame: a lookup per stored value is cheaper than a dirty flag every edit path
    /// would raise, and `land` writes outside the frame. A preview's own node is its retention; see
    /// `Document::holds_preview_node` for why this cache is stricter than the others.
    ///
    /// An image whose node's Display moved converts again under the new stretch, so a change shows
    /// with no run. One still converting waits for it, since converting its older source now would
    /// land after it and show the older value.
    pub(crate) fn reconcile(&mut self, document: &Document) {
        let gone = self
            .entries
            .extract_if(|program_id, _| !document.holds_preview_node(*program_id));
        self.converter
            .jobs()
            .retire(gone.filter_map(|(_, content)| content.into_retired()));
        self.converting
            .retain(|program_id, _| document.holds_preview_node(*program_id));
        self.syncs += 1;
        self.note_viewed(document);
        self.drop_unviewed_jobs();
        self.free_full(FULL_BYTES_MAX);
        let Self {
            entries,
            converting,
            last_ticket,
            converter,
            syncs: _,
        } = self;
        let mut publisher = Publisher {
            converting,
            last_ticket,
            converter,
        };
        #[expect(
            clippy::iter_over_hash_type,
            reason = "each image publishes under its own node, so the order changes no result"
        )]
        for (&program_id, content) in entries.iter() {
            let Some(Stretched { source, stretch }) = content.stretched() else {
                continue;
            };
            let wanted = document.preview_stretch(program_id);
            if wanted != stretch && !publisher.converting.contains_key(&program_id) {
                publisher.card(program_id, source.clone(), wanted);
            }
        }
    }

    fn images_mut(&mut self) -> impl Iterator<Item = (ProgramId, &mut DrawablePreview)> {
        self.entries
            .iter_mut()
            .filter_map(|(&program_id, content)| match content {
                StoredContent::Image(image) => Some((program_id, image)),
                _ => None,
            })
    }

    /// Mark the images a viewer on screen shows as viewed at this sync.
    fn note_viewed(&mut self, document: &Document) {
        let syncs = self.syncs;
        for (program_id, image) in self.images_mut() {
            if document.viewed(program_id) {
                image.last_viewed = syncs;
            }
        }
    }

    /// Drop the conversions still waiting that no one will show: a card's whose node is gone, and a
    /// full raster's no viewer on screen waits for, whose image is unasked again.
    fn drop_unviewed_jobs(&mut self) {
        let Self {
            entries,
            converting,
            syncs,
            converter,
            last_ticket: _,
        } = self;
        converter.jobs().retain(|job| match job.work {
            Work::Thumbnail(_) => converting.contains_key(&job.program_id),
            Work::Full { .. } => {
                let Some(StoredContent::Image(image)) = entries.get_mut(&job.program_id) else {
                    return false;
                };
                if image.ticket != job.ticket {
                    return false;
                }
                let viewed = image.last_viewed == *syncs;
                if !viewed {
                    image.full = FullImage::Unasked;
                }
                viewed
            }
        });
    }

    /// Let go of the full textures least recently viewed until they hold at most `bytes_max`, those
    /// viewed at this sync aside; one on its way counts as its whole.
    fn free_full(&mut self, bytes_max: usize) {
        let syncs = self.syncs;
        let mut held: usize = self
            .images_mut()
            .map(|(_, image)| image.full.byte_count())
            .sum();
        while held > bytes_max {
            let Some((_, oldest)) = self
                .images_mut()
                .filter(|(_, image)| image.last_viewed != syncs && image.full.byte_count() > 0)
                .min_by_key(|(program_id, image)| (image.last_viewed, *program_id))
            else {
                return;
            };
            held -= oldest.full.byte_count();
            oldest.full = FullImage::Unasked;
        }
    }
}

/// The store's fields a publish writes, borrowed apart from the entries a restore reads.
#[derive(Debug)]
struct Publisher<'a> {
    converting: &'a mut HashMap<ProgramId, Converting>,
    last_ticket: &'a mut Ticket,
    converter: &'a PreviewConverter,
}

impl Publisher<'_> {
    fn card(&mut self, program_id: ProgramId, value: DynamicValue, stretch: DisplayStretch) {
        let ticket = self.last_ticket.next();
        *self.last_ticket = ticket;
        self.converting
            .entry(program_id)
            .and_modify(|span| span.newest = ticket)
            .or_insert(Converting {
                oldest: ticket,
                newest: ticket,
            });
        self.converter.jobs().send(Job {
            program_id,
            ticket,
            stretch,
            work: Work::Thumbnail(value),
        });
    }
}

/// The store's fields a landing writes, borrowed apart from the converter's result queue.
#[derive(Debug)]
struct Landing<'a> {
    entries: &'a mut HashMap<ProgramId, StoredContent>,
    converting: &'a mut HashMap<ProgramId, Converting>,
    /// Takes what the landing lets go of.
    jobs: &'a Jobs,
}

/// Land one finished conversion, or retire it when it no longer has a place.
fn accept(landing: Landing<'_>, assets: &mut Assets, converted: Converted) {
    let Converted {
        program_id,
        ticket,
        outcome,
    } = converted;
    match outcome {
        Outcome::Card(card) => land_card(landing, assets, program_id, ticket, card),
        Outcome::Full(raster) => match landing.entries.get_mut(&program_id) {
            Some(StoredContent::Image(image))
                if image.ticket == ticket && matches!(image.full, FullImage::Converting { .. }) =>
            {
                image.land_full(assets, raster);
            }
            _ => landing.jobs.retire(raster.ok().map(Retired::Full)),
        },
    }
}

/// Land `program_id`'s card from publish `ticket`, unless the node has no pending conversion (its
/// value was removed or swept) or a removal voided this publish.
fn land_card(
    landing: Landing<'_>,
    assets: &mut Assets,
    program_id: ProgramId,
    ticket: Ticket,
    card: Card,
) {
    let Landing {
        entries,
        converting,
        jobs,
    } = landing;
    let Some(span) = converting
        .get_mut(&program_id)
        .filter(|span| ticket >= span.oldest)
    else {
        jobs.retire(card.into_source().map(Retired::Source));
        return;
    };
    if ticket == span.newest {
        converting.remove(&program_id);
    } else {
        span.oldest = ticket.next();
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
                        texels: handle.size(),
                        handle,
                        native_size,
                        native_format,
                    },
                    source_bytes: source.ram_bytes(),
                    full_texels: capped_target(native_size, assets.max_image_dimension()),
                    full: FullImage::Unasked,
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
    let replaced = entries.insert(program_id, content);
    jobs.retire(replaced.and_then(StoredContent::into_retired));
}

impl FullImage {
    /// What its RGBA8 texture takes on the GPU, its whole while it is on its way.
    fn byte_count(&self) -> usize {
        let texels = match self {
            Self::Unasked | Self::Failed(_) => return 0,
            Self::Converting { texels } => *texels,
            Self::Uploading(handle) | Self::Resident(handle) => handle.size(),
        };
        4 * texels.x as usize * texels.y as usize
    }
}

impl DrawablePreview {
    /// What a viewer draws: until the full texture lands, the thumbnail stands in at the full
    /// texture's size.
    ///
    /// A failure is stored, so a broken image is diagnosed once, not retried every frame.
    pub(crate) fn full(&self) -> Result<FullView, &DrawablePreviewError> {
        match &self.full {
            FullImage::Unasked => Ok(FullView::Unasked(DrawableImage {
                texels: self.full_texels,
                ..self.preview.clone()
            })),
            FullImage::Resident(handle) => Ok(FullView::Ready(DrawableImage {
                handle: handle.clone(),
                texels: handle.size(),
                ..self.preview.clone()
            })),
            FullImage::Converting { texels } => Ok(FullView::Coming(DrawableImage {
                texels: *texels,
                ..self.preview.clone()
            })),
            FullImage::Uploading(handle) => Ok(FullView::Coming(DrawableImage {
                texels: handle.size(),
                ..self.preview.clone()
            })),
            FullImage::Failed(error) => Err(error),
        }
    }

    /// The source's pixel at `pos`, or `None` outside it.
    pub(crate) fn sample(&self, pos: USizeVec2) -> Option<PixelSample> {
        self.source
            .as_custom::<Image>()
            .expect("an image is stored only from an image's value")
            .sample(pos)
    }

    /// Whether a lost device took the thumbnail or the landed full texture. One that uploads
    /// starts again on the next device by itself.
    fn is_lost(&self) -> bool {
        !self.preview.handle.is_resident()
            || matches!(&self.full, FullImage::Resident(full) if !full.is_resident())
    }

    /// Upload the raster over the next frames, as a whole one would hold this frame.
    fn land_full(&mut self, assets: &mut Assets, raster: Result<Raster, DrawablePreviewError>) {
        self.full = match raster.and_then(|raster| Ok(assets.stream_image(raster)?)) {
            Ok(handle) => FullImage::Uploading(handle),
            Err(error) => FullImage::Failed(error),
        };
        self.settle_upload();
    }

    /// Take a texture whose last band is written as the image's own.
    fn settle_upload(&mut self) {
        if let FullImage::Uploading(handle) = &self.full
            && handle.is_resident()
        {
            self.full = FullImage::Resident(handle.clone());
        }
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
                Some(StoredContent::Image(image)) if matches!(image.full, FullImage::Resident(_))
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
            let ticket = self.last_ticket.next();
            self.last_ticket = ticket;
            self.converting.insert(
                program_id,
                Converting {
                    oldest: ticket,
                    newest: ticket,
                },
            );
            land_card(
                Landing {
                    entries: &mut self.entries,
                    converting: &mut self.converting,
                    jobs: self.converter.jobs(),
                },
                assets,
                program_id,
                ticket,
                card,
            );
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
            let converted = self.converter.wait();
            self.land_one(assets, converted);
        }

        pub(crate) fn land_one(&mut self, assets: &mut Assets, converted: Converted) {
            accept(
                Landing {
                    entries: &mut self.entries,
                    converting: &mut self.converting,
                    jobs: self.converter.jobs(),
                },
                assets,
                converted,
            );
        }

        pub(crate) fn seed(&mut self, program_id: ProgramId, content: StoredContent) {
            self.entries.insert(program_id, content);
        }

        /// How many publishes the store has queued, a lost device's included.
        pub(crate) const fn publishes(&self) -> u64 {
            self.last_ticket.count()
        }

        pub(crate) fn is_empty(&self) -> bool {
            self.entries.is_empty()
        }

        pub(crate) fn image_count(&self) -> usize {
            self.entries
                .values()
                .filter(|content| content.image().is_some())
                .count()
        }
    }

    impl DrawablePreview {
        /// Whether the full texture has been uploaded; a test can't ask through
        /// [`DrawablePreview::full`], which queues it.
        pub(crate) fn is_full_resident(&self) -> bool {
            matches!(self.full, FullImage::Resident(_))
        }
    }

    pub(crate) fn image_value(size: USize2, format: ColorFormat) -> DynamicValue {
        let raw = InterleavedImage::new_zeroed(InterleavedDesc::new(size, format));
        DynamicValue::from_custom(Image::from(raw))
    }

    /// The smallest opaque image a preview card renders, 2×1 RGB8. A card records `Sense::NONE`
    /// until a value is published, so tests of the chip or its viewer tab publish and settle this.
    pub(crate) fn opaque_image_value() -> DynamicValue {
        image_value(USize2::new(2, 1), ColorFormat::RGB_U8)
    }
}

#[cfg(test)]
mod tests;
