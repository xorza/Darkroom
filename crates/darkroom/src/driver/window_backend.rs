//! [`WindowBackend`]: the editor in the desktop window on the main thread, reached from the
//! driver's thread in real time through palantir's [`Remote`]. `crates/darkroom/AGENTS.md`, "The
//! editor harness", "One driver, two backends".

use std::path::PathBuf;
use std::time::Duration;

use palantir::{AgentWindow, InspectedWidget, Remote, Ui};

use crate::driver::action::Play;
use crate::driver::error::DriverError;
use crate::driver::window_link::WindowLink;
use crate::gui::MAIN_WINDOW;
use crate::gui::app::{App, UnsavedEdits};

/// The link to the window, and the remote that plays and reads it.
#[derive(Debug)]
pub(crate) struct WindowBackend {
    link: WindowLink,
    remote: Remote<App>,
}

impl WindowBackend {
    pub(crate) fn new(link: WindowLink) -> Self {
        let remote = link
            .handle
            .remote(MAIN_WINDOW)
            .with_blocked(link.native_probe());
        Self { link, remote }
    }

    pub(crate) const fn remote(&mut self) -> &mut Remote<App> {
        &mut self.remote
    }

    /// `f` run on the main thread between two of the window's frames, against the last. A panic in
    /// it is the window's, which ends the process as any panic on that thread does.
    pub(crate) fn with_app<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut App, &Ui) -> R + Send + 'static,
    ) -> Result<R, DriverError> {
        self.remote
            .query(move |app, ui| f(app, ui))
            .map_err(|error| DriverError::played("the query", error))
    }

    /// Play `action` as palantir's remote plays it, settling after each step, the previews
    /// converting included ([`App::is_busy`](palantir::App::is_busy)). A step that quits the
    /// editor ends with [`DriverError::Quit`].
    pub(crate) fn play(&mut self, action: &Play) -> Result<u32, DriverError> {
        let played = self
            .remote
            .play(std::slice::from_ref(action))
            .map_err(|failed| DriverError::played(&format!("{action:?}"), failed.source));
        self.running()?;
        played
    }

    pub(crate) fn widgets(
        &mut self,
        filter: Option<&str>,
    ) -> Result<Vec<InspectedWidget>, DriverError> {
        self.remote
            .widgets(filter)
            .map_err(|error| DriverError::played("the widget list", error))
    }

    /// Lose the window host's device between two frames; the next settle waits for the host's new
    /// one.
    pub(crate) fn lose_device(&mut self) -> Result<(), DriverError> {
        self.remote
            .lose_device()
            .map_err(|error| DriverError::played("the device loss", error))
    }

    /// Refuse to go on once the editor quit, as File ▸ Quit and Ctrl+Q do, or its window
    /// closed otherwise: the session ends with it.
    pub(crate) fn running(&self) -> Result<(), DriverError> {
        if self.link.quit.is_raised() {
            Err(DriverError::Quit)
        } else if self.link.handle.is_open(MAIN_WINDOW) {
            Ok(())
        } else {
            Err(DriverError::WindowClosed)
        }
    }

    /// Open `document` in the window, or a new document for none, as File ▸ Open and File ▸ New
    /// do, refusing to discard unsaved edits. The count is read where it opens, as the window
    /// runs frames between two queries.
    pub(crate) fn open(&mut self, document: Option<PathBuf>) -> Result<u64, DriverError> {
        let opened = self.with_app(move |app, _| {
            match &document {
                Some(document) => app.open_driven(document, UnsavedEdits::Refuse),
                None => app.new_driven(UnsavedEdits::Refuse),
            }
            .map(|()| app.runs_asked())
        })?;
        Ok(opened?)
    }

    /// palantir's settle of the window: a frame that saw every sent event, asks no repaint and
    /// finds no preview converting, bounded in real time. A frame that quits the editor ends the
    /// step with [`DriverError::Quit`].
    pub(crate) fn settle(&mut self, step: &str) -> Result<u32, DriverError> {
        self.running()?;
        let settled = self.remote.settle();
        self.running()?;
        settled.map_err(|error| DriverError::played(step, error))
    }

    /// [`Self::settle`] for at most `limit` of real time; whether the window settled in it.
    pub(crate) fn settle_within(
        &mut self,
        step: &str,
        limit: Duration,
    ) -> Result<bool, DriverError> {
        self.running()?;
        let settled = self.remote.settle_within(limit);
        self.running()?;
        DriverError::settled(step, settled)
    }
}
