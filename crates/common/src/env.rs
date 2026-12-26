//! The process environment: the one route to it outside `common`, as `clippy.toml` holds.

#![expect(
    clippy::disallowed_methods,
    reason = "the one route to the environment"
)]

use std::ffi::OsString;
use std::path::PathBuf;

pub fn var_os(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

pub fn temp_dir() -> PathBuf {
    std::env::temp_dir()
}
