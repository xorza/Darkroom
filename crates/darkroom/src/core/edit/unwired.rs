//! What an input holds once the wire into it goes.

use scenarium::{Binding, Graph, InputPort, Scope};

/// What `port`, an input of `graph` in `scope`, holds once the wire into it goes: its declared
/// default, else nothing, as for an input of a ghost node or one its node does not declare.
pub(crate) fn binding(graph: &Graph, scope: Scope<'_>, port: InputPort) -> Option<Binding> {
    let node = graph.find(port.node_id)?;
    scope
        .decl(node)
        .ports()
        .input(port.port)?
        .default_value
        .clone()
        .map(Binding::Const)
}
