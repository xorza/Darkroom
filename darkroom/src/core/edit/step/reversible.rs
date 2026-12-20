//! The contract every kind of undo step answers.

use scenarium::GraphId;

use crate::core::document::Document;
use crate::core::edit::edit_facts::EditFacts;
use crate::core::edit::step::change::Direction;

/// One reversible edit primitive: a slot the document holds, plus what it held before the edit
/// and after it.
///
/// **This trait is the checklist for a new kind of edit.** Everything the pipeline wants to know
/// about a kind is answered in its own `impl`, and no question has a default, so a kind that
/// forgets one does not compile. Implementors are the payload structs behind
/// [`UndoStep`](crate::core::edit::step::undo_step::UndoStep)'s variants.
pub(super) trait Reversible {
    /// Write one half of this step into `graph` of `document`: the "to" half going forward, the
    /// "from" half going back. One direction-parameterised write rather than an `apply`/`revert`
    /// pair, which would drift.
    ///
    /// Applying then reverting must leave `document` exactly as found: the history reverts each
    /// step against the document its own apply produced, and steps that check themselves against
    /// what they overwrite rely on it.
    fn write(&self, document: &mut Document, graph: GraphId, dir: Direction);

    /// Whether writing either half would leave the document unchanged. Filtered out at commit so
    /// no Ctrl+Z appears to do nothing.
    fn is_noop(&self) -> bool;

    /// Whether replaying this changes saved document content, as opposed to navigation (camera,
    /// selection, stacking) not worth a save prompt on exit. Drives `OpenDocument::is_dirty`.
    fn dirties_document(&self) -> bool;

    /// What replaying this changes of the document's shape. The node set fact also sweeps the
    /// canvas's node caches, so a false one leaves a removed node's entries.
    fn facts(&self) -> EditFacts;
}
