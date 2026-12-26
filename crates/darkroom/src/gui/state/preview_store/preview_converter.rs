//! [`PreviewConverter`]: the thread that turns published values into rasters.

use std::iter;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use common::thread;

use glam::UVec2;
use imaginarium::ColorFormat;
use lens::{DisplayStretch, Image};
use palantir::Image as Raster;
use scenarium::{DynamicValue, ProgramId};

use crate::core::wake::Wake;
use crate::gui::state::preview_store::error::DrawablePreviewError;
use crate::gui::state::preview_store::job_queue::{self, Jobs};
use crate::gui::state::preview_store::{
    PREVIEW_TEXTURE_DIM, capped_target, native_size, rgba8_raster,
};

/// One background thread for the pixel work of a preview (reading an image back to the CPU,
/// downscaling it, converting it to RGBA8), so no frame pays for it; a full-sensor frame takes
/// hundreds of milliseconds. The main thread only registers the finished raster.
///
/// Each finished job wakes the host. The thread ends when the store drops its [`Jobs`].
#[derive(Debug)]
pub(crate) struct PreviewConverter {
    jobs: Jobs,
    results: Receiver<Converted>,
}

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

/// The converter thread's end of the results. It wakes the host for each, and for its own end, so
/// the frame after a panic finds the channel closed ([`PreviewConverter::ready`]) and no wait for a
/// conversion goes on.
struct Outbox {
    /// `None` once dropped: the channel closes before the last wake.
    results: Option<Sender<Converted>>,
    wake: Wake,
}

/// The store is gone, and with it everyone who would read a result.
struct StoreGone;

impl Outbox {
    fn send(&self, converted: Converted) -> Result<(), StoreGone> {
        let results = self.results.as_ref().expect("the drop alone takes it");
        results.send(converted).map_err(|_| StoreGone)?;
        (self.wake)();
        Ok(())
    }
}

impl Drop for Outbox {
    fn drop(&mut self) {
        self.results = None;
        (self.wake)();
    }
}

impl PreviewConverter {
    pub(super) fn new(wake: Wake) -> Self {
        let (jobs, inbox) = job_queue::queue();
        let (sender, results) = mpsc::channel();
        thread::spawn("preview", move || {
            let outbox = Outbox {
                results: Some(sender),
                wake,
            };
            for job in inbox {
                if outbox.send(job.run()).is_err() {
                    return;
                }
            }
        });
        Self { jobs, results }
    }

    pub(super) const fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// Every result finished since the last call, without waiting.
    ///
    /// # Panics
    ///
    /// When the converter thread panicked, after the results it sent before: while the store
    /// holds its [`Jobs`], the thread ends only so.
    pub(super) fn ready(&self) -> impl Iterator<Item = Converted> + '_ {
        iter::from_fn(|| match self.results.try_recv() {
            Ok(converted) => Some(converted),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => panic!("the preview converter thread panicked"),
        })
    }
}

impl Job {
    fn run(self) -> Converted {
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

    use crate::gui::state::preview_store::preview_converter::{Card, Thumbnail, card};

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
pub(crate) mod test_internals {
    use crate::gui::state::preview_store::preview_converter::{
        Converted, PreviewConverter, Ticket,
    };

    impl Ticket {
        pub(crate) const fn count(self) -> u64 {
            self.0
        }
    }

    impl PreviewConverter {
        /// The next result, waiting for it, as production waits for the next frame.
        pub(crate) fn wait(&self) -> Converted {
            self.results
                .recv()
                .expect("the preview converter thread panicked")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt;
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::mpsc;
    use std::time::Duration;

    use lens::DisplayStretch;
    use scenarium::{CustomTypeId, CustomValue, DynamicValue, NodeId, ProgramId};

    use crate::core::wake;
    use crate::gui::state::preview_store::job_queue;
    use crate::gui::state::preview_store::preview_converter::{
        Card, Converted, Job, Outcome, PreviewConverter, Ticket, Work,
    };

    /// A conversion that panics wakes the host, which finds the thread gone: no wait for the picture
    /// goes on.
    #[test]
    fn a_conversion_that_panics_wakes_the_host() {
        /// A value with no text.
        #[derive(Debug)]
        struct NoText;

        impl fmt::Display for NoText {
            fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                panic!("no text")
            }
        }

        impl CustomValue for NoText {
            fn custom_type_id(&self) -> CustomTypeId {
                CustomTypeId::literal("9605ce8a-d38f-4f09-bcdf-3e08d09a001f")
            }
        }

        let (wake, woken) = wake::test_internals::channel();
        let converter = PreviewConverter::new(wake);
        converter.jobs().send(Job {
            program_id: ProgramId::from(NodeId::unique()),
            ticket: Ticket::default(),
            stretch: DisplayStretch::Linear,
            work: Work::Thumbnail(DynamicValue::from_custom(NoText)),
        });
        woken
            .recv_timeout(Duration::from_secs(10))
            .expect("the thread's end wakes the host");
        let ready = AssertUnwindSafe(|| converter.ready().count());
        let payload = panic::catch_unwind(ready).expect_err("the thread is gone");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the preview converter thread panicked")
        );
    }

    /// A converter whose thread is gone hands out the result the thread sent first, then panics.
    #[test]
    #[should_panic(expected = "the preview converter thread panicked")]
    fn a_dead_converter_thread_panics_after_its_results() {
        let (jobs, inbox) = job_queue::queue();
        drop(inbox);
        let (outbox, results) = mpsc::channel();
        let program_id = ProgramId::from(NodeId::unique());
        outbox
            .send(Converted {
                program_id,
                ticket: Ticket::default(),
                outcome: Outcome::Card(Card::Text("7".to_owned())),
            })
            .unwrap();
        drop(outbox);
        let converter = PreviewConverter { jobs, results };

        let mut ready = converter.ready();
        let first = ready
            .next()
            .expect("the result sent before the thread died");
        assert_eq!(first.program_id, program_id);
        let _ = ready.next();
    }
}
