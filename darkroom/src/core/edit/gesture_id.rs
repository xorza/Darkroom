//! The identity of one held gesture.

/// Identifies a gesture across frames so undo folds it into one entry. The default precedes
/// every id minted by [`DocumentQueue::open_gesture`] and identifies no gesture.
///
/// [`DocumentQueue::open_gesture`]: crate::core::edit::document_queue::DocumentQueue::open_gesture
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GestureId(u64);

impl GestureId {
    pub(crate) const fn next(self) -> Self {
        Self(self.0 + 1)
    }
}
