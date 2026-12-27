//! [`ViewCapture`]: an image of the window the user asked for, from the command to the frame its
//! screenshot lands in.

use std::path::PathBuf;

use crate::gui::ui_action::Ui;

use crate::gui::app::screenshot_ask::{Landed, ScreenshotAsk};

/// Where a captured image goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CaptureTarget {
    Clipboard,
    /// A PNG file.
    Png(PathBuf),
}

/// A capture waiting on its screenshot, asked of the frame once. The image lands a frame or more
/// after the ask, so the target waits here.
#[derive(Debug)]
pub(crate) struct ViewCapture {
    target: CaptureTarget,
    asked: ScreenshotAsk,
}

impl ViewCapture {
    pub(crate) const fn new(target: CaptureTarget) -> Self {
        Self {
            target,
            asked: ScreenshotAsk::Unasked,
        }
    }

    pub(crate) fn ask(&mut self, ui: &mut Ui) {
        self.asked.ask(ui, None);
    }

    pub(crate) fn landed<'c>(&self, ui: &'c Ui) -> Option<Landed<'c>> {
        self.asked.landed(ui)
    }

    pub(crate) fn into_target(self) -> CaptureTarget {
        self.target
    }
}
