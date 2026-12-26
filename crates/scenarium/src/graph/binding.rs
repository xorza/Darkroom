//! [`Binding`]: what a consumer input port is wired to.

use ::serde::{Deserialize, Serialize};

use crate::data::const_value::ConstValue;
use crate::identity::{InputPort, NodeId, OutputPort, PortId};

/// What a consumer input port is wired to; an input a graph binds nothing to is unbound.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Binding {
    Const(ConstValue),
    Wire(OutputPort),
}

impl Binding {
    pub const fn wire(node_id: NodeId, port: PortId) -> Self {
        Self::Wire(OutputPort::new(node_id, port))
    }

    /// Whether this binding, on `port`, lands on a node `touches` names or reads from one.
    pub(crate) fn touches(&self, port: InputPort, touches: impl Fn(NodeId) -> bool) -> bool {
        touches(port.node_id) || matches!(self, Self::Wire(output) if touches(output.node_id))
    }
}

impl From<OutputPort> for Binding {
    fn from(value: OutputPort) -> Self {
        Self::Wire(value)
    }
}

impl From<ConstValue> for Binding {
    fn from(value: ConstValue) -> Self {
        Self::Const(value)
    }
}
