//! The runtime projections `App` owns and the frame reads: the last run's per-node verdicts, the
//! preview values and textures those runs published, and this process's own footprint. None of it
//! draws; `App` is its only writer and lends it to the UI tree through
//! [`AppCtx`](crate::gui::frame::app_ctx::AppCtx).

pub(crate) mod memory_sampler;
pub(crate) mod preview_store;
pub(crate) mod run_state;
