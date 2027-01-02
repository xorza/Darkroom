//! [`Stage`]: the bundle the update hands down. A level that answers takes one, adds to its context
//! and hands it on.

use palantir::{Commands, Window};

use crate::core::status_log::StatusLog;
use crate::gui::frame::requests::Requests;
use crate::gui::ui_action::UiAction;

/// What one level of the update takes: what it reads, the editor's in `ctx` and the last record's
/// in `window`, where it puts what it asks for, of the editor in `out` and of palantir in
/// `commands`, and the `status` log, so that an outcome is said where it is known. A level adds to
/// `ctx` and hands the rest down through [`Self::with`]. The record asks for nothing but through
/// its rows, so it takes the context alone.
///
/// The fields are public so a function borrows them apart. Refused: `out` and `commands` inside the
/// `Copy` context chain, which takes `Copy` from every context; an argument for each, which every
/// level between the app and a gesture passed on unread.
#[derive(Debug)]
pub(crate) struct Stage<'a, C> {
    pub(crate) ctx: C,
    pub(crate) window: &'a Window,
    pub(crate) out: &'a mut Requests,
    pub(crate) status: &'a mut StatusLog,
    pub(crate) commands: &'a mut Commands<UiAction>,
}

impl<C> Stage<'_, C> {
    /// This stage for the level below, which reads `ctx`.
    pub(crate) const fn with<N>(&mut self, ctx: N) -> Stage<'_, N> {
        Stage {
            ctx,
            window: self.window,
            out: &mut *self.out,
            status: &mut *self.status,
            commands: &mut *self.commands,
        }
    }
}
