//! The node cards of a graph pane, a preview's among them.
//!
//! A preview's card is the one special one, so its parts ask whether the node is a preview. Refused: a
//! card form with an enum for each part, for one variation.

mod card;
pub(crate) mod header;
mod node_footer;
mod node_menu;
pub(super) mod node_record;
pub(crate) mod port_row;
pub(crate) mod preview_row;

use std::mem;

use palantir::{
    Align, Border, CanvasScope, Configure, FontWeight, Panel, Sense, Shadow, Size, SizeSpec, Text,
    TextStyle, TextWrap, Track, Visibility,
};

use crate::core::document::graph_view::StackedNode;
use crate::core::document::item_id::ItemId;
use crate::core::worker_record::ExecStatus;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::handle;
use crate::gui::pane::graph_ui::node_ui::node_record::NodeRecord;
use crate::gui::pane::graph_ui::probe::breaker_probe::BreakerProbe;
use crate::gui::pane::graph_ui::scene::detail_level::DetailLevel;
use crate::gui::pane::graph_ui::wid;
use crate::gui::theme::{CardTier, Theme};
use crate::gui::ui_action::Ui;
use crate::gui::widgets::support;

/// What the recorder of every graph node keeps for the next pass, scratch alone; `draw_all` is the
/// single entry point.
#[derive(Default, Debug)]
pub(super) struct NodeUi {
    /// Row tracks staged for the port grids, grown to the widest node seen. `Grid::show` copies its
    /// tracks into the tree's arena and every row takes the same track, so one buffer serves the
    /// frame and each node slices the prefix it needs.
    row_tracks: Vec<Track>,
    /// The draw sweep's back-to-front node order, grown to the largest graph seen. Sized to the
    /// whole graph, as the sweep resolves stacking before it can cull.
    paint_order: Vec<StackedNode>,
}

impl NodeUi {
    /// Records the body of every node the canvas keeps, plus the one that owns the focus and the
    /// one whose widget holds the pointer; culled ones are skipped entirely.
    pub(super) fn draw_all(
        &mut self,
        canvas: &mut CanvasScope<'_, Ui>,
        draw_ctx: DrawCtx<'_>,
        probe: &mut BreakerProbe<'_>,
    ) {
        // Paint back-to-front, so the last item drawn is frontmost; `GraphIntent::Raise` lifts a
        // clicked item past the rest.
        //
        // Culled nodes get no measure, arrange or paint; every widget id in a node's subtree
        // derives from its `NodeId`, so culling a sibling re-keys nothing. Palantir drops widget
        // state for ids not recorded this frame, so a node whose subtree holds the keyboard focus
        // (an in-progress edit) stays recorded even off-screen, or panning away mid-edit would
        // discard the draft.
        //
        // Swapped out for the sweep because each node hands the whole `NodeUi` to its widget.
        let mut order = mem::take(&mut self.paint_order);
        let graph_ctx = draw_ctx.graph_ctx();
        let geometry = draw_ctx.geometry();
        graph_ctx.paint_order(&mut order);
        for &StackedNode { node_id, placement } in &order {
            let world = geometry.node_world_rect(node_id, placement.pos);
            if !draw_ctx.cull().keeps_node(world)
                && !canvas
                    .ui()
                    .is_focus_within(wid::body(graph_ctx.graph(), node_id))
                && !draw_ctx.is_held(ItemId::Node(node_id))
            {
                // A breaker that panned or zoomed mid-stroke still cuts what it crossed out of
                // view: culled is unpainted, not unprobed.
                if world.is_some_and(|rect| probe.crosses_rect(rect)) {
                    probe.mark_broken_node(node_id);
                }
                continue;
            }
            let node_ctx = graph_ctx
                .node(node_id)
                .expect("the paint order lists the context's own placements");
            canvas.at(node_ctx.pos, |ui| {
                self.draw_node(ui, node_ctx, draw_ctx, probe);
            });
            geometry.expect(canvas.ui(), node_ctx);
        }
        self.paint_order = order;
    }

    fn draw_node(
        &mut self,
        ui: &mut Ui,
        node_ctx: NodeCtx<'_>,
        draw_ctx: DrawCtx<'_>,
        probe: &mut BreakerProbe<'_>,
    ) {
        let (theme, node) = (node_ctx.theme(), node_ctx);
        let body = wid::body(node.graph_ctx.graph(), node.node_id);
        // A node whose field holds the focus keeps its words at any zoom: a field laid out
        // unpainted would still take what is typed.
        let draw_ctx = if ui.is_focus_within(body) {
            draw_ctx.with_detail(DetailLevel::Full)
        } else {
            draw_ctx
        };

        // Probe the body against the breaker polyline: a hit recolors the border and flags the node
        // for deletion on release. The rect is the `node_world_rect` the cull and rubber band test,
        // so all three agree even when the document moved the node under a live gesture. A node
        // never recorded has no size, so the breaker can't catch it until next frame.
        let world = draw_ctx.geometry().node_world_rect(node.node_id, node.pos);
        let broken = world.is_some_and(|rect| probe.crosses_rect(rect));
        if broken {
            probe.mark_broken_node(node.node_id);
        }
        let hover = wid::hover(ui, node.graph_ctx.graph(), node.node_id);
        let selected = draw_ctx.is_selected(ItemId::Node(node_ctx.node_id));
        // The border width is always the selection width so selecting never resizes the node
        // (stroke folds into padding). Only the color changes: the breaker alarm wins, then the
        // ghost node's color, then `Theme::card_border`'s selected or resting.
        let border_width = theme.card.border_width;
        let tier = if broken {
            CardTier::Broken
        } else if selected {
            CardTier::Selected
        } else {
            CardTier::Resting
        };
        let border = if node.ghost() && tier != CardTier::Broken {
            // A ghost node for a node whose func is gone from the library reads as broken but deletable.
            theme.status.error
        } else {
            theme.card_border(tier)
        };
        // One slot: live status outranks the ambient elevation shadow.
        let shadow = node_shadow(theme, node.exec_status());
        // A node with no rects yet is laid out unseen, so it and its wires appear together: a
        // wire reads its port's rect, which only a layout gives. As egui's `sizing_pass` measures
        // a Ui it does not show, and React Flow draws an edge only once its nodes are measured.
        // Refused: painting the node without its wires for a frame.
        let visibility = if world.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };

        let row_tracks = &mut self.row_tracks;
        // At the title level the title stands over the laid-out rows, so the body is a stack of the
        // two; its size is the rows' alone, which the title's box takes from the last frame that
        // measured the node, before a cull or not. The
        // minimum width sits on the rows, less the stroke the body pads with, not on the body: a
        // wider body would leave the header, the footer and the output ports short of its right
        // edge.
        let min_width = if node.preview() {
            theme.card.preview_min_width
        } else {
            theme.card.min_width
        };
        let shown = Panel::zstack()
            .id(body)
            .visibility(visibility)
            .size(SizeSpec::HUG)
            .sense(Sense::CLICK | Sense::DRAG)
            .chrome(
                theme
                    .card_chrome()
                    .with_border(Border::new(border, border_width))
                    .with_shadow(shadow),
            )
            .show(ui, |ui| {
                Panel::vstack()
                    .id_salt("rows")
                    .min_size((min_width - 2.0 * border_width, 0.0))
                    .size(SizeSpec::HUG)
                    .show(ui, |ui| {
                        let record = NodeRecord {
                            node: node_ctx,
                            draw_ctx,
                            hover,
                        };
                        header::show(ui, &record);
                        port_row::show(ui, &record, row_tracks);
                        if node.preview() {
                            preview_row::show(ui, &record);
                        }
                        node_footer::show(ui, &record);
                    });
                if draw_ctx.detail() == DetailLevel::Title
                    && let Some(rect) = world
                {
                    let stroke = 2.0 * border_width;
                    let rows = Size::new(rect.size.w - stroke, rect.size.h - stroke);
                    standing_title(ui, node_ctx, rows);
                }
            })
            .response;
        let graph = node.graph_ctx.graph();
        handle::item(ui, shown, graph, ItemId::Node(node.node_id));
        node_menu::show(ui, node.graph_ctx, node.node_id);
    }
}

/// A node's title at the title level: caption size on screen where the level starts, then sized
/// with the canvas so a node zoomed further out reads smaller; centered in a box of its rows'
/// `size` so it never sizes the node, and cut with an ellipsis. A preview keeps its picture, so its
/// title stands in the header band above it. Refused: one size on screen at every zoom, which read
/// as large on a node a few pixels wide as on one at the level's start.
fn standing_title(ui: &mut Ui, node: NodeCtx<'_>, size: Size) {
    let theme = node.theme();
    let scaled = |px| DetailLevel::title_px(px, theme.font.body);
    let (align, inset) = if node.preview() {
        (Align::TOP, scaled(theme.space.sm))
    } else {
        (Align::CENTER, 0.0)
    };
    let style = TextStyle {
        weight: FontWeight::BOLD,
        ..support::sized_text(ui, scaled(theme.font.caption))
    };
    Panel::zstack()
        .id_salt("standing_title")
        .size(size)
        .padding((scaled(theme.space.sm), inset))
        .child_align(align)
        .show(ui, |ui| {
            Text::new(node.name())
                .style(&style)
                .text_wrap(TextWrap::Ellipsis)
                .show(ui);
        });
}

/// The node body's one shadow: the status frame for a last-run outcome that asks for attention,
/// in place of the resting shadow every card casts.
const fn node_shadow(theme: &Theme, status: &ExecStatus) -> Shadow {
    match theme.exec_frame(status) {
        Some(color) => theme.elevation.frame(color),
        None => theme.elevation.resting,
    }
}

#[cfg(test)]
mod tests;
