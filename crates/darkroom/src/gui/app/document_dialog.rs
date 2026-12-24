//! [`DocumentDialog`]: the dialog over the open document.

use crate::gui::app::conflict_dialog::ConflictPrompt;
use crate::gui::app::discard_dialog::DiscardPrompt;
use crate::gui::app::export_dialog::ExportDialog;
use crate::gui::app::recover_dialog::RecoverPrompt;
use crate::gui::app::replace_dialog::ReplaceDialog;

/// The dialog over the open document: one at a time, held by its
/// [`Session`](crate::gui::app::session::Session), so gone with the document it asks about, and a
/// newer one replaces it.
///
/// Refused: a field each on `App`, reset as a document is adopted, which the next dialog forgets
/// again and which let an export outlive its document.
#[derive(Debug)]
pub(super) enum DocumentDialog {
    Discard(DiscardPrompt),
    /// The file changed on disk since it was opened.
    Conflict(ConflictPrompt),
    /// A crashed session left unsaved work.
    Recover(RecoverPrompt),
    Export(ExportDialog),
    Replace(ReplaceDialog),
}
