//! [`PathHolder`]: what of a document holds a path.

use std::fmt::{self, Display, Formatter};

use scenarium::{CompoundId, NodeAddr, PortId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathHolder {
    /// An input of this node, live or a ghost.
    Input(NodeAddr),
    /// The default of an input of this compound's interface.
    InterfaceDefault { compound: CompoundId, port: PortId },
}

impl Display for PathHolder {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(node) => write!(f, "node {node:?}"),
            Self::InterfaceDefault { compound, port } => {
                write!(f, "the default of input {port:?} of compound {compound:?}")
            }
        }
    }
}
