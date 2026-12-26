use thiserror::Error;

use crate::decl::func::error::InvokeError;
use crate::decl::func::refused_value::RefusedValue;
use crate::identity::program_id::ProgramId;

/// A plan or run failure reported by the worker as
/// [`WorkerError::Exec`](crate::worker::error::WorkerError::Exec). A single node's failure is a
/// [`RunError`] in its [`NodeStatus`](crate::exec::report::node_status::NodeStatus) row.
#[derive(Debug, Error)]
pub enum ExecError {
    /// An execution-node seed is absent from the installed program; a stale identity fails the
    /// run rather than being skipped.
    #[error("node seed {program_id:?} not found in the compiled program")]
    NodeSeedNotFound { program_id: ProgramId },
}

/// A **single node's** run-time failure, reported in its
/// [`NodeStatus`](crate::exec::report::node_status::NodeStatus) row as
/// [`NodeExecStatus::Errored`](crate::exec::report::node_status::NodeExecStatus::Errored). It
/// names no node or func: it is read beside the row's `ProgramId`.
#[derive(Debug, Error)]
pub enum RunError {
    /// The lambda failed, with the error it returned.
    #[error(transparent)]
    Invoke(InvokeError),
    #[error("skipped: an upstream dependency errored")]
    SkippedUpstream,
    /// The node this one shares its result with failed, so this one would fail alike.
    #[error("skipped: an identical node failed")]
    SkippedTwin,
    /// A disk blob the resolver verified by header no longer loaded when the run loop reached the
    /// node. The reuse verdict already cut this node's producers, so the run can't recompute it;
    /// the undecodable blob is dropped, so the next run misses cleanly.
    #[error("the node's cached output could not be loaded")]
    CacheLoadFailed,
    #[error("demanded outputs {outputs:?} were left unbound")]
    OutputsNotProduced { outputs: Vec<usize> },
    /// A lambda wrote a value its output's declared type does not hold: the producer's fault,
    /// reported against it.
    #[error("outputs {outputs:?} hold values their declared types do not")]
    OutputType { outputs: Vec<usize> },
    /// A path input holds a [`PathForm::Foreign`](crate::data::path_form::PathForm::Foreign) path,
    /// as a document saved on another system can. Refused before the lambda runs: this system
    /// would read it as something else, as Windows reads `/data/a.fit` on the current drive.
    #[error("\"{input}\" names {path:?}, a path this system cannot read as written")]
    ForeignPath { input: String, path: String },
    /// A required input of one file holds the empty path it starts with. Refused before the lambda
    /// runs, which would blame the path for having no extension.
    #[error("\"{input}\" names no file yet")]
    UnsetPath { input: String },
    /// An integer input was wired a float with no integer: a NaN, an infinity, or one outside
    /// `i64`'s range. Refused before the lambda runs, as any integer in its place is a guess.
    #[error("\"{input}\" must be an integer, got {value:?}")]
    NotAnInteger { input: String, value: f64 },
    /// The lambda refused what an input holds
    /// ([`InvokeError::InvalidInput`]), the input named as the editor shows it.
    #[error("\"{input}\" must be {expected}, got {actual}")]
    InvalidInput {
        input: String,
        expected: &'static str,
        actual: RefusedValue,
    },
    #[error("cancelled before completing")]
    Cancelled,
}

pub type ExecResult<T> = Result<T, ExecError>;
