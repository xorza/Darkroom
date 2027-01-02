//! The tie line: Shift+RMB-drag, or Ctrl+Shift+LMB-drag, across wires ties them into a new tie, or
//! into the first tie it crosses. `crates/darkroom/AGENTS.md`, "Wire ties", "The tie line is
//! Shift+RMB-drag", holds the decision. The drag of a tie's knob is
//! [`knob_drag`].

pub(crate) mod knob_drag;
pub(crate) mod tie_menu;

use palantir::{LineCap, Shape, Stroke};

use crate::core::document::item_id::ItemId;
use crate::core::document::tie::TieId;
use crate::core::edit::document_queue::DocumentQueue;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::route_insert::RouteInsert;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::draw::tie::band::{BandAxes, BandInk, BandLook};
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::probe::stroke_probe::TieMarks;
use crate::gui::pane::graph_ui::probe::tie_line::{TieLine, WireCrossing};
use crate::gui::pane::graph_ui::scene::tie_layout;
use crate::gui::ui_action::Ui;

/// Paints the line in the selection colour over the band it will put where it crosses wires and no
/// tie: centered on the mean of its crossings, square to the mean of the crossed strands, as
/// feedforward shows a gesture's result before it ends. `tied` is what this pass found it crossing.
pub(crate) fn record(line: &TieLine, tied: &TieMarks, ui: &mut Ui, ctx: DrawCtx<'_>) {
    let (theme, zoom) = (ctx.theme(), ctx.zoom());
    if let Some(preview) = preview(tied) {
        preview.paint(
            ui,
            theme,
            BandLook {
                ink: BandInk::Preview,
                selected: false,
                pinned: false,
            },
        );
    }
    ui.add_shape(
        Shape::line(line.start, line.end),
        Stroke::new(theme.tie.ring, theme.canvas.wire_at(zoom)).with_cap(LineCap::Round),
    );
}

/// The band a release would put, when the line crosses wires and no tie: at the mean of the
/// crossings, turned to the crossed strands as [`TieLayout`](tie_layout::TieLayout) will turn it.
fn preview(tied: &TieMarks) -> Option<BandAxes> {
    if !tied.ties.is_empty() {
        return None;
    }
    let center = tied.center()?;
    let dir = tie_layout::strand_dir(tied.wires.iter().map(|crossing| crossing.dir));
    Some(BandAxes::new(
        center,
        dir,
        u32::try_from(tied.wires.len()).expect("a line crosses fewer than 2^32 wires"),
    ))
}

/// What a released line ties, selecting the tie, of what the last pass drew it across and the graph
/// still holds, as an undo ahead of the release may have taken some: the wires join the first tie
/// it crossed, less those it holds already, or tie into a new one at the mean of their crossings. A
/// line across nothing ties nothing.
pub(crate) fn release(tied: &TieMarks, graph_ctx: GraphCtx<'_>, out: &mut DocumentQueue) {
    let (graph, body, view) = (graph_ctx.graph(), graph_ctx.body(), graph_ctx.view());
    let mut tied = tied.clone();
    tied.wires.retain(|crossing| crossing.wire.is_held_by(body));
    tied.ties
        .retain(|crossing| view.ties.contains_key(&crossing.tie));
    let insert = |crossing: &WireCrossing| RouteInsert {
        wire: crossing.wire,
        at: crossing.piece,
    };
    let target = tied
        .ties
        .iter()
        .min_by(|a, b| a.along.total_cmp(&b.along))
        .map(|crossing| crossing.tie);
    let tie = if let Some(tie) = target {
        let wires: Vec<RouteInsert> = tied
            .wires
            .iter()
            .filter(|crossing| {
                !view
                    .routes
                    .get(&crossing.wire)
                    .is_some_and(|route| route.contains(tie))
            })
            .map(insert)
            .collect();
        if wires.is_empty() {
            return;
        }
        out.push_graph(graph, GraphIntent::JoinTie { tie, wires });
        tie
    } else if let Some(pos) = tied.center() {
        let tie = TieId::unique();
        out.push_graph(
            graph,
            GraphIntent::TieWires {
                tie,
                pos,
                wires: tied.wires.iter().map(insert).collect(),
            },
        );
        tie
    } else {
        return;
    };
    out.push_graph(
        graph,
        GraphIntent::SetSelection {
            to: [ItemId::Tie(tie)].into_iter().collect(),
        },
    );
}

#[cfg(test)]
mod tests;
