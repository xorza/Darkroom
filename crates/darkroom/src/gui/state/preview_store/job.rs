//! [`Job`]: one published value to turn into a raster, and what comes of it.

use glam::UVec2;
use imaginarium::ColorFormat;
use lens::{DisplayStretch, Image};
use palantir::Image as Raster;
use scenarium::{DynamicValue, ProgramId};

use crate::gui::state::preview_store::error::DrawablePreviewError;
use crate::gui::state::preview_store::{
    PREVIEW_TEXTURE_DIM, capped_target, native_size, rgba8_raster,
};

/// Which publish of a node a job converts, so a result can tell whether it is still the newest.
/// Minted by the store, never reused.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Ticket(u64);

impl Ticket {
    pub(super) const fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

#[derive(Debug)]
pub(super) struct Job {
    pub(super) program_id: ProgramId,
    pub(super) ticket: Ticket,
    pub(super) stretch: DisplayStretch,
    pub(super) work: Work,
}

#[derive(Debug)]
pub(super) enum Work {
    Thumbnail(DynamicValue),
    /// The full-resolution raster of an image whose thumbnail is resident, at `texels`: its native
    /// size capped to the device's texture limit.
    Full {
        source: DynamicValue,
        texels: UVec2,
    },
}

impl Work {
    pub(super) fn into_source(self) -> DynamicValue {
        match self {
            Self::Thumbnail(source) | Self::Full { source, .. } => source,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Converted {
    pub(super) program_id: ProgramId,
    pub(super) ticket: Ticket,
    pub(super) outcome: Outcome,
}

#[derive(Debug)]
pub(super) enum Outcome {
    Card(Card),
    Full(Result<Raster, DrawablePreviewError>),
}

#[derive(Debug)]
pub(crate) enum Card {
    Text(String),
    /// An image: its thumbnail, and the source a viewer's full raster is later converted from.
    Image {
        thumbnail: Thumbnail,
        source: DynamicValue,
        stretch: DisplayStretch,
    },
    /// An image the stretch found nothing to stretch in, kept so another stretch can convert it.
    Unstretched {
        error: DrawablePreviewError,
        source: DynamicValue,
        stretch: DisplayStretch,
    },
    Failed(DrawablePreviewError),
}

impl Card {
    /// The value it keeps, an image's alone.
    pub(super) fn into_source(self) -> Option<DynamicValue> {
        match self {
            Self::Image { source, .. } | Self::Unstretched { source, .. } => Some(source),
            Self::Text(_) | Self::Failed(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Thumbnail {
    pub(super) raster: Raster,
    pub(super) native_size: UVec2,
    pub(super) native_format: ColorFormat,
}

impl Job {
    pub(super) fn run(self) -> Converted {
        let Self {
            program_id,
            ticket,
            stretch,
            work,
        } = self;
        let outcome = match work {
            Work::Thumbnail(value) => Outcome::Card(card(value, stretch)),
            Work::Full { source, texels } => {
                let image = source
                    .as_custom::<Image>()
                    .expect("a full raster is only asked of an image value");
                Outcome::Full(rgba8_raster(image, texels, stretch))
            }
        };
        Converted {
            program_id,
            ticket,
            outcome,
        }
    }
}

/// What a published `value` shows on its card under `stretch`. The source moves into the card only
/// after the pixels are read, since the image borrows it.
fn card(value: DynamicValue, stretch: DisplayStretch) -> Card {
    let thumbnail = {
        let Some(image) = value.as_custom::<Image>() else {
            return Card::Text(value.to_string());
        };
        let desc = image.desc();
        let native_size = match native_size(desc) {
            Ok(native_size) => native_size,
            Err(error) => return Card::Failed(error),
        };
        let target = capped_target(native_size, Some(PREVIEW_TEXTURE_DIM));
        match rgba8_raster(image, target, stretch) {
            Ok(raster) => Thumbnail {
                raster,
                native_size,
                native_format: desc.color_format(),
            },
            Err(error) => {
                return Card::Unstretched {
                    error,
                    source: value,
                    stretch,
                };
            }
        }
    };
    Card::Image {
        thumbnail,
        source: value,
        stretch,
    }
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use lens::DisplayStretch;
    use scenarium::DynamicValue;

    use crate::gui::state::preview_store::job::{Card, Thumbnail, card};

    /// An image converted linearly on the calling thread, whose card a bench that times the landing
    /// alone lands again and again.
    #[derive(Debug)]
    pub(crate) struct ConvertedImage {
        thumbnail: Thumbnail,
        source: DynamicValue,
    }

    impl ConvertedImage {
        pub(crate) fn of(value: DynamicValue) -> Self {
            let Card::Image {
                thumbnail, source, ..
            } = card(value, DisplayStretch::Linear)
            else {
                panic!("the value is an image");
            };
            Self { thumbnail, source }
        }

        pub(crate) fn card(&self) -> Card {
            Card::Image {
                thumbnail: self.thumbnail.clone(),
                source: self.source.clone(),
                stretch: DisplayStretch::Linear,
            }
        }
    }
}

#[cfg(test)]
mod test_internals {
    use crate::gui::state::preview_store::job::Ticket;

    impl Ticket {
        /// How many were minted up to this one.
        pub(crate) const fn count(self) -> u64 {
            self.0
        }
    }
}
