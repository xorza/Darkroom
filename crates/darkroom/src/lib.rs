//! Darkroom, the node-graph editor: the editor's core and GUI, which the `darkroom` binary
//! launches through [`run`].

#![deny(unsafe_code)]

mod core;
pub mod driver;
mod gui;
mod platform;

use std::path::PathBuf;

use common::{LogOutput, LogRing, Logger};
use palantir::{DebugOverlayConfig, Image, WindowConfig, WinitHost, WinitHostError};

use crate::core::preferences::preferences_store::{OpenedPreferences, PreferencesStore};
use crate::driver::window_link::WindowLink;
use crate::gui::MAIN_WINDOW;
use crate::gui::app::crash_recovery::{LeftCopies, RecoveryInputs};
use crate::gui::app::{App, LaunchInputs};
use crate::gui::dialogs::{DialogFallback, Dialogs, NativeDialogFlag};

pub use crate::gui::app::error::DrivenOpenError;
pub use crate::gui::dialogs::DialogAnswer;

/// Beside the preferences, the folder of the recovery copies.
const RECOVERY_FOLDER: &str = "recovery";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunConfig {
    pub document: Option<PathBuf>,
    /// The diagnostics painted over the editor; none by default, in every build.
    pub overlay: DebugOverlayConfig,
}

/// Launch the Palantir desktop editor. The winit event loop owns the main thread, so this doesn't
/// return until the window closes.
pub fn run(config: RunConfig) -> Result<(), WinitHostError> {
    let preferences = PreferencesStore::open_user(platform::config_dir().as_deref());
    run_with(config, preferences, LeftCopies::Offer, |_| {})
}

/// [`run`], handing `serve` the link a driver on another thread reaches the window through, on
/// the main thread once the app exists and before its first frame. Its preferences are the
/// defaults, kept in memory, as an offscreen driver's are: `crates/darkroom/AGENTS.md`, "The editor
/// harness", "A driven session leaves the preferences file alone". It keeps a recovery copy of the
/// person's edits, and leaves those of crashed sessions to the next [`run`].
pub fn run_driven(
    config: RunConfig,
    serve: impl FnOnce(WindowLink) + 'static,
) -> Result<(), WinitHostError> {
    run_with(
        config,
        PreferencesStore::Memory.open(),
        LeftCopies::Leave,
        serve,
    )
}

/// `preferences` are open before the window exists, so a saved size and position seed it at
/// creation; `App::new` runs after the window is up, too late to size it.
fn run_with(
    config: RunConfig,
    preferences: OpenedPreferences,
    left: LeftCopies,
    serve: impl FnOnce(WindowLink) + 'static,
) -> Result<(), WinitHostError> {
    let RunConfig { document, overlay } = config;
    let recovery = platform::config_dir().map(|folder| RecoveryInputs {
        folder: folder.join(RECOVERY_FOLDER),
        left,
    });
    // Reverse-DNS, and exactly the basename of the launcher entry in
    // `crates/darkroom-app/packaging/linux`: that equality ties the window to the entry, so the
    // shell groups the two and takes the taskbar icon from the entry. A Wayland window has no
    // identity without it.
    let mut window = WindowConfig::new("Darkroom")
        .with_app_id("com.cssodessa.darkroom")
        .with_icon(load_icon());
    if let Some(w) = &preferences.preferences.window {
        window = window.with_inner_size(w.size).with_maximized(w.maximized);
        if let Some(pos) = w.desktop_pos {
            window = window.with_desktop_pos(pos);
        }
    }
    let host = WinitHost::builder(MAIN_WINDOW)
        .window(window)
        .build(move |assets, handle| {
            let native_dialog = NativeDialogFlag::default();
            let dialogs = Dialogs::new(DialogFallback::Native(native_dialog.clone()));
            let app = App::new(
                assets,
                handle.waker(MAIN_WINDOW),
                LaunchInputs {
                    preferences,
                    document,
                    recovery,
                    dialogs,
                    debug_overlay: overlay,
                },
            );
            serve(WindowLink::new(
                handle,
                native_dialog,
                app.quit_flag().clone(),
            ));
            Ok(app)
        })?;

    // Between `build` and `run`: the only point that works on macOS.
    platform::route_opened_documents(host.handle(), App::hand_over);
    host.run()
}

/// The baked-in window icon. macOS ignores per-window icons: its Dock icon comes from the `.app`
/// bundle that `crates/darkroom-app/packaging/macos` makes.
fn load_icon() -> Image {
    static ICON_PNG: &[u8] = include_bytes!("../assets/icons/darkroom-256.png");
    Image::from_png(ICON_PNG).expect("the embedded icon decodes, as a test holds")
}

/// The process's logging: `RUST_LOG`-filtered lines on stderr, and the warnings and errors of every
/// thread in `ring`, for a driver to report. Without `RUST_LOG`, `info`. A second
/// call leaves the first logger in place.
pub fn init_tracing(ring: Option<&LogRing>) {
    Logger::install_from_env("info", LogOutput::Stderr, ring.cloned());
}

#[cfg(feature = "internals")]
pub mod bench;

#[cfg(feature = "internals")]
pub mod internals;

/// The allocator the record-path allocation gate counts through.
#[cfg(test)]
mod counting_allocator {
    use common::internals::alloc_audit::CountingAllocator;

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;
}

#[cfg(test)]
mod tests {
    use glam::UVec2;

    use crate::load_icon;

    #[test]
    fn load_icon_decodes_embedded_png() {
        assert_eq!(load_icon().size(), UVec2::new(256, 256));
    }
}
