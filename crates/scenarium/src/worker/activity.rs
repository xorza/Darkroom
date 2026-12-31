//! What the worker is doing.

/// What the worker is doing: a run, the event loop, both, or neither.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct WorkerActivity {
    pub run: Option<RunKind>,
    /// The event loop is on, whether or not anything can fire.
    pub event_loop: bool,
}

/// Who asked for a run. One that runs what a person asked for and more is `Asked`.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum RunKind {
    /// A person: Run, or a run to a node.
    Asked,
    /// It started by itself: a refresh, a fired event, the sources of an event loop.
    #[default]
    Unasked,
}
