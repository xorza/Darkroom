//! The view tap: a hidden preview node a run's compile wires to the output a viewer shows, so any
//! node can be looked at with no Preview node in the graph.
//!
//! - **A tap is a node of the compile alone.** The document, the library a person sees and the undo
//!   history hold none. Its func publishes as the Preview func does, so a tapped node runs, comes from
//!   the cache, publishes only what changed and is evicted as any node, inside a compound and on an
//!   instance too, as Blender's Ctrl+Shift+click wires its Viewer node
//!   ([Node Wrangler](https://docs.blender.org/manual/en/latest/addons/node/node_wrangler.html)).
//!   Refused: a message by which the engine reports a node's outputs, a second way to publish with
//!   its own record of what was sent; a Preview node added to the graph, which makes a look an edit.
//! - **A tap is off for ambient runs**, and the editor asks for it by name, so a tap in a compound
//!   runs for the instance shown and no other.

use std::borrow::Cow;
use std::mem;
use std::sync::Arc;

use scenarium::{
    Binding, DataType, Func, FuncId, GraphSet, InputDecl, InputPort, Invocation, Library,
    LibraryBuilder, Node, NodeDecl, NodeId, PortId, ProgramId, async_lambda,
};

use crate::core::document::Document;
use crate::core::worker_outbox::WorkerOutbox;

const TAP_FUNC_ID: FuncId = FuncId::literal("e22ab065-b7ba-4c6e-b6c7-8f6d9877cc87");

const VALUE_PORT: PortId = PortId::new(1);

/// What a tap's node id differs from its node's by: a random id's bits, so no node has it.
const TAP_MASK: u128 = NodeId::literal("b9ca0574-2511-4127-9f09-1c1be18278e6").as_u128();

/// The graphs a run compiles for a document, with a tap on each node a viewer shows.
#[derive(Debug)]
pub(crate) struct TappedGraphs<'a> {
    pub(crate) graphs: Cow<'a, GraphSet>,
    /// The program nodes tapped.
    pub(crate) shown: Vec<ProgramId>,
}

impl<'a> TappedGraphs<'a> {
    /// `document`'s graphs, borrowed where every viewer shows a preview node, which publishes by
    /// itself, or a node with no image. `library` holds the func [`register`] adds.
    pub(crate) fn new(document: &'a Document, library: &Library) -> Self {
        let mut tapped = Self {
            graphs: Cow::Borrowed(&document.graphs),
            shown: Vec::new(),
        };
        for program_id in document.viewed_nodes() {
            if document.holds_preview_node(program_id) || tapped.shown.contains(&program_id) {
                continue;
            }
            tapped.add(program_id, library);
        }
        tapped
    }

    fn add(&mut self, program_id: ProgramId, library: &Library) {
        let node_id = program_id.node_id();
        let graph = self
            .graphs
            .graph_at(program_id.path())
            .expect("a document shows nodes it holds");
        let held = self.graphs.graph(graph);
        let node = held.find(node_id).expect("a document shows nodes it holds");
        let decl = self.graphs.scope(library, graph).decl(node);
        let Some(output) = image_output(decl) else {
            return;
        };
        let func = library
            .by_id(TAP_FUNC_ID)
            .expect("the library of a run holds the tap");
        let tap_id = tap(program_id).node_id();
        // Two instances of one compound share its graph, and so the tap in it.
        if held.find(tap_id).is_none() {
            let graph = self.graphs.to_mut().graph_mut(graph);
            let mut node = Node::from(func);
            node.disabled = true;
            graph.insert(tap_id, node);
            graph.set_input_binding(
                InputPort::new(tap_id, VALUE_PORT),
                Binding::wire(node_id, output),
            );
        }
        self.shown.push(program_id);
    }
}

/// Register the tap's func, publishing into `outbox` under the tap's own program node.
pub(crate) fn register(library: &mut LibraryBuilder, outbox: Arc<WorkerOutbox>) {
    library.add(
        Func::builder(
            TAP_FUNC_ID,
            "View",
            async_lambda!(
                move |Invocation { ctx, inputs, .. }| { outbox = Arc::clone(&outbox) } => {
                    outbox.publish(ctx.cur_program_id(), mem::take(&mut inputs[0]));
                    Ok(())
                }
            ),
        )
        .sink()
        .pure()
        .input(
            VALUE_PORT.get(),
            InputDecl::optional("Value", DataType::Any),
        )
        .build(),
    );
}

/// The program node of the tap on `program_id`, and of the node the tap `program_id` is on.
pub(crate) fn tap(program_id: ProgramId) -> ProgramId {
    let node_id = NodeId::from_u128(program_id.node_id().as_u128() ^ TAP_MASK);
    ProgramId::of(program_id.path(), node_id)
}

pub(crate) fn is_func(func_id: FuncId) -> bool {
    func_id == TAP_FUNC_ID
}

/// The output a viewer shows of a node declared `decl`: its first image.
pub(crate) fn image_output(decl: NodeDecl<'_>) -> Option<PortId> {
    decl.outputs()
        .iter()
        .find(|output| output.data_type == DataType::Custom(lens::IMAGE_TYPE_ID))
        .map(|output| output.id)
}

#[cfg(test)]
mod tests;
