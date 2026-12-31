//! The view tap: a sink a run's compile adds on the output a viewer shows ([`OutputTap`]), so any node
//! can be looked at with no Preview node in the graph.
//!
//! - **A tap is a part of the program alone.** The document, the library a person sees and the undo
//!   history hold none. Its func publishes as the Preview func does, so a tapped node runs, comes from
//!   the cache, publishes only what changed and is evicted as any node, inside a compound and on an
//!   instance too, as Blender's Ctrl+Shift+click wires its Viewer node
//!   ([Node Wrangler](https://docs.blender.org/manual/en/latest/addons/node/node_wrangler.html)).
//!   Refused: a message by which the engine reports a node's outputs, a second way to publish with
//!   its own record of what was sent; a Preview node added to the graph, which makes a look an edit.
//! - **A tap runs with the sinks**, so a viewer follows an event that runs them as a Preview node does.
//!   Cost: a loop whose event runs the sinks computes what a viewer shows each time.

use std::mem;
use std::sync::Arc;

use scenarium::{
    DataType, Func, FuncId, InputDecl, Invocation, Library, NodeDecl, NodeId, OutputTap, PortId,
    ProgramId, async_lambda,
};

use crate::core::document::Document;
use crate::core::worker_outbox::WorkerOutbox;

pub(crate) const TAP_FUNC_ID: FuncId = FuncId::literal("e22ab065-b7ba-4c6e-b6c7-8f6d9877cc87");

const VALUE_PORT: PortId = PortId::new(1);

/// What a tap's node id differs from its node's by: a random id's bits, so no node has it.
const TAP_MASK: u128 = NodeId::literal("b9ca0574-2511-4127-9f09-1c1be18278e6").as_u128();

/// The func a tap runs, publishing into `outbox` under the tap's own program node.
pub(crate) fn func(outbox: Arc<WorkerOutbox>) -> Func {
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
    .build()
}

/// A tap running `func` on each node a viewer of `document` shows, each once: on none that has no
/// image, nor on a preview node, which publishes by itself.
pub(crate) fn taps<'a>(
    document: &Document,
    library: &Library,
    func: &'a Func,
) -> Vec<OutputTap<'a>> {
    let mut taps: Vec<OutputTap<'a>> = Vec::new();
    for on in document.workspace().viewed_nodes() {
        if document.holds_preview_node(on) || taps.iter().any(|tap| tap.on == on) {
            continue;
        }
        let decl = document
            .program_decl(library, on)
            .expect("a document shows nodes it holds");
        if let Some(output) = image_output(decl) {
            taps.push(OutputTap {
                id: tap(on),
                on,
                output,
                func,
            });
        }
    }
    taps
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
