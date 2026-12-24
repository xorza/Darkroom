//! What an input holds once the wire into it goes.

use scenarium::{Binding, Graph, GraphId, InputPort, InputState, Library, Scope};

use crate::core::document::Document;
use crate::core::edit::step::change::Change;
use crate::core::edit::step::graph_step::GraphStep;
use crate::core::edit::step::set_input::SetInput;
use crate::core::edit::step::set_ties::SetTies;
use crate::core::edit::step::undo_step::UndoStep;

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

/// Put each of `inputs`, left unbound by the step before, on what [`binding`] says, a step each. No
/// intent does it: the gate refuses an edit of a read-only graph, which that step may have written.
pub(crate) fn take_defaults(
    document: &mut Document,
    library: &Library,
    inputs: impl IntoIterator<Item = (GraphId, InputPort)>,
    steps: &mut Vec<UndoStep>,
) {
    for (graph, input) in inputs {
        let held = document.graphs.graph(graph);
        let Some(default) = binding(held, document.graphs.scope(library, graph), input) else {
            continue;
        };
        let state = Change {
            from: InputState::Unbound,
            to: InputState::Live(default),
        };
        let ties = SetTies::default();
        let step = GraphStep::Input(Box::new(SetInput { input, state, ties }));
        UndoStep::Graph { graph, step }.land(document, steps);
    }
}
