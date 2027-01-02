//! [`GhostPort`], [`GhostEvent`] and [`GhostTrigger`]: the ports a node shows that no
//! declaration gives it.

use std::fmt;

use scenarium::{DataType, EventPort, GhostBinding, PortId, TriggerPort};

use crate::core::document::port_ref::PortRef;

/// What a port reads by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PortLabel<'a> {
    Named(&'a str),
    /// Neither a declaration nor a save names it.
    Numbered(PortId),
}

impl<'a> PortLabel<'a> {
    /// The label of `port`, whose name something knows or nothing does.
    pub(crate) fn of(name: Option<&'a str>, port: PortId) -> Self {
        name.map_or(Self::Numbered(port), Self::Named)
    }
}

impl fmt::Display for PortLabel<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(name) => f.write_str(name),
            Self::Numbered(port) => write!(f, "#{}", port.get()),
        }
    }
}

/// One port a node shows that its declaration does not: each port of a ghost node, and each port
/// a node's ghost wiring names that it no longer declares. Drawn as a row with a hollow dot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GhostPort<'a> {
    pub(crate) port: PortRef,
    pub(crate) label: PortLabel<'a>,
    /// The type it had, when a save kept it: else its dot wears no type's hue.
    pub(crate) data_type: Option<DataType>,
    /// What an input held, a ghost wire or a ghost constant; `None` for an output and for an
    /// input that held nothing.
    pub(crate) held: Option<&'a GhostBinding>,
}

/// One event a node shows that its declaration does not fire; [`GhostPort`] for an event.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GhostEvent<'a> {
    pub(crate) event: EventPort,
    pub(crate) label: PortLabel<'a>,
}

/// One trigger a node shows that its declaration does not; [`GhostEvent`] for a trigger.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GhostTrigger<'a> {
    pub(crate) trigger: TriggerPort,
    pub(crate) label: PortLabel<'a>,
}
