//! The document's share of a frame's requests.

use palantir::DockOperation;
use scenarium::{CompoundId, GraphId, InstancePath, ProgramId};

use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;

/// The requests raised against the open document, in the order raised.
///
/// [`OpenDocument::drain_requests`](crate::core::open_document::OpenDocument::drain_requests)
/// takes them three times a frame, so a request raised in one phase lands before the next reads
/// the document. The queue keeps its capacity.
#[derive(Debug, Default)]
pub(crate) struct DocumentQueue {
    requests: Vec<DocumentRequest>,
    /// The last id [`Self::open_gesture`] minted. The queue outlives every document the frontend
    /// opens, so no two gestures share an id.
    last_gesture: GestureId,
}

impl DocumentQueue {
    pub(crate) const fn open_gesture(&mut self) -> GestureId {
        self.last_gesture = self.last_gesture.next();
        self.last_gesture
    }

    pub(crate) fn push(&mut self, request: DocumentRequest) {
        self.requests.push(request);
    }

    pub(crate) fn push_graph(&mut self, graph: GraphId, intent: GraphIntent) {
        self.extend_graph(graph, [intent]);
    }

    /// Queue every edit `iter` yields, each on its own: one the document refuses leaves the rest.
    /// Edits that hold only together are a [`Self::push_plan`].
    pub(crate) fn extend_graph(
        &mut self,
        graph: GraphId,
        iter: impl IntoIterator<Item = GraphIntent>,
    ) {
        self.requests.extend(
            iter.into_iter()
                .map(|intent| DocumentRequest::edit(graph, intent)),
        );
    }

    /// Queue every edit `iter` yields as part of the held `gesture`, whose undo entry they join.
    pub(crate) fn extend_graph_in(
        &mut self,
        gesture: GestureId,
        graph: GraphId,
        iter: impl IntoIterator<Item = GraphIntent>,
    ) {
        self.requests
            .extend(iter.into_iter().map(|intent| DocumentRequest::Graph {
                graph,
                intent,
                gesture: Some(gesture),
            }));
    }

    /// Queue the cancel of the held `gesture` on `graph`: its open undo entry is reverted and
    /// dropped, then `otherwise` applies.
    pub(crate) fn push_cancel(
        &mut self,
        gesture: GestureId,
        graph: GraphId,
        otherwise: GraphIntent,
    ) {
        self.requests.push(DocumentRequest::Cancel {
            gesture,
            graph,
            otherwise,
        });
    }

    pub(crate) fn push_view(&mut self, op: DockOperation<TabRef>) {
        self.requests.push(DocumentRequest::View(op));
    }

    pub(crate) fn push_compound(&mut self, intent: CompoundIntent) {
        self.requests.push(DocumentRequest::Compound(intent));
    }

    /// Queue `plan`, whole or not at all, raised in the pane of `graph`.
    pub(crate) fn push_plan(&mut self, graph: GraphId, plan: Plan) {
        self.requests.push(DocumentRequest::Plan { graph, plan });
    }

    pub(crate) fn push_enter(&mut self, compound: CompoundId, through: Option<InstancePath>) {
        self.requests
            .push(DocumentRequest::Enter { compound, through });
    }

    pub(crate) fn push_show(&mut self, tab: TabRef) {
        self.requests.push(DocumentRequest::Show(tab));
    }

    pub(crate) fn push_view_node(&mut self, program_id: ProgramId) {
        self.requests.push(DocumentRequest::ViewNode(program_id));
    }

    pub(crate) fn drain(&mut self) -> impl Iterator<Item = DocumentRequest> + '_ {
        self.requests.drain(..)
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }
}
