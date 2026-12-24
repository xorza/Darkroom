//! [`ReadAt`]: when a value read off the definitions was read.

/// The state of the document's definitions and of the library folder a value was read off: while
/// both stand, so does the value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReadAt {
    /// [`OpenDocument::definition_revision`](crate::core::open_document::OpenDocument::definition_revision).
    pub(super) definitions: u64,
    /// [`SharedLibrary::generation`](crate::core::shared_library::SharedLibrary::generation).
    pub(super) scan: u64,
}
