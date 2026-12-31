//! What the wire breaker's scribble looks like and what its release cuts. The scribble itself is
//! [`Scribble`].

use palantir::{LineCap, LineJoin, Shape, Stroke};
use scenarium::NodeId;

use crate::core::document::wire_key::{DataWire, WireKey};
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::probe::breaker_probe::CutMarks;
use crate::gui::pane::graph_ui::probe::scribble::Scribble;
use crate::gui::ui_action::Ui;

pub(crate) fn record(scribble: &Scribble, ui: &mut Ui, ctx: DrawCtx<'_>) {
    let (theme, zoom) = (ctx.theme(), ctx.zoom());
    if scribble.points.len() < 2 {
        return;
    }
    ui.add_shape(
        Shape::polyline(&scribble.points),
        Stroke::new(theme.canvas.breaker_stroke, theme.canvas.wire_at(zoom))
            .with_cap(LineCap::Round)
            .with_join(LineJoin::Round),
    );
}

/// Cuts what the last pass drew the scribble across, which is what a release showed it to cut.
///
/// A wire may be gone by now, as an undo ahead of the release puts back what its input held before,
/// which is not what the stroke crossed: only one the graph still holds is cut. One a removed node
/// takes with it is not cut again, to avoid redundant history.
pub(crate) fn release(cut: &CutMarks, graph_ctx: GraphCtx<'_>, out: &mut DocumentQueue) {
    let CutMarks { wires, nodes } = cut;
    let (graph, body) = (graph_ctx.graph(), graph_ctx.body());
    let nodes = nodes.iter().filter(|&&node_id| body.holds(node_id));
    out.extend_graph(
        graph,
        nodes
            .clone()
            .map(|&node_id| GraphIntent::RemoveNode { node_id }),
    );
    let removed = |node: NodeId| nodes.clone().any(|&node_id| node_id == node);
    for wire in wires.iter().filter(|wire| wire.is_held_by(body)) {
        let cut = match *wire {
            WireKey::Data(DataWire { input, .. }) if !removed(input.node_id) => {
                GraphIntent::set_input(input, None)
            }
            WireKey::Event(subscription) if !wire.ends().into_iter().any(removed) => {
                GraphIntent::SetSubscription {
                    subscription,
                    to: false,
                }
            }
            WireKey::Data(_) | WireKey::Event(_) => continue,
        };
        out.push_graph(graph, cut);
    }
}

#[cfg(test)]
mod tests;
