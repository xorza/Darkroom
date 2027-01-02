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
pub(crate) mod output_ctx;
pub(crate) mod read_at;

use std::collections::BTreeSet;

use palantir::RgbaF32;
use scenarium::{
    DataType, Graph, GraphId, InputPort, InstancePath, NodeId, OutputPort, ProgramId, SavedPort,
    Scope, Subscription,
};

use crate::core::document::Document;
use crate::core::document::graph_view::{GraphView, StackedNode};
use crate::core::document::item_id::ItemId;
use crate::core::document::port_ref::PortRef;
use crate::core::open_document::OpenDocument;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::graph_ctx::read_at::ReadAt;

/// One graph pane's world: the frame's [`DocCtx`] and one graph of its document, with that
/// graph's view and the instance its run results are read through. `Copy`, so it threads through the draw chain like `DrawCtx`.
///
/// Composed per phase, never per frame, as its [`DocCtx`] is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GraphCtx<'a> {
    pub(crate) app: AppCtx<'a>,
    pub(crate) open: &'a OpenDocument,
    graph: GraphId,
    body: &'a Graph,
    view: &'a GraphView,
    /// Borrowed, as the context is copied into every node's and a path is 113 bytes.
    through: Option<&'a InstancePath>,
}

impl<'a> GraphCtx<'a> {
    /// The context of `graph` of `doc`'s document.
    ///
    /// # Panics
    /// If the document holds no `graph`, or no view of it.
    pub(crate) fn of(doc: DocCtx<'a>, graph: GraphId) -> Self {
        let document = doc.document();
        Self {
            app: doc.app,
            open: doc.open,
            graph,
            body: document.graphs.graph(graph),
            view: document.view(graph),
            through: document.through(graph),
        }
    }

    pub(crate) const fn graph(self) -> GraphId {
        self.graph
    }

    /// The whole document, for readers that build an intent against more than the shown graph.
    /// Prefer [`Self::body`] / [`Self::view`].
    pub(crate) const fn document(self) -> &'a Document {
        self.open.document()
    }

    pub(crate) const fn body(self) -> &'a Graph {
        self.body
    }

    pub(crate) const fn view(self) -> &'a GraphView {
        self.view
    }

    /// The instance whose run results this pane shows: the main graph's own path, or the one a
    /// compound's side names; `None` for a compound shown through none, whose nodes show no run.
    pub(crate) const fn through(self) -> Option<InstancePath> {
        self.through.copied()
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

    pub(crate) fn scope(self) -> Scope<'a> {
        self.document().graphs.scope(self.app.library, self.graph)
    }

    /// What a value read off the definitions now keys on.
    pub(crate) const fn read_at(self) -> ReadAt {
        ReadAt {
            definitions: self.open.definition_revision(),
            scan: self.app.shared.generation(),
        }
    }

    /// The color a port of `data_type` and its wires paint: its type's hue
    /// ([`Theme::port_color`](crate::gui::theme::Theme::port_color)), or the neutral untyped color
    /// for a type the library does not register, which a compound's interface keeps as written.
    pub(crate) fn port_color(self, data_type: DataType) -> RgbaF32 {
        let theme = self.app.theme;
        if self.app.library.knows(data_type) {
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
        let shown = match port {
            PortRef::Input(port) => body.shown_input(scope, port, saved),
            PortRef::Output(port) => body.shown_output(scope, port, saved),
        };
        shown.map(|shown| shown.data_type)
    }

    /// The color of a ghost port and its ghost wires: its type's, or the neutral untyped color
    /// where nothing kept the type.
    pub(crate) fn ghost_color(self, data_type: Option<DataType>) -> RgbaF32 {
        match data_type {
            Some(data_type) => self.port_color(data_type),
            None => self.app.theme.port.input,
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
                .find(port.node_id())
                .expect("a painted port's node is in the graph"),
        );
        match port {
            PortRef::Input(port) => {
                decl.ports()
                    .input(port.port)
                    .expect("a painted port is declared")
                    .data_type
            }
            PortRef::Output(port) => {
                decl.ports()
                    .output(port.port)
                    .expect("a painted port is declared")
                    .data_type
            }
        }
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
