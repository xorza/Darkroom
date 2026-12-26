//! [`HeldAsk`]: an ask that waits for the edit a field holds.

use std::path::PathBuf;

use crate::core::io::document;
use crate::core::io::document::error::DocumentLoadError;
use crate::gui::command::Command;
use crate::gui::frame::app_command::AppCommand;

/// An ask raised ahead of the record while a field is edited: it reads, saves or replaces what the
/// field is about to hand over, so it runs once the field has. `crates/darkroom/AGENTS.md`,
/// "Input", "An ask commits the open edit first".
#[derive(Debug)]
pub(crate) enum HeldAsk {
    /// A command by its chord.
    Chord(Command),
    /// The window's close button, or a document the desktop hands over.
    App(AppCommand),
    /// The archive at `path` is unpacked, to take the open document's place.
    LandOpen {
        path: PathBuf,
        loaded: Result<Box<document::LoadedFile>, DocumentLoadError>,
    },
    /// The export a quit waited for is written.
    LandQuit,
}
