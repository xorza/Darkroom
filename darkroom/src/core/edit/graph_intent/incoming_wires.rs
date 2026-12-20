//! What a duplicate does with the wires that reach its set from outside.

/// What a duplicated node does with a wire whose producer is outside the duplicated set: a data
/// wire into one of its inputs, or a subscription to an outside emitter's event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IncomingWires {
    /// The clone starts with that input on its declared default, else unbound, and subscribed
    /// to nothing outside.
    Drop,
    /// The clone keeps the wire to the original producer and each subscription to the original
    /// emitter.
    Keep,
}
