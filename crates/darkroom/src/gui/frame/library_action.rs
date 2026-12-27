//! [`LibraryAction`]: what the band over a compound's pane asks of the library.

/// What a chip of a compound pane's band does between the compound and the library, answered by the
/// pane, which knows where the two stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LibraryAction {
    /// Give the instance the pane is shown through a copy of its own.
    MakeUnique,
    /// Put the library's definition in place of this one.
    Update,
    /// Follow the library, or stop.
    SetFollows(bool),
    /// Ask whether to publish, or take the question back where it stands.
    AskPublish,
    /// Publish, the question answered.
    Publish,
    CancelPublish,
}
