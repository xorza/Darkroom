//! [`WireUi`]: the data wire a drag off a port pulls.

use glam::Vec2;
use palantir::{Drag, WidgetId};
use scenarium::{Binding, GraphId, InputPort, OutputPort};

use crate::core::document::port_ref::PortRef;
use crate::core::document::wire_key::DataWire;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::input_ctx::InputCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::graph_ctx::output_ctx::OutputCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::draw::wire::WirePaint;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;
use crate::gui::pane::graph_ui::scene::wire::Wire;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::Ui;

/// A new wire in flight (see [`GlyphDrag`]), by the port it started from, which flips the drag's
/// two sides, as
/// [`SubscriptionUi`](crate::gui::pane::graph_ui::gesture::subscription_ui::SubscriptionUi) its two
/// kinds of glyph. Committed wires are painted by
/// [`WirePass::draw_data_wires`](crate::gui::pane::graph_ui::draw::wire::WirePass::draw_data_wires).
#[derive(Clone, Copy, Debug)]
pub(crate) enum WireUi {
    Output(GlyphDrag<OutputPort, InputPort>),
    Input(GlyphDrag<InputPort, OutputPort>),
}

impl WireUi {
    pub(crate) const fn new(from: PortRef, at: Vec2) -> Self {
        match from {
            PortRef::Output(from) => Self::Output(GlyphDrag::new(from, at)),
            PortRef::Input(from) => Self::Input(GlyphDrag::new(from, at)),
        }
    }

    const fn from(self) -> PortRef {
        match self {
            Self::Output(GlyphDrag { from, .. }) => PortRef::Output(from),
            Self::Input(GlyphDrag { from, .. }) => PortRef::Input(from),
        }
    }

    /// The wire a release would commit.
    fn landed(self) -> Option<DataWire> {
        Some(match self {
            Self::Output(GlyphDrag { from, snap, .. }) => DataWire {
                output: from,
                input: snap?,
            },
            Self::Input(GlyphDrag { from, snap, .. }) => DataWire {
                output: snap?,
                input: from,
            },
        })
    }

    /// Whether the node still declares the port the wire starts from.
    pub(crate) fn stands(self, graph_ctx: GraphCtx<'_>) -> bool {
        Glyph::from(self.from()).is_declared(graph_ctx)
    }

    /// Moves the free end to the pointer, onto a port of the other side under it, of another node,
    /// where the wire may land.
    pub(crate) fn step(&mut self, drag: &Drag, ctx: CanvasCtx<'_>) {
        let (graph_ctx, at) = (ctx.graph_ctx(), ctx.world(drag.at));
        let own = self.from().node_id();
        let under = ctx.node_under(drag.over).filter(|on| on.node_id != own);
        let is_over = |port| drag.over == Some(wid::port_circle(graph_ctx.graph(), port));
        match self {
            Self::Output(held) => {
                let output = held.from;
                held.at = at;
                held.snap = under
                    .and_then(|node| {
                        let mut inputs = node.inputs().map(InputCtx::port);
                        inputs.find(|&input| is_over(PortRef::Input(input)))
                    })
                    .filter(|&input| admits(graph_ctx, DataWire { output, input }));
            }
            Self::Input(held) => {
                let input = held.from;
                held.at = at;
                held.snap = under
                    .and_then(|node| {
                        let mut outputs = node.outputs().map(OutputCtx::port);
                        outputs.find(|&output| is_over(PortRef::Output(output)))
                    })
                    .filter(|&output| admits(graph_ctx, DataWire { output, input }));
            }
        }
    }

    /// Lands the wire where the last step left it, over the widget `over`: a compatible port takes
    /// it, a drop on a boundary node exposes the port, an input dropped on its own body gets a
    /// const, and a drop on empty canvas returns the port the wire grew out of, which the palette
    /// opens on.
    pub(crate) fn release(
        self,
        over: Option<WidgetId>,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) -> Option<PortRef> {
        let graph_ctx = ctx.graph_ctx();
        let (graph, from) = (graph_ctx.graph(), self.from());
        if let Some(DataWire { output, input }) = self.landed() {
            out.push_graph(graph, GraphIntent::set_input(input, Binding::Wire(output)));
            return None;
        }
        if over == Some(wid::outer_canvas(graph)) {
            return Some(from);
        }
        let on = ctx.node_under(over)?;
        if on.node_id == from.node_id() {
            if let PortRef::Input(input) = from
                && let Some(set_const) = const_drop(on, input)
            {
                out.push_graph(graph, set_const);
            }
        } else if let GraphId::Compound(compound) = graph {
            let (document, library) = (graph_ctx.document(), graph_ctx.app.library);
            if let Some(plan) = from.expose(document, library, compound, on.node_id) {
                out.push_plan(graph, plan);
            }
        }
        None
    }

    /// The port the wire would land on.
    pub(crate) fn snapped(self) -> Option<Glyph> {
        match self {
            Self::Output(GlyphDrag { snap, .. }) => snap.map(Glyph::from),
            Self::Input(GlyphDrag { snap, .. }) => snap.map(Glyph::from),
        }
    }

    /// Paints the drag preview: a cubic from the output end (`p0`) to the input end (`p3`), so it
    /// keeps a committed wire's shape in either direction. The started-from end is fixed to its
    /// port; the free end follows the snapped port, else the pointer. Drawn inside the inner
    /// canvas, so it shares the pan/zoom transform with committed wires.
    pub(crate) fn record(self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (graph_ctx, geometry) = (ctx.graph_ctx, ctx.geometry);
        let view = graph_ctx.view();
        let ends = match self {
            Self::Output(drag) => geometry
                .center(view, drag.from)
                .zip(drag.free_end(geometry, view)),
            Self::Input(drag) => drag
                .free_end(geometry, view)
                .zip(geometry.center(view, drag.from)),
        };
        let Some((p0, p3)) = ends else {
            return;
        };
        let color = graph_ctx.port_color(graph_ctx.data_type(self.from()));
        let width = graph_ctx.app.theme.canvas.wire_at(ctx.zoom());
        WirePaint::from(color).stroke(ui, &Wire::new(p0, p3), width, None);
    }
}

/// Whether `wire` may land: type-compatible and not cycle-forming. The edit gate's question,
/// [`Graph::admit_bind`](scenarium::Graph::admit_bind), asked of the same authoring graph, so the
/// snap filter and `GraphIntent::into_patch` cannot answer differently. Both ends are live graph
/// nodes: the wire drops once its start is gone.
fn admits(graph_ctx: GraphCtx<'_>, DataWire { output, input }: DataWire) -> bool {
    graph_ctx
        .body()
        .admit_bind(graph_ctx.scope(), input, &Binding::Wire(output))
        .is_ok()
}

/// "Set const": a drag off the input `port` released on its own `node` (and not on a compatible
/// port) means the user wants a literal there. Returns the `SetInput { Const(default) }` intent, or
/// `None` when it doesn't apply: the port is unknown, or the input is already a const (which is not
/// clobbered).
fn const_drop(node: NodeCtx<'_>, port: InputPort) -> Option<GraphIntent> {
    let input = node.input(port.port)?;
    if matches!(input.binding(), Some(Binding::Const(_))) {
        return None;
    }
    let default = input.default()?;
    Some(GraphIntent::set_input(port, Binding::Const(default)))
}

#[cfg(test)]
mod tests;
