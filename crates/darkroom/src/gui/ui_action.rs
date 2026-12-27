//! What a row of the editor's records gives, and the [`Ui`] that names it.

use std::convert::Infallible;

/// Nothing: no widget of the editor has a row yet.
pub(crate) type UiAction = Infallible;

pub(crate) type Ui = palantir::Ui<UiAction>;
