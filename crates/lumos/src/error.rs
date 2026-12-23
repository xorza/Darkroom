//! Errors shared across lumos' modules.

use common::CancelToken;
use thiserror::Error;

/// A configuration field whose value falls outside the range its algorithm accepts: which field,
/// what it had to be, what it was. Constraints that are not a range check on one field (two fields
/// that must agree, a per-element check) keep a typed variant on their module's error.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[error(
    "{field} must be {expected}{}, got {value}",
    .bound.map_or_else(String::new, |bound| format!(" ({bound})"))
)]
pub struct InvalidConfigField {
    /// The offending field's name, prefixed with its algorithm when the bare name would not
    /// identify it (`tile_size` names two fields).
    pub field: &'static str,
    /// The accepted range as prose, completing "`<field>` must be …": `"finite and positive"`,
    /// `"between 16 and 256"`.
    pub expected: &'static str,
    /// The rejected value. Integer fields widen into it exactly: counts stay far below 2^53.
    pub value: f64,
    /// The other operand when `expected` names a second field rather than a constant bound.
    pub bound: Option<f64>,
}

/// Returned by a decode or demosaic stage that saw its cancel token set. A marker only: the
/// partial buffers are dropped, and the caller reports the cancellation as its own error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cancelled;

impl Cancelled {
    /// `Err(Cancelled)` once `cancel` is set, so a long walk can `?` its way out between chunks.
    pub(crate) fn check(cancel: &CancelToken) -> Result<(), Self> {
        if cancel.is_cancelled() {
            Err(Self)
        } else {
            Ok(())
        }
    }
}
