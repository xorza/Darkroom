//! Node-graph execution as an explicit three-phase pipeline:
//!
//! 1. **compile** — the [`Compiler`](compile::Compiler) walks the authoring `Graph` into an
//!    immutable [`CompiledGraph`](compile::compiled_graph::CompiledGraph). It runs on the host's
//!    thread and cannot fail: the host keeps the graph runnable, which the compile asserts. The
//!    artifact is installed via [`engine::ExecEngine::install`], which cannot fail either.
//! 2. **plan** — the [`Planner`](schedule::planner::Planner) turns the program into a
//!    [`RunSchedule`](schedule::RunSchedule): reachability, topological order and missing-input
//!    verdicts, no cache or digest state.
//! 3. **execute** — the [`RuntimeCache`](cache::runtime_cache::RuntimeCache) prepares filesystem
//!    identities on the blocking pool; [`resolve::sweep`] stamps content digests, then derives
//!    cache-aware liveness, output demand and reader counts in one consumer-first sweep that
//!    refines the schedule. The [`Executor`](executor::Executor) walks it producer-first.

pub(crate) mod cache;
pub(crate) mod compile;
pub(crate) mod engine;
pub(crate) mod error;
pub(crate) mod executor;
pub(crate) mod idx;
pub(crate) mod program_event;
pub(crate) mod report;
pub(crate) mod resolve;
pub(crate) mod schedule;
pub(crate) mod seeds;
