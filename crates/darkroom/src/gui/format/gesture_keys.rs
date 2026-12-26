//! [`GestureKeys`]: what a pointer gesture is reached by, written as the host writes a chord.

use std::fmt;
use std::fmt::{Display, Formatter};

use palantir::ShortcutMods;

/// The modifiers a pointer gesture holds and the pointer's part of it, as `Ctrl+Shift+drag`, or
/// `⇧⌘ drag` where the host writes a chord in symbols. The reference and the status bar's hints
/// read it, so a gesture's keys never render two ways.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GestureKeys {
    pub(crate) mods: ShortcutMods,
    /// The pointer's part: a click or a drag, and with which button.
    pub(crate) pointer: &'static str,
}

impl Display for GestureKeys {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.mods.gesture(self.pointer).fmt(f)
    }
}
