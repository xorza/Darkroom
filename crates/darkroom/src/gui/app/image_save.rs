//! [`ImageSave`]: an image of the window on its way to its file, off the frame.
//!
//! - **It has a thread of its own**, as the encode and the sync hold a frame for long. Refused: a
//!   job of [`FileJobs`](crate::core::document_file::file_jobs::FileJobs), whose one at a time
//!   would refuse an image during an export; a faster PNG level, which leaves the sync in the
//!   frame. Cost: a copy of the pixels, 32 MiB at 4K.

use std::io::BufWriter;
use std::panic;
use std::path::PathBuf;

use common::ErrorChain;
use common::fs::{self, PublicationMode};
use palantir::Image;

use crate::core::off_frame::OffFrame;
use crate::core::wake::Wake;
use crate::gui::app::error::ViewCaptureError;

/// The PNG of a view on its way to disk, replaced whole or left as it was. Dropped, it waits for the
/// file.
#[derive(Debug)]
pub(crate) struct ImageSave {
    writing: OffFrame<Result<(), ViewCaptureError>>,
}

impl ImageSave {
    pub(crate) fn start(image: Image, path: PathBuf, wake: Wake) -> Self {
        let writing = OffFrame::spawn("image-save", wake, move || {
            fs::publish(&path, PublicationMode::Durable, |file| {
                image.write_png(BufWriter::new(file))
            })
            .map_err(|source| ViewCaptureError::Save { path, source })
        });
        Self { writing }
    }

    /// How the save ended, once.
    pub(crate) fn poll(&self) -> Option<Result<(), ViewCaptureError>> {
        self.writing.poll()
    }

    /// Wait for the save that [`Self::poll`] has not seen end.
    ///
    /// # Panics
    /// With the thread's own panic.
    pub(crate) fn land(self) -> Result<(), ViewCaptureError> {
        let ended = self.writing.wait().expect("a save lands once");
        ended.unwrap_or_else(|panicked| panic::resume_unwind(panicked))
    }
}

impl Drop for ImageSave {
    fn drop(&mut self) {
        // `None` for one that landed. A panic was reported by its hook, and one here could abort.
        if let Some(Ok(Err(error))) = self.writing.wait() {
            tracing::error!(target: "darkroom::view", "{}", ErrorChain::new(&error));
        }
    }
}

#[cfg(test)]
mod tests {
    use common::{TempDir, fs};
    use glam::UVec2;
    use palantir::Image;

    use crate::core::wake::internals::noop;
    use crate::gui::app::error::ViewCaptureError;
    use crate::gui::app::image_save::ImageSave;

    /// The file decodes to the image's own pixels, once the save lands or is dropped; one into a
    /// folder that is not there fails and names its path.
    #[test]
    fn a_save_writes_the_pixels_and_names_the_file_it_could_not() {
        let dir = TempDir::new("darkroom-image-save");
        let pixels: Vec<u8> = (0..3 * 2 * 4).collect();
        let image = Image::from_srgba8(UVec2::new(3, 2), pixels.clone()).unwrap();
        let saved = |name: &str| {
            let image = Image::from_png(&fs::read(dir.join(name)).unwrap()).unwrap();
            assert_eq!(image.size(), UVec2::new(3, 2));
            assert_eq!(image.as_srgba8(), pixels);
        };
        ImageSave::start(image.clone(), dir.join("a.png"), noop())
            .land()
            .unwrap();
        saved("a.png");
        drop(ImageSave::start(image.clone(), dir.join("b.png"), noop()));
        saved("b.png");

        let absent = dir.join("absent").join("a.png");
        let error = ImageSave::start(image, absent.clone(), noop())
            .land()
            .unwrap_err();
        assert!(matches!(error, ViewCaptureError::Save { path, .. } if path == absent));
    }
}
