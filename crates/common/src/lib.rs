//! Shared utilities independent of the graph and image crates.
//!
//! Workspace I/O and thread creation go through `common`, enforced by `clippy.toml`. [`par`]
//! rejects nested parallel loops so [`PerWorker`] scratch stays exclusive.
//!
//! [`SerdeFormat`] handles documents and sidecars. [`Introspect`] maps config fields to editor
//! controls, and [`JsonSchema`] describes tool inputs. Their derives use the `introspect-derive`
//! and `json-schema-derive` features respectively.
//!
//! `internals` enables test fixtures and shared benchmark policy.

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
pub use fs::file_lock::FileLock;
pub use fs::folder_watch::{FolderWatch, FolderWatchError, WatchDepth};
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
    FieldDesc, FieldKind, FieldSpan, FieldValue, FloatKind, IntegerKind, IntegerValue, Introspect,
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

/// Whether this build has debug assertions on: the one switch every debug-only self-check uses.
pub const fn is_debug() -> bool {
    cfg!(debug_assertions)
}

// Lets `common-derive`'s generated `::common::…` paths resolve inside `common`, whose only derive
// users are its own tests.
#[cfg(test)]
extern crate self as common;
