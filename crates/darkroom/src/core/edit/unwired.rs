//! What an input holds once the wire into it goes.

use scenarium::{Binding, Graph, GraphId, InputPort, InputState, Library, Scope};

use crate::core::document::Document;
use crate::core::edit::landing::Landing;
use crate::core::edit::step::graph_draft::GraphDraft;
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

/// Put each of `inputs`, left unbound by the step before and grouped by its graph, on what
/// [`binding`] says, a step a graph. No intent does it: the gate refuses an edit of a read-only
/// graph, which that step may have written.
pub(crate) fn take_defaults(
    document: &mut Document,
    library: &Library,
    inputs: &[(GraphId, InputPort)],
    landing: &mut Landing,
) {
    for inputs in inputs.chunk_by(|(left, _), (right, _)| left == right) {
        let graph = inputs[0].0;
        let held = document.graphs.graph(graph);
        let scope = document.graphs.scope(library, graph);
        let mut draft = GraphDraft::new(document, graph);
        for &(_, input) in inputs {
            draft.set_input(input, InputState::from(binding(held, scope, input)));
        }
        let patch = draft.finish();
        landing.land(document, UndoStep::Graph { graph, patch });
    }
}
