//! [`ConstTarget`]: a constant of the document, by the ids an editor or a path dialog holds.

use scenarium::{Binding, CompoundId, ConstValue, GraphId, GraphSet, InputPort, Library, PortId};

use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::port_edit::PortEdit;

/// A constant of the document that a person sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConstTarget {
    Input { graph: GraphId, port: InputPort },
    InterfaceDefault { compound: CompoundId, port: PortId },
}

impl ConstTarget {
    /// The edit that makes it `value`; `None` for the default of a compound `graphs` lacks.
    pub(crate) fn set(
        self,
        value: ConstValue,
        graphs: &GraphSet,
        library: &Library,
    ) -> Option<DocumentRequest> {
        match self {
            Self::Input { graph, port } => {
                let to = Binding::Const(value);
                Some(DocumentRequest::edit(
                    graph,
                    GraphIntent::set_input(port, to),
                ))
            }
            Self::InterfaceDefault { compound, port } => {
                let value = Some(value);
                PortEdit::Default { port, value }.of(compound, graphs, library)
            }
        }
    }
}
