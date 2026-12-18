//! Shared leaf utilities: the pieces more than one crate in the workspace
//! needs and none of them owns. It depends on nothing in-tree, so everything
//! here has to make sense without knowing what a node graph or an image is.
//!
//! The published surface is narrower than the export list looks: most names are reached through a
//! handful of entry points rather than imported:
//!
//! - [`CancelToken`] — cooperative cancellation, shared across worker threads.
//! - [`SerdeFormat`] and its [`serialize`](SerdeFormat::serialize) /
//!   [`deserialize`](SerdeFormat::deserialize) — the one format-tagged codec
//!   every document and sidecar in the workspace is written with;
//!   [`serialize_into`](SerdeFormat::serialize_into) appends to a buffer the
//!   caller keeps.
//!   [`SerializeError`] and [`DeserializeError`] appear in those signatures;
//!   nothing imports them to construct one.
//! - [`Introspect`] / [`IntrospectEnum`] and the [`FieldDesc`] … [`FieldValue`]
//!   vocabulary — generic struct description, which is how a config struct
//!   becomes editor UI. Under the `introspect-derive` feature the matching
//!   derives expand to `::common::…` paths through every one of them, so
//!   [`IntrospectInteger`], [`IntrospectFloat`] and [`IntrospectError`] are
//!   exported for generated code to name rather than for hand-written `use`s.
//! - [`JsonSchema`], in [`json_schema`], for a tool's input as its caller writes it; derived under
//!   the `json-schema-derive` feature.
//! - The one route outside `common` to what the program does beyond its own memory:
//!   [`fs`] for the file system, with atomic publication, [`FileIdentity`], [`TempDir`] and,
//!   beside it, [`MappedFile`] and [`ScratchFile`]; [`env`](mod@env) for the environment;
//!   [`process`] for other processes; [`thread`], [`task`] and [`BgRuntime`] for a new
//!   thread or runtime; [`par`] for parallel work; [`SystemMemory`], [`ProcessMemory`],
//!   [`FileSystem`] and [`UserCache`] for what the system states. The workspace's `clippy.toml`
//!   refuses the direct calls everywhere else.
//! - Parallel work: [`par`] starts every parallel loop, and panics when a loop's body would start
//!   another; [`PerWorker`] is the scratch such a body takes.
//!
//! [`ErrorChain`] is how every report prints an error: the error and each cause under it.
//! [`Id`], [`FloatExt`], [`Libm`] and [`is_debug`] stand on their own, as do [`Buffer2`], the row-major 2D
//! grid, and its geometry: [`USize2`] and [`USizeRect2`], with points as `glam`'s `USizeVec2`.
//! `glam` is re-exported whole, as those signatures name its types.
//! `TempFile` and the `internals` module are test scaffolding, gated behind
//! the `internals` feature so they never enter a release build, as is `bench`, the policy every
//! crate's benches share: a case's kind and the sampling of its group.

#![deny(unsafe_code)]
// The one `thread_local!` is test-only: `WorkerPool` marks the worker whose body is top-level code.
// An item-position macro's lint level is read at the crate root.
#![cfg_attr(
    feature = "internals",
    expect(
        clippy::disallowed_types,
        reason = "`WorkerPool` marks its top-level worker in a thread-local: rayon runs the body, \
                  with no owner to carry the mark"
    )
)]

// Type-holding modules are private, surfaced by the `pub use`s below; free-function namespaces
// stay `pub`.

#[cfg(feature = "internals")]
pub mod bench;
pub mod env;
pub mod fs;
#[cfg(feature = "internals")]
pub mod internals;
pub mod json_schema;
pub mod par;
pub mod process;
pub mod task;
pub mod thread;

mod bg_runtime;
mod buffer2;
mod cancel_token;
mod error_chain;
mod float_ext;
mod id;
mod introspect;
mod libm_ext;
mod logging;
mod mutex_ext;
#[expect(unsafe_code, reason = "memory maps and the OS calls behind them")]
mod platform;
mod rng;
mod serde;
mod usize2;
mod usize_rect2;

pub use bg_runtime::{BgRuntime, BgThreads};
pub use buffer2::Buffer2;
pub use cancel_token::CancelToken;
pub use error_chain::ErrorChain;
pub use float_ext::FloatExt;
pub use fs::file_identity::{FileId, FileIdentity};
pub use fs::temp_dir::TempDir;
pub use glam;
pub use id::Id;
#[cfg(feature = "internals")]
pub use internals::temp_file::TempFile;
#[cfg(feature = "internals")]
pub use internals::unreadable::Unreadable;
pub use libm_ext::{Libm, LibmVec2};
pub use logging::log_ring::LogRing;
pub use logging::logger::{LogOutput, Logger};
pub use platform::{
    Eviction, FileSystem, MappedFile, ProcessMemory, ScratchFile, SystemMemory, UserCache,
};
// The derives share their traits' names in the macro namespace, so one name exports both.
#[cfg(feature = "json-schema-derive")]
pub use common_derive::JsonSchema;
#[cfg(feature = "introspect-derive")]
pub use common_derive::{Introspect, IntrospectEnum};
pub use introspect::{
    FieldDesc, FieldKind, FieldValue, FloatKind, IntegerKind, IntegerValue, Introspect,
    IntrospectEnum, IntrospectError, IntrospectFloat, IntrospectInteger,
};
pub use json_schema::JsonSchema;
pub use mutex_ext::{CondvarExt, MutexExt};
pub use par::per_worker::PerWorker;
#[cfg(feature = "internals")]
pub use par::worker_pool::WorkerPool;
pub use rng::Rng;
pub use serde::hex_bytes;
pub use serde::serde_format::SerdeFormat;
pub use serde::{DeserializeError, SerializeError};
pub use usize_rect2::USizeRect2;
pub use usize2::USize2;

/// Whether this build has debug assertions on: the one switch every debug-only self-check in the
/// workspace is gated on.
pub const fn is_debug() -> bool {
    cfg!(debug_assertions)
}

// Lets `common-derive`'s generated `::common::…` paths resolve inside `common`, whose only derive
// users are its own tests.
#[cfg(test)]
extern crate self as common;
