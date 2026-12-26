//! What a node's declaration and its invocation reject.
//!
//! [`FuncValidationError`] is a registration failure, caught when a library is assembled.
//! [`InvokeError`] is what a lambda hands back at run time; the executor attributes it to the node
//! and keeps going.

use thiserror::Error;

use std::error;

use crate::decl::func::refused_value::RefusedValue;
use crate::decl::ports::error::PortsError;
use crate::identity::FuncId;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FuncValidationError {
    /// The id is nil, so it names nothing; [`FuncBuilder::build`](crate::FuncBuilder::build)
    /// names the declaration by its name instead.
    #[error("function id must not be nil")]
    NilId,
    /// A pure func with no outputs and no sink computes nothing anyone reads and has no effect.
    #[error("function {func_id:?} is pure with no outputs and is no sink, so it does nothing")]
    PureWithoutEffect { func_id: FuncId },
    #[error("function {func_id:?} declares a port no declaration may hold")]
    Ports {
        func_id: FuncId,
        #[source]
        error: PortsError,
    },
    /// An output's type is what a wire into an input is checked against; `Any` passes every check.
    #[error("function {func_id:?} output {output_idx} is declared `Any`")]
    AnyOutput { func_id: FuncId, output_idx: usize },
}

#[derive(Debug, Error)]
pub enum InvokeError {
    /// A failure of the code the lambda called, kept whole with its source chain.
    #[error(transparent)]
    External(Box<dyn error::Error + Send + Sync>),
    #[error("input {idx} must be {expected}, got {actual}")]
    InvalidInput {
        idx: usize,
        expected: &'static str,
        actual: RefusedValue,
    },
    /// The lambda bailed because the run was cancelled. The executor maps this to
    /// [`RunError::Cancelled`](crate::RunError), not a node failure: the node's output is dropped
    /// so it re-runs. A lambda doing cancellable work returns this when it sees the cancel token.
    #[error("cancelled")]
    Cancelled,
}

impl InvokeError {
    pub fn external(error: impl error::Error + Send + Sync + 'static) -> Self {
        Self::External(Box::new(error))
    }

    pub fn invalid_input(
        idx: usize,
        expected: &'static str,
        actual: impl Into<RefusedValue>,
    ) -> Self {
        Self::InvalidInput {
            idx,
            expected,
            actual: actual.into(),
        }
    }
}

pub type InvokeResult<T> = Result<T, InvokeError>;
