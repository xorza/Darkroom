//! Other processes: the one route to starting one outside `common`, as `clippy.toml` holds.

#![expect(
    clippy::disallowed_types,
    reason = "the one route to starting a process"
)]

use std::ffi::OsStr;
use std::io;
use std::process::{Command, Output};

use crate::platform;

/// Open `url` with the program the user's desktop opens it with and leave it running.
/// `on_failure` hears a failure, now or from another thread when the program ends, as no system
/// answers at once for all of them. Refused: logging here, as this crate has no logger.
pub fn open_url(url: &str, on_failure: impl FnOnce(io::Error) + Send + 'static) {
    platform::open_url(url, on_failure);
}

/// Reach the terminal that started this binary, which a Windows GUI binary would not. Call it
/// first in `main`, ahead of any output.
pub fn attach_parent_console() {
    platform::attach_parent_console();
}

/// Run `program` with `args` and the inherited environment plus `envs`, as `Command::output`.
pub fn output(
    program: impl AsRef<OsStr>,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    envs: impl IntoIterator<Item = (impl AsRef<OsStr>, impl AsRef<OsStr>)>,
) -> io::Result<Output> {
    Command::new(program).args(args).envs(envs).output()
}
