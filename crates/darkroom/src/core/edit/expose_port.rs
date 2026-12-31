//! [`ExposedEnd`]: the end of a wire a compound's interface gains a port for.

use scenarium::{
    Binding, Boundary, CompoundId, GraphId, InputPort, Library, NodeId, OutputPort, PortId,
};

use crate::core::document::Document;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::core::edit::port_edit::{self, PortEdit};

/// A port of a node inside a compound, which a new port of the interface is wired to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ExposedEnd {
    Input(InputPort),
    Output(OutputPort),
}

impl ExposedEnd {
    /// The interface of `compound` with a port for this end, wired through its node `boundary`, as
    /// one plan: an output becomes an interface output of its type and name on the `Outputs` node, an
    /// input an interface input of its declaration on the `Inputs` node. `None` where `boundary` is
    /// not the boundary node that takes it.
    pub(crate) fn expose(
        self,
        document: &Document,
        library: &Library,
        compound: CompoundId,
        boundary: NodeId,
    ) -> Option<Plan> {
        let graph = GraphId::Compound(compound);
        let held = document.graphs.compound(compound)?;
        let (body, interface) = (held.graph, &held.decl.interface);
        let scope = document.graphs.scope(library, graph);
        let (wanted, node) = match self {
            Self::Output(from) => (Boundary::Outputs, from.node_id),
            Self::Input(from) => (Boundary::Inputs, from.node_id),
        };
        if body.find(boundary)?.boundary() != Some(wanted) {
            return None;
        }
        let decl = scope.decl(body.find(node)?);
        let (edit, wire) = match self {
            Self::Output(from) => {
                let output = decl.ports().output(from.port)?;
                let port = PortId::mint(|id| interface.ports().output(id).is_some());
                (
                    PortEdit::AddOutput {
                        port,
                        decl: output.port.clone(),
                    },
                    GraphIntent::set_input(InputPort::new(boundary, port), Binding::Wire(from)),
                )
            }
            Self::Input(from) => {
                let input = decl.ports().input(from.port)?;
                let port = PortId::mint(|id| interface.ports().input(id).is_some());
                let mut exposed = port_edit::exposed_input(input.data_type, &[input]);
                // What the input held is the port's default, as a run reads it, so each instance
                // goes on as it ran. A path is this machine's.
                if let Some(Binding::Const(value)) = body.wiring().binding(from)
                    && value.as_fs_paths().is_none()
                    && let Some(value) = value.to_kind(input.data_type)
                {
                    let holding = exposed.clone().default(value);
                    if library.admits_default(&holding) {
                        exposed = holding;
                    }
                }
                (
                    PortEdit::AddInput {
                        port,
                        decl: exposed,
                    },
                    GraphIntent::set_input(from, Binding::Wire(OutputPort::new(boundary, port))),
                )
            }
        };
        let mut plan = Plan::default();
        plan.compound(CompoundIntent::SetInterface {
            id: compound,
            to: Box::new(edit.apply(interface, library)),
        });
        plan.graph(graph, [wire]);
        Some(plan)
    }
}
