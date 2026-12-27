//! What every UI surface speaks: the frame's read-only context chain ([`app_ctx`], [`doc_ctx`]),
//! the bundle each level hands down ([`stage`]), what a record takes past it ([`window_parts`],
//! [`requests`]), and the commands a surface raises for the shell ([`app_command`],
//! [`canvas_action`], [`dialog_choice`], [`library_action`], [`pane_ask`], [`view_framing`]). Data
//! only: the levels that act on it import it, and it imports none of them.
//!
//! A level takes `(ui, stage)`, on the input stage and on the record path alike. It adds to its
//! stage's context and hands it down, and nothing returns upward.

pub(crate) mod app_command;
pub(crate) mod app_ctx;
pub(crate) mod canvas_action;
pub(crate) mod dialog_choice;
pub(crate) mod doc_ctx;
pub(crate) mod library_action;
pub(crate) mod pane_ask;
pub(crate) mod requests;
pub(crate) mod stage;
pub(crate) mod view_framing;
pub(crate) mod window_parts;
