//! [`ViewCapture`]: the images of the window a person copies or saves, from the ask to the clipboard
//! or the file.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use palantir::{Commands, Screenshot, ScreenshotError};

use crate::core::open_document::UNTITLED;
use crate::core::wake::Wake;
use crate::gui::app::error::ViewCaptureError;
use crate::gui::app::image_save::ImageSave;
use crate::gui::dialogs::dialog_start::DialogStart;
use crate::gui::dialogs::{Dialogs, SavedFile};
use crate::gui::frame::app_command::{AppCommand, CaptureTarget, ViewCommand};
use crate::gui::ui_action::UiAction;

pub(super) struct ViewCapture {
    /// The image a capture took, while it is written.
    saving: Option<ImageSave>,
    /// Called as a save ends.
    wake: Wake,
}

impl fmt::Debug for ViewCapture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewCapture")
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

impl ViewCapture {
    pub(super) const fn new(wake: Wake) -> Self {
        Self { saving: None, wake }
    }

    pub(super) const fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Put the image `shot` took where it was asked for: on the clipboard at once, in a file off the
    /// frame, whose end [`Self::poll`] gives. An error is this image's, or that of the save before it.
    pub(super) fn deliver(
        &mut self,
        shot: Result<Screenshot, ScreenshotError>,
        target: CaptureTarget,
        commands: &mut Commands<UiAction>,
    ) -> Result<(), ViewCaptureError> {
        let image = shot.map_err(ViewCaptureError::Refused)?.image().clone();
        match target {
            CaptureTarget::Clipboard => {
                commands.copy_image(image);
                Ok(())
            }
            CaptureTarget::Png(path) => {
                // One still being written has had a dialog's time to end.
                let before = self.saving.take().map_or(Ok(()), ImageSave::land);
                self.saving = Some(ImageSave::start(image, path, Wake::clone(&self.wake)));
                before
            }
        }
    }

    /// How the save that runs ended, once.
    pub(super) fn poll(&mut self) -> Option<Result<(), ViewCaptureError>> {
        let ended = self.saving.as_ref()?.poll()?;
        self.saving = None;
        Some(ended)
    }
}

/// Ask for an image of the window as this frame paints it.
pub(super) fn ask(target: CaptureTarget, commands: &mut Commands<UiAction>) {
    commands.screenshot(None, move |shot| {
        UiAction::App(AppCommand::View(ViewCommand::Captured { target, shot }))
    });
}

/// [`ask`] for a PNG file a person picks, beside `document`, the open one's path, and named after it.
pub(super) fn ask_file(
    document: Option<&Path>,
    dialogs: &mut Dialogs,
    commands: &mut Commands<UiAction>,
) {
    let stem = document.and_then(Path::file_stem).and_then(OsStr::to_str);
    let name = SavedFile::PNG.file_name(stem.unwrap_or(UNTITLED));
    let start = DialogStart::beside(document).named(name);
    if let Some(path) = dialogs.save_path(SavedFile::PNG, &start) {
        ask(CaptureTarget::Png(path), commands);
    }
}
