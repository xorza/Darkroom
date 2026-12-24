//! Why a clip does not paste.

use thiserror::Error;

use crate::core::edit::error::{EditRefusal, IntentError, MalformedIntent};

/// Why a clip does not paste: its text came from another build, or a hand, and lands an edit the
/// gate does not take. What a widget may never raise is an ordinary case of such a text.
#[derive(Debug, Error, Clone, Copy, PartialEq)]
#[error("the clip does not fit this graph")]
pub(crate) enum PasteError {
    /// Such as a node whose func this library lacks.
    Malformed(#[source] MalformedIntent),
    /// Such as a wire to a port its declaration lacks.
    Refused(#[source] EditRefusal),
}

impl From<IntentError> for PasteError {
    fn from(error: IntentError) -> Self {
        match error {
            IntentError::Malformed(error) => Self::Malformed(error),
            IntentError::Refused(error) => Self::Refused(error),
        }
    }
}
