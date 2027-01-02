//! [`SelectionUi`]: the rubber band.

use std::collections::BTreeSet;

use glam::Vec2;
use palantir::{Border, Paint, Rect, Shape};

use crate::core::document::item_id::ItemId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::theme::Theme;
use crate::gui::ui_action::Ui;

/// A rubber band in flight, in inner-canvas pre-transform (world) coords, the frame node positions
/// live in. The nodes it intersects and the ties whose centers it holds highlight live, and a
/// release selects them.
#[derive(Debug)]
pub(crate) struct SelectionUi {
    start: Vec2,
    cur: Vec2,
    /// What the sweep adds to: the selection the band extends, or nothing.
    base: BTreeSet<ItemId>,
    /// The swept set, sorted and deduplicated so
    /// [`Selection::contains`](crate::gui::pane::graph_ui::selection::Selection::contains) can
    /// binary-search it. Owned here rather than written into the document, which the gesture
    /// touches once, on release.
    swept: Vec<ItemId>,
}

impl SelectionUi {
    /// A band from the world point `start`, which adds to `base`.
    pub(crate) const fn new(start: Vec2, base: BTreeSet<ItemId>) -> Self {
        Self {
            start,
            cur: start,
            base,
            swept: Vec::new(),
        }
    }

    /// What reads as selected while the band is held.
    pub(crate) fn preview(&self) -> &[ItemId] {
        &self.swept
    }

    /// Sweeps the canvas as it is now with the band's corner at the world point `at`.
    pub(crate) fn step(&mut self, at: Vec2, ctx: CanvasCtx<'_>) {
        self.cur = at;
        let graph_ctx = ctx.graph_ctx();
        let rect = self.rect();
        let swept = &mut self.swept;
        swept.clear();
        swept.extend(self.base.iter().copied());
        let geometry = &ctx.scene().geometry;
        for (&node_id, placed) in &graph_ctx.view().node_placements {
            // The cached-size world rect, so nodes the viewport cull skipped still sweep.
            // Never-measured nodes can't be hit yet.
            let body = geometry.node_world_rect(node_id, placed.pos);
            if body.is_some_and(|body| rect.intersects(body)) {
                swept.push(ItemId::Node(node_id));
            }
        }
        swept.extend(
            graph_ctx
                .view()
                .ties
                .iter()
                .filter(|(_, placed)| rect.contains(placed.pos))
                .map(|(&tie, _)| ItemId::Tie(tie)),
        );
        // The sweep appends in paint order and can re-add a node the base already held, so both
        // properties `Selection::Swept` promises are restored here.
        swept.sort_unstable();
        swept.dedup();
    }

    /// Selects what the band swept.
    pub(crate) fn release(&self) -> GraphIntent {
        GraphIntent::SetSelection {
            to: self.swept.iter().copied().collect(),
        }
    }

    fn rect(&self) -> Rect {
        Rect::from_min_max(self.start.min(self.cur), self.start.max(self.cur))
    }

    /// Paints the band inside the inner canvas, so its world coords ride the nodes' pan/zoom
    /// transform. The border is a hairline on screen at every zoom: palantir scales a stroke by the
    /// canvas's transform, so its world width is the hairline over the zoom.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (theme, zoom) = (ctx.theme(), ctx.zoom());
        let rect = self.rect();
        if rect.area() <= f32::EPSILON {
            return;
        }
        ui.add_shape(
            Shape::rect().at(rect),
            Paint::from(theme.colors.selection_fill()).with_border(border(theme, zoom)),
        );
    }
}

fn border(theme: &Theme, zoom: f32) -> Border {
    Border::new(
        theme.colors.selection_border(),
        theme.stroke.hairline / zoom,
    )
}

#[cfg(test)]
mod tests;
