use thiserror::Error;

use crate::decl::func::error::InvokeError;
use crate::identity::program_id::ProgramId;

/// A plan or run failure reported by the worker as
/// [`WorkerError::Exec`](crate::worker::error::WorkerError::Exec). A single node's failure
/// is a [`RunError`] in its [`NodeStatus`](crate::exec::report::node_status::NodeStatus) row.
#[derive(Debug, Error)]
pub enum ExecError {
    /// An execution-node seed is absent from the installed compiled program. A stale
    /// identity fails the run rather than being silently skipped.
    #[error("node seed {program_id:?} not found in the compiled program")]
    NodeSeedNotFound { program_id: ProgramId },
}

/// A **single node's** run-time failure, reported in that node's one
/// [`NodeStatus`](crate::exec::report::node_status::NodeStatus) row as
/// [`NodeExecStatus::Errored`](crate::exec::report::node_status::NodeExecStatus::Errored).
/// Unlike [`ExecError`](enum@ExecError), this concerns one node. It names no node or func:
/// it is read beside the row's `ProgramId`.
#[derive(Debug, Error)]
pub enum RunError {
    /// The lambda failed, with the error it returned.
    #[error(transparent)]
    Invoke(InvokeError),
    #[error("skipped: an upstream dependency errored")]
    SkippedUpstream,
    /// A disk blob the resolver verified by header no longer loaded when the run loop
    /// reached the node — deleted or corrupted in between. The reuse verdict already cut
    /// this node's producers, so the run can't fall back to recomputing it; the undecodable
    /// blob is dropped, so the next run misses cleanly.
    #[error("the node's cached output could not be loaded")]
    CacheLoadFailed,
    #[error("demanded outputs {outputs:?} were left unbound")]
    OutputsNotProduced { outputs: Vec<usize> },
    /// A lambda wrote a value its output's declared type does not hold: the producer's fault,
    /// reported against it, where a consumer reading the value as declared would panic.
    #[error("outputs {outputs:?} hold values their declared types do not")]
    OutputType { outputs: Vec<usize> },
    /// A path input holds a [`PathForm::Foreign`](crate::data::path_form::PathForm::Foreign) path,
    /// as a document saved on another system can. Refused before the lambda runs: this system
    /// would read it as something else, as Windows reads `/data/a.fit` on the current drive.
    #[error("input {idx} names {path:?}, a path this system cannot read as written")]
    ForeignPath { idx: usize, path: String },
    #[error("cancelled before completing")]
    Cancelled,
}

pub type ExecResult<T> = Result<T, ExecError>;
