//! [`WindowBackend`]: the editor in the desktop window on the main thread, reached from the
//! driver's thread in real time through palantir's [`Remote`]. `crates/darkroom/AGENTS.md`, "The
//! editor harness", "One driver, two backends".

use palantir::Remote;

use crate::driver::window_link::WindowLink;
use crate::gui::MAIN_WINDOW;
use crate::gui::app::App;
use crate::gui::app::quit_flag::QuitFlag;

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

    pub(crate) const fn quit_flag(&self) -> &QuitFlag {
        &self.link.quit
    }

    pub(crate) fn is_open(&self) -> bool {
        self.link.handle.is_open(MAIN_WINDOW)
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.link.handle.is_hidden(MAIN_WINDOW)
    }

    /// Have the window's thread drop the dialog answers no dialog took when it next runs, with no
    /// wait for it.
    pub(crate) fn drop_unanswered_later(&self) {
        // A loop that ended runs no dialog.
        self.link
            .handle
            .run_on_main(|app| {
                app.dialogs_mut().drop_unanswered();
            })
            .ok();
    }
}
