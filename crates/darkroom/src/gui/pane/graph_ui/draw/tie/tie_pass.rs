//! [`TiePass`]: the ties on the canvas as widgets. Each band paints, and records its hover and press
//! targets, squares along the band and its head; a selected one records its knob too. A hover lights
//! the tie's wires, a press selects it and starts the group drag, and the knob's drag turns the band.

use glam::Vec2;
use palantir::{Canvas, CanvasScope, Configure, Panel, Sense};
use scenarium::GraphId;

use crate::core::document::item_id::ItemId;
use crate::core::document::tie::{TieAngle, TieId};
use crate::gui::frame::canvas_action::{CanvasAction, PressAction};
use crate::gui::frame::grip::Grip;
use crate::gui::pane::graph_ui::draw::tie::band::{BandAxes, BandInk, BandLook, KNOB_HIT_RADIUS};
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::handle;
use crate::gui::pane::graph_ui::probe::tie_probe::TieProbe;
use crate::gui::pane::graph_ui::scene::tie_layout::TieLayout;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::{Ui, UiAction};

/// The canvas pass the ties record in: the draw context, the layout of their bands, and the tie
/// line they light under.
#[derive(Debug)]
pub(crate) struct TiePass<'a, 't> {
    pub(crate) draw_ctx: DrawCtx<'a>,
    pub(crate) ties: &'a TieLayout,
    pub(crate) line: &'a mut TieProbe<'t>,
}

impl TiePass<'_, '_> {
    /// Paints each band with a strand on screen and records its targets: the tiles, and on a
    /// selected tie its knob. Runs after the wires and before the node bodies, so
    /// a body covers a band as it covers wires, and wins a press over it.
    pub(crate) fn record(&mut self, canvas: &mut CanvasScope<'_, Ui>) {
        let draw_ctx = self.draw_ctx;
        let (theme, graph) = (draw_ctx.theme(), draw_ctx.graph_ctx().graph());
        for band in self
            .ties
            .bands()
            .iter()
            .filter(|band| band.strand_count() > 0)
        {
            let axes = BandAxes::of(band);
            let item = ItemId::Tie(band.tie);
            let held = draw_ctx.is_held(item);
            // Probed ahead of the cull, as a wire is: a line that pans the canvas under it still
            // joins the tie it crossed out of view.
            let crossed = self.line.cross_band(band.tie, axes.reach());
            if !held && !draw_ctx.cull().keeps_rect(axes.bounds(theme.stroke.fine)) {
                continue;
            }
            let selected = draw_ctx.is_selected(item);
            let ink = if crossed {
                BandInk::Crossed
            } else if selected || canvas.ui().is_hover_within(wid::tie_body(graph, band.tie)) {
                BandInk::Lit
            } else {
                BandInk::Rest
            };
            axes.paint(
                canvas.ui(),
                theme,
                BandLook {
                    ink,
                    selected,
                    pinned: matches!(band.angle, TieAngle::Pinned(_)),
                },
            );
            record_tiles(canvas, graph, band.tie, axes);
            if selected || held {
                record_knob(canvas, graph, band.tie, axes.knob_center());
            }
        }
    }
}

fn record_tiles(canvas: &mut CanvasScope<'_, Ui>, graph: GraphId, tie: TieId, axes: BandAxes) {
    // The tiles run in a line, so the outer two span them all.
    let mut tiles = axes.hit_tiles();
    let first = tiles.next().expect("a reach has two ends");
    let bounds = first.union(tiles.last().expect("a reach has two ends"));
    canvas.at(bounds.min, |ui| {
        Canvas::new()
            .id(wid::tie_body(graph, tie))
            .size(bounds.size)
            .show(ui, |canvas| {
                for (idx, tile) in axes.hit_tiles().enumerate() {
                    let tile = canvas.at(tile.min - bounds.min, |ui| {
                        Panel::zstack()
                            .id(wid::tie_tile(graph, tie, idx))
                            .size(tile.size)
                            .sense(Sense::CLICK | Sense::DRAG)
                            .show(ui, |_| {})
                            .response
                    });
                    handle::item(canvas.ui(), tile, graph, ItemId::Tie(tie));
                }
            })
    });
}

fn record_knob(canvas: &mut CanvasScope<'_, Ui>, graph: GraphId, tie: TieId, center: Vec2) {
    let knob = canvas.at(center - Vec2::splat(KNOB_HIT_RADIUS), |ui| {
        Panel::zstack()
            .id(wid::tie_knob(graph, tie))
            .size(KNOB_HIT_RADIUS * 2.0)
            .sense(Sense::CLICK | Sense::DRAG)
            .show(ui, |_| {})
            .response
    });
    let ui = canvas.ui();
    handle::drags(ui, knob, graph, Grip::Knob(tie));
    knob.on_double_click(ui, move |_| UiAction::Canvas {
        graph,
        action: CanvasAction::Press(PressAction::FreeAngle(tie)),
    });
}
