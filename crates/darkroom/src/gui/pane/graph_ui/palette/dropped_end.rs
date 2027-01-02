//! [`DroppedEnd`]: what a port of a palette pick's new node must be to take a dropped wire.

use scenarium::{
    Binding, InputDecl, InputPort, Library, NodeId, OutputDecl, OutputPort, PortId, Ports,
};

use crate::core::document::port_ref::PortRef;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::graph_ctx::GraphCtx;

/// The end a wire dropped on the canvas grew out of, with the declaration the edit gate reads: a
/// port of a new node takes the wire when [`Library::admit_wire`] admits the two.
#[derive(Clone, Copy, Debug)]
pub(super) enum DroppedEnd<'a> {
    Output {
        source: OutputPort,
        decl: &'a OutputDecl,
        /// Whether the output holds only a constant, which a const-only input admits.
        is_const: bool,
    },
    Input {
        target: InputPort,
        decl: &'a InputDecl,
    },
}

impl<'a> DroppedEnd<'a> {
    /// The end `source` names in `graph_ctx`'s graph, or `None` once its node is gone, as an undo
    /// between the drop and the pick can take it.
    pub(super) fn of(graph_ctx: GraphCtx<'a>, source: PortRef) -> Option<Self> {
        let decl = graph_ctx
            .scope()
            .decl(graph_ctx.body().find(source.node_id())?);
        Some(match source {
            PortRef::Output(source) => Self::Output {
                source,
                decl: &decl.ports().output(source.port)?.port,
                is_const: decl.output_is_const(source.port),
            },
            PortRef::Input(target) => Self::Input {
                target,
                decl: &decl.ports().input(target.port)?.port,
            },
        })
    }

    /// Every port of a new node declaring `ports` that takes the wire, in declared order, each on
    /// the side opposite the wire's source. An `Inputs` node, whose outputs mirror constants, lists
    /// no ports for a dropped wire.
    pub(super) fn landings(self, library: &Library, ports: &Ports) -> impl Iterator<Item = PortId> {
        let (output, input) = match self {
            Self::Output { decl, is_const, .. } => (Some((decl, is_const)), None),
            Self::Input { decl, .. } => (None, Some(decl)),
        };
        let inputs = output.into_iter().flat_map(move |(output, is_const)| {
            ports
                .inputs
                .iter()
                .filter(move |input| library.admit_wire(input, output, is_const).is_ok())
                .map(|input| input.id)
        });
        let outputs = input.into_iter().flat_map(move |input| {
            ports
                .outputs
                .iter()
                .filter(move |output| library.admit_wire(input, output, false).is_ok())
                .map(|output| output.id)
        });
        inputs.chain(outputs)
    }

    pub(super) fn landing_name(self, ports: &Ports, landing: PortId) -> &str {
        let name = match self {
            Self::Output { .. } => ports.input(landing).map(|input| input.name.as_str()),
            Self::Input { .. } => ports.output(landing).map(|output| output.name.as_str()),
        };
        name.expect("a landing is a port its entry declares")
    }

    pub(super) fn wire(self, node_id: NodeId, landing: PortId) -> GraphIntent {
        match self {
            Self::Output { source, .. } => {
                GraphIntent::set_input(InputPort::new(node_id, landing), Binding::Wire(source))
            }
            Self::Input { target, .. } => {
                GraphIntent::set_input(target, Binding::Wire(OutputPort::new(node_id, landing)))
            }
        }
    }
}
