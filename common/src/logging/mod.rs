//! [`Logger`](logger::Logger) filters `tracing` and `log` by `RUST_LOG` and retains warnings and
//! errors in [`LogRing`](log_ring::LogRing). A level filter needs neither span support nor the
//! regex dependencies of `tracing-subscriber` with `tracing-log`.

mod log_filter;
mod log_line;
pub(super) mod log_ring;
pub(super) mod logger;
