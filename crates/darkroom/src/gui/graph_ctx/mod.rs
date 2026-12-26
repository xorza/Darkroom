//! The graph as the UI reads it: the document, resolved against the library and the last run.
//!
//! Nothing here is copied or cached. A [`GraphCtx`] is the frame's [`DocCtx`] narrowed to one
//! graph; its handles ([`NodeCtx`], [`InputCtx`](input_ctx::InputCtx),
//! [`OutputCtx`](output_ctx::OutputCtx)) answer from the authority that owns each fact, so a
//! widget cannot read anything a frame behind.
//!
//! No accessor may walk the graph: each is a field read, a hash lookup or a slice index, so a
//! per-widget call is O(1). The ghost accessors scan the graph's ghosts, of which a healthy
//! document has none.

pub(crate) mod ghost_port;
pub(crate) mod input_ctx;
pub(crate) mod node_ctx;
pub(crate) mod node_shape;
pub(crate) mod output_ctx;
pub(crate) mod read_at;

use std::collections::BTreeSet;

use palantir::{Display, RgbaF32};
use scenarium::{
    DataType, Graph, GraphId, InputPort, InstancePath, Library, NodeId, OutputPort, ProgramId,
    SavedPort, Scope, Subscription,
};

use crate::core::document::Document;
use crate::core::document::graph_view::{GraphView, StackedNode};
use crate::core::document::item_id::ItemId;
use crate::core::document::viewport::Viewport;
use crate::core::io::document::file_jobs::JobStatus;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::SharedLibrary;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::graph_ctx::read_at::ReadAt;
use crate::gui::port_ref::{PortKind, PortRef};
use crate::gui::state::run_state::RunState;
use crate::gui::theme::Theme;

/// One graph pane's world: the frame's [`DocCtx`] and one graph of its document, with that
/// graph's view, the instance its run results are read through and the camera this frame draws
/// it through. `Copy`, so it threads through the draw chain like `DrawCtx`.
///
/// Composed per phase, never per frame, as its [`DocCtx`] is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GraphCtx<'a> {
    doc: DocCtx<'a>,
    graph: GraphId,
    body: &'a Graph,
    view: &'a GraphView,
    /// Borrowed, as the context is copied into every node's and a path is 113 bytes.
    through: Option<&'a InstancePath>,
    /// See [`Self::camera`].
    camera: Viewport,
}

impl<'a> GraphCtx<'a> {
    /// The context of `graph` of `doc`'s document, drawn on `display`.
    ///
    /// # Panics
    /// If the document holds no `graph`, or no view of it.
    pub(crate) fn of(doc: DocCtx<'a>, graph: GraphId, display: Display) -> Self {
        let document = doc.document();
        let view = document.view(graph);
        Self {
            doc,
            graph,
            body: document.graphs.graph(graph),
            view,
            through: document.through(graph),
            camera: view.viewport.landed(display),
        }
    }

    pub(crate) const fn run_mode(self) -> RunMode {
        self.doc.run_mode()
    }

    pub(crate) const fn job(self) -> Option<JobStatus> {
        self.doc.job()
    }

    pub(crate) const fn graph(self) -> GraphId {
        self.graph
    }

    /// The whole document, for readers that build an intent against more than the shown graph.
    /// Prefer [`Self::body`] / [`Self::view`].
    pub(crate) const fn document(self) -> &'a Document {
        self.doc.document()
    }

    pub(crate) const fn open(self) -> &'a OpenDocument {
        self.doc.open()
    }

    pub(crate) const fn body(self) -> &'a Graph {
        self.body
    }

    pub(crate) const fn view(self) -> &'a GraphView {
        self.view
    }

    /// The camera the canvas draws and hit-tests through: the stored one
    /// [landed](Viewport::landed) on this frame's display. Only the gesture that moves the camera
    /// reads the exact [`GraphView::viewport`].
    pub(crate) const fn camera(self) -> Viewport {
        self.camera
    }

    /// The instance whose run results this pane shows: the main graph's own path, or the one a
    /// compound's side names; `None` for a compound shown through none, whose nodes show no run.
    pub(crate) const fn through(self) -> Option<InstancePath> {
        self.through.copied()
    }

    /// This context drawn through `camera`, the one the frame's record will use.
    pub(crate) const fn with_camera(self, camera: Viewport) -> Self {
        Self { camera, ..self }
    }

    /// This context read through `through` in place of the pane's instance, as a pinned
    /// inspector keeps the instance it was pinned to.
    pub(crate) const fn through_instance<'b>(
        self,
        through: Option<&'b InstancePath>,
    ) -> GraphCtx<'b>
    where
        'a: 'b,
    {
        let narrowed: GraphCtx<'b> = self;
        GraphCtx {
            through,
            ..narrowed
        }
    }

    /// The program node of `node_id` in the instance [`Self::through`] names; `None` when the
    /// pane shows no instance.
    pub(crate) fn program_id(self, node_id: NodeId) -> Option<ProgramId> {
        self.through.map(|path| ProgramId::of(*path, node_id))
    }

    pub(crate) const fn theme(self) -> &'a Theme {
        self.doc.theme()
    }

    /// For readers that need type metadata a port doesn't carry, such as an enum's registered
    /// variants or a type's display name.
    pub(crate) const fn library(self) -> &'a Library {
        self.doc.library()
    }

    pub(crate) fn scope(self) -> Scope<'a> {
        self.document().graphs.scope(self.library(), self.graph)
    }

    /// The last run's results, for readers that want more of a node than its [`NodeCtx`]
    /// surfaces: its logs, its failure message, the value a preview published.
    pub(crate) const fn run_state(self) -> &'a RunState {
        self.doc.run_state()
    }

    pub(crate) const fn shared(self) -> &'a SharedLibrary {
        self.doc.shared()
    }

    /// What a value read off the definitions now keys on.
    pub(crate) const fn read_at(self) -> ReadAt {
        ReadAt {
            definitions: self.open().definition_revision(),
            scan: self.shared().generation(),
        }
    }

    /// The color a port of `data_type` and its wires paint: its type's hue
    /// ([`Theme::port_color`]), or the neutral untyped color for a type the library does not
    /// register, which a compound's interface keeps as written.
    pub(crate) fn port_color(self, data_type: DataType) -> RgbaF32 {
        let theme = self.theme();
        if self.library().knows(data_type) {
            theme.port_color(data_type)
        } else {
            theme.port.input
        }
    }

    /// The type one end of a ghost wire has or had, as far as anything knows
    /// ([`Graph::shown_input`]): `saved` is the port the ghost holds for that end. `None` paints
    /// the neutral untyped color.
    pub(crate) fn ghost_end_type(
        self,
        port: PortRef,
        saved: Option<&SavedPort>,
    ) -> Option<DataType> {
        let (body, scope) = (self.body(), self.scope());
        let shown = match port.kind {
            PortKind::Input => {
                body.shown_input(scope, InputPort::new(port.node_id, port.port), saved)
            }
            PortKind::Output => {
                body.shown_output(scope, OutputPort::new(port.node_id, port.port), saved)
            }
        };
        shown.map(|shown| shown.data_type)
    }

    /// The color of a ghost port and its ghost wires: its type's, or the neutral untyped color
    /// where nothing kept the type.
    pub(crate) fn ghost_color(self, data_type: Option<DataType>) -> RgbaF32 {
        match data_type {
            Some(data_type) => self.port_color(data_type),
            None => self.theme().port.input,
        }
    }

    /// The declared type of `port`, for a per-wire reader with no node context.
    ///
    /// # Panics
    ///
    /// If the graph does not hold `port`: a committed wire joins two declared ports, and an
    /// in-flight wire drops once its start is gone.
    pub(crate) fn data_type(self, port: PortRef) -> DataType {
        let decl = self.scope().decl(
            self.body()
                .find(port.node_id)
                .expect("a painted port's node is in the graph"),
        );
        match port.kind {
            PortKind::Input => {
                decl.ports()
                    .input(port.port)
                    .expect("a painted port is declared")
                    .data_type
            }
            PortKind::Output => {
                decl.ports()
                    .output(port.port)
                    .expect("a painted port is declared")
                    .data_type
            }
        }
    }

    /// This pane's placed nodes, graph nodes and ghost nodes, in no particular order: only the
    /// pass that draws needs the stack, and asks for [`Self::paint_order`].
    pub(crate) fn nodes(self) -> impl Iterator<Item = NodeCtx<'a>> {
        self.view()
            .node_placements
            .iter()
            .map(move |(id, placement)| NodeCtx::resolve(self, *id, placement.pos))
    }

    /// This graph's node ids back-to-front into `out`: later entries draw in front. Resolve each
    /// with [`Self::node`]. Ids, as a [`NodeCtx`] borrows this context; see
    /// [`GraphView::paint_order`](crate::core::document::graph_view::GraphView::paint_order)
    /// for why the buffer is the caller's.
    pub(crate) fn paint_order(self, out: &mut Vec<StackedNode>) {
        self.view().paint_order(out);
    }

    /// One placed node, or `None` for an id deleted since the caller read it.
    pub(crate) fn node(self, node_id: NodeId) -> Option<NodeCtx<'a>> {
        let placement = *self.view().node_placements.get(&node_id)?;
        Some(NodeCtx::resolve(self, node_id, placement.pos))
    }

    pub(crate) fn contains(self, node_id: NodeId) -> bool {
        self.view().node_placements.contains_key(&node_id)
    }

    /// `(consumer input, producer output)` pairs.
    pub(crate) fn wires(self) -> impl Iterator<Item = (InputPort, OutputPort)> + 'a {
        self.body().wiring().wires()
    }

    pub(crate) fn subscriptions(self) -> impl Iterator<Item = Subscription> + 'a {
        self.body().wiring().subscriptions()
    }

    pub(crate) const fn selected(self) -> &'a BTreeSet<ItemId> {
        &self.view().selected
    }

    pub(crate) fn is_selected(self, item: ItemId) -> bool {
        self.view().selected.contains(&item)
    }
}

#[cfg(test)]
pub(crate) mod test_internals;

#[cfg(test)]
mod tests;
