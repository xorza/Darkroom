//! [`HeldAsks`]: the asks that wait for the edit a field holds.

use std::mem;
use std::path::PathBuf;

use palantir::widget::Recorder;
use palantir::{TextEdit, Window};

use crate::core::io::document;
use crate::core::io::document::error::DocumentLoadError;
use crate::gui::ui_action::UiAction;

/// What `App::update` is asked: it reads, saves or replaces what a field being edited is about to
/// hand over, so it runs in the frame after the field has. `crates/darkroom/AGENTS.md`, "Input",
/// "An ask commits the open edit first".
#[derive(Debug)]
pub(crate) enum HeldAsk {
    Action(UiAction),
    /// The archive at `path` is unpacked, to take the open document's place.
    LandOpen {
        path: PathBuf,
        loaded: Result<Box<document::LoadedFile>, DocumentLoadError>,
    },
    /// The export a quit waited for is written.
    LandQuit,
}

/// Bounded by what one frame's input and landed jobs ask, as each frame hands the last one's back.
#[derive(Debug, Default)]
pub(crate) struct HeldAsks {
    waiting: Vec<HeldAsk>,
    /// Those the last record had the field commit for.
    ready: Vec<HeldAsk>,
    /// The driver asks for the commit too, with nothing held for it.
    commit_asked: bool,
}

impl HeldAsks {
    /// Hold `ask` where a field is being edited or an ask waits already, so they keep their order;
    /// gives it back to answer now where it need not wait.
    pub(crate) fn hold(&mut self, window: &Window, ask: HeldAsk) -> Option<HeldAsk> {
        if matches!(&ask, HeldAsk::Action(action) if action.keeps_edit()) {
            return Some(ask);
        }
        if self.waiting.is_empty() && TextEdit::open_field(window).is_none() {
            return Some(ask);
        }
        self.waiting.push(ask);
        None
    }

    pub(crate) const fn ask_commit(&mut self) {
        self.commit_asked = true;
    }

    /// Have the field commit in the record that starts, for what waits, which the next frame
    /// answers.
    pub(crate) fn commit(&mut self, ui: &mut Recorder) {
        if mem::take(&mut self.commit_asked) || !self.waiting.is_empty() {
            // `false` for a field that just lost the focus, which commits as it records.
            TextEdit::request_commit(ui);
            ui.request_repaint();
            self.ready.append(&mut self.waiting);
        }
    }

    /// Take those to answer, in the order asked.
    pub(crate) fn take_ready(&mut self) -> Vec<HeldAsk> {
        mem::take(&mut self.ready)
    }
}
