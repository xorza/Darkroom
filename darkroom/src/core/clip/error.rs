//! Why a clip does not paste.

use thiserror::Error;

use crate::core::edit::error::IntentError;

/// Why a clip does not paste: its text came from another build, or a hand, and lands an edit the
/// gate does not take, such as a node whose func this library lacks or a wire to a port its
/// declaration lacks.
#[derive(Debug, Error)]
#[error("the clip does not fit this graph")]
pub(crate) struct PasteError(#[source] pub(crate) IntentError);
