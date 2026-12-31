//! [`WireUi`]: the data wire a drag off a port pulls.

use glam::Vec2;
use palantir::{Drag, WidgetId};
use scenarium::{Binding, GraphId};

use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::expose_port::ExposedEnd;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::draw::wire::WirePaint;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;
use crate::gui::pane::graph_ui::scene::wire::Wire;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::{PortKind, PortRef};
use crate::gui::ui_action::Ui;

/// A new wire in flight (see [`GlyphDrag`]), pulled from a port of either kind. Committed wires are
/// painted by
/// [`WirePass::draw_data_wires`](crate::gui::pane::graph_ui::draw::wire::WirePass::draw_data_wires).
#[derive(Debug)]
pub(crate) struct WireUi {
    drag: GlyphDrag<PortRef, PortRef>,
}

impl WireUi {
    pub(crate) const fn new(from: PortRef, at: Vec2) -> Self {
        Self {
            drag: GlyphDrag::new(from, at),
        }
    }

    /// Whether the node still declares the port the wire starts from.
    pub(crate) fn stands(&self, graph_ctx: GraphCtx<'_>) -> bool {
        Glyph::from(self.drag.from).is_declared(graph_ctx)
    }

    pub(crate) fn step(&mut self, drag: &Drag, ctx: CanvasCtx<'_>) {
        self.drag.at = ctx.world(drag.at);
        self.drag.snap = snap_target(ctx, self.drag.from, drag.over);
    }

    /// Lands the wire where the last step left it, over the widget `over`: a compatible port takes
    /// it, a drop on a boundary node exposes the port, an input dropped on its own body gets a
    /// const, and a drop on empty canvas returns the port the wire grew out of, which the palette
    /// opens on.
    pub(crate) fn release(
        &self,
        over: Option<WidgetId>,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) -> Option<PortRef> {
        let graph = ctx.graph_ctx().graph();
        let from = self.drag.from;
        if let Some(end) = self.drag.snap {
            out.push_graph(graph, wire(from, end));
            return None;
        }
        if over == Some(canvas::outer_wid(graph)) {
            return Some(from);
        }
        let on = ctx.node_under(over)?;
        if on.node_id == from.node_id {
            if let Some(set_const) = const_drop(on, from) {
                out.push_graph(graph, set_const);
            }
        } else if let Some(exposed) = exposed_on_boundary(on, from) {
            out.push_plan(graph, exposed);
        }
        None
    }

    /// The port the wire would land on.
    pub(crate) fn snapped(&self) -> Option<Glyph> {
        self.drag.snap.map(Glyph::from)
    }

    /// Paints the drag preview: a cubic from the start port's center to the snapped target's center,
    /// else the pointer. Drawn inside the inner canvas, so it shares the pan/zoom transform with
    /// committed wires.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (graph_ctx, geometry) = (ctx.graph_ctx(), ctx.geometry());
        let start_port = self.drag.from;
        let ends = geometry
            .center(graph_ctx.view(), start_port)
            .zip(self.drag.free_end(geometry, graph_ctx.view()));
        let Some((start, end)) = ends else {
            return;
        };
        // Oriented by kind (`p0` the output end), so the preview matches the committed curve.
        let (p0, p3) = match start_port.kind {
            PortKind::Output => (start, end),
            PortKind::Input => (end, start),
        };
        let theme = graph_ctx.theme();
        let drag_data_type = graph_ctx.data_type(start_port);
        let color = graph_ctx.port_color(drag_data_type);
        let width = theme.canvas.wire_at(ctx.zoom());
        WirePaint::from(color).stroke(ui, &Wire::new(p0, p3), width, None);
    }
}

/// The port `over` is, where a wire from `start` may land: opposite kind, a different node,
/// type-compatible, and not cycle-forming.
fn snap_target(ctx: CanvasCtx<'_>, start: PortRef, over: Option<WidgetId>) -> Option<PortRef> {
    let graph_ctx = ctx.graph_ctx();
    let node = ctx
        .node_under(over)
        .filter(|node| node.node_id != start.node_id)?;
    let port = node
        .ports(start.kind.opposite())
        .find(|&port| over == Some(wid::port_circle(graph_ctx.graph(), port)))?;
    accepts_wire(graph_ctx, start, port).then_some(port)
}

/// Whether a wire dragged from `start` may land on `port`: the edit gate's question,
/// [`Graph::admit_bind`](scenarium::Graph::admit_bind), asked of the same authoring graph, so the
/// snap filter and `GraphIntent::into_step` cannot answer differently. Both ends are live graph
/// nodes: the wire drops once its start is gone.
fn accepts_wire(graph_ctx: GraphCtx<'_>, start: PortRef, port: PortRef) -> bool {
    // `start.kind` fixes which side is the producer and which the consumer.
    let (producer, consumer) = match start.kind {
        PortKind::Output => (start, port),
        PortKind::Input => (port, start),
    };
    let input = consumer.input_port().expect("a wire lands on an input");
    let output = producer.output_port().expect("a wire reads an output");
    graph_ctx
        .body()
        .admit_bind(graph_ctx.scope(), input, &Binding::Wire(output))
        .is_ok()
}

/// The port a held wire from `start` adds to the pane's compound when released on `boundary`; `None`
/// off a boundary node, or on the side that does not take it.
fn exposed_on_boundary(boundary: NodeCtx<'_>, start: PortRef) -> Option<Plan> {
    let graph_ctx = boundary.graph_ctx;
    let GraphId::Compound(compound) = graph_ctx.graph() else {
        return None;
    };
    let end = match start.input_port() {
        Some(input) => ExposedEnd::Input(input),
        None => ExposedEnd::Output(start.output_port()?),
    };
    end.expose(
        graph_ctx.document(),
        graph_ctx.library(),
        compound,
        boundary.node_id,
    )
}

/// "Set const": an input-port drag released on its own `node` (and not on a compatible port) means
/// the user wants a literal there. Returns the `SetInput { Const(default) }` intent, or `None` when
/// it doesn't apply: the drag started on an output, the port is unknown, or the input is already a
/// const (which is not clobbered).
fn const_drop(node: NodeCtx<'_>, start: PortRef) -> Option<GraphIntent> {
    let port = start.input_port()?;
    let input = node.input(port.port)?;
    if matches!(input.binding(), Some(Binding::Const(_))) {
        return None;
    }
    let default = input.default()?;
    Some(GraphIntent::set_input(port, Binding::Const(default)))
}

/// The `GraphIntent::SetInput` binding a snapped `(start, end)` `PortRef` pair (one `Input`, one
/// `Output`, guaranteed by [`snap_target`]) commits. A cycle-forming pair never reaches here:
/// [`snap_target`] refuses to snap one, and `GraphIntent::into_step` rejects any that slips through.
fn wire(start: PortRef, end: PortRef) -> GraphIntent {
    let pair = start
        .input_port()
        .zip(end.output_port())
        .or_else(|| end.input_port().zip(start.output_port()));
    // Both entries into a commit snap through `snap_target`, which only offers
    // `start.kind.opposite()`; a same-kind pair means that invariant broke upstream, and dropping
    // it would hide the break behind a wire that just doesn't land.
    let Some((input, output)) = pair else {
        unreachable!("a wire committed a {:?} → {:?} pair", start.kind, end.kind);
    };
    GraphIntent::SetInput {
        input,
        to: Some(Binding::Wire(output)),
    }
}

#[cfg(test)]
mod tests;
