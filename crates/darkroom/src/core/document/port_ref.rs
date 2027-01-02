//! [`PortRef`]: one data port's identity in the graph.

use scenarium::{InputPort, NodeId, OutputPort, PortId};

/// The side of a node a data port is on: an input takes a value, in the left column, and an output
/// gives one, in the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortKind {
    Input,
    Output,
}

/// One data port of either side, so a wire drag, a hover and a geometry table can hold either end
/// of a wire. Named by the id the node's declaration gives the port, so a widget's state stays with
/// its port when a port before it comes or goes.
///
/// An event is addressed by the graph's own [`EventPort`](scenarium::EventPort).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PortRef {
    Input(InputPort),
    Output(OutputPort),
}

impl PortRef {
    pub(crate) const fn input(node_id: NodeId, port: PortId) -> Self {
        Self::Input(InputPort::new(node_id, port))
    }

    pub(crate) const fn output(node_id: NodeId, port: PortId) -> Self {
        Self::Output(OutputPort::new(node_id, port))
    }

    pub(crate) const fn node_id(self) -> NodeId {
        match self {
            Self::Input(port) => port.node_id,
            Self::Output(port) => port.node_id,
        }
    }

    /// Its id among the ports of its side.
    pub(crate) const fn port(self) -> PortId {
        match self {
            Self::Input(port) => port.port,
            Self::Output(port) => port.port,
        }
    }

    pub(crate) const fn kind(self) -> PortKind {
        match self {
            Self::Input(_) => PortKind::Input,
            Self::Output(_) => PortKind::Output,
        }
    }
}

impl From<InputPort> for PortRef {
    fn from(port: InputPort) -> Self {
        Self::Input(port)
    }
}

impl From<OutputPort> for PortRef {
    fn from(port: OutputPort) -> Self {
        Self::Output(port)
    }
}
