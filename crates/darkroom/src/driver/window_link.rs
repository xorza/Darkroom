//! [`WindowLink`]: the editor in the desktop window on the main thread, as a driver on another
//! thread reaches it, in real time through palantir's [`Remote`]. `crates/darkroom/AGENTS.md`, "The
//! editor harness", "One driver, two backends".

use palantir::{HostHandle, Remote};

use crate::gui::MAIN_WINDOW;
use crate::gui::app::App;
use crate::gui::app::quit_flag::QuitFlag;
use crate::gui::dialogs::NativeDialogFlag;

/// The window's host handle, the remote that plays and reads the window, and the flag the app
/// raises when it quits. Made by [`crate::run_driven`] once the app exists.
#[derive(Debug)]
pub struct WindowLink {
    handle: HostHandle<App>,
    remote: Remote<App>,
    quit: QuitFlag,
}

impl WindowLink {
    /// `native_dialog` is what the app raises while a native dialog holds the main thread, which a
    /// wait of the remote asks.
    pub(crate) fn new(
        handle: HostHandle<App>,
        native_dialog: NativeDialogFlag,
        quit: QuitFlag,
    ) -> Self {
        let remote = handle
            .remote(MAIN_WINDOW)
            .with_blocked(move || native_dialog.is_raised());
        Self {
            handle,
            remote,
            quit,
        }
    }

    pub(crate) const fn remote(&mut self) -> &mut Remote<App> {
        &mut self.remote
    }

    pub(crate) const fn quit_flag(&self) -> &QuitFlag {
        &self.quit
    }

    pub(crate) fn is_open(&self) -> bool {
        self.handle.is_open(MAIN_WINDOW)
    }

    pub(crate) fn is_hidden(&self) -> bool {
        self.handle.is_hidden(MAIN_WINDOW)
    }

    /// Have the window's thread drop the dialog answers no dialog took when it next runs, with no
    /// wait for it.
    pub(crate) fn drop_unanswered_later(&self) {
        // A loop that ended runs no dialog.
        self.handle
            .run_on_main(|app| {
                app.dialogs_mut().drop_unanswered();
            })
            .ok();
    }
}
