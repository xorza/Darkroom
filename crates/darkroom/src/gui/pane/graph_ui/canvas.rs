//! The canvas's widget ids, one set per graph pane, and the coordinate space between them.
//!
//! A graph pane is two nested palantir canvases: an **outer** one that fills the pane, paints the
//! backdrop, and routes input no node or port captured; and an **inner** one carrying the pan/zoom
//! [`TranslateScale`](palantir::TranslateScale), under which node bodies, wires and shapes are
//! recorded. The transform between them is
//! [`Viewport::to_world`](crate::core::document::viewport::Viewport::to_world).

use crate::gui::ui_action::Ui;
use glam::Vec2;
use palantir::WidgetId;
use scenarium::GraphId;

use crate::core::document::viewport::Viewport;
use crate::gui::graph_ctx::GraphCtx;

/// The outer (pan-capture) canvas.
pub(crate) fn outer_wid(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.canvas.outer", graph))
}

pub(super) fn dots_wid(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.canvas.dots", graph))
}

/// The inner (transformed) canvas, the widget seed and the pre-transform origin of wire draws.
pub(super) fn inner_wid(graph: GraphId) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.canvas.inner", graph))
}

/// The size of the canvas on screen; `None` until it first recorded.
pub(super) fn size(ui: &Ui, graph: GraphId) -> Option<Vec2> {
    ui.response_for(outer_wid(graph))
        .layout_rect
        .map(|rect| Vec2::new(rect.size.w, rect.size.h))
}

/// Where a command that names no place acts on a graph pane.
#[derive(Clone, Copy, Debug)]
pub(super) struct Aim {
    /// In the window's logical pixels.
    pub(super) window: Vec2,
    pub(super) world: Vec2,
}

impl Aim {
    /// The pointer, or the pane's center when the pointer is outside it, as a pick from the menu
    /// bar leaves it, or nowhere, as a touch does. `None` until the canvas first recorded.
    pub(super) fn of(ui: &Ui, graph_ctx: GraphCtx<'_>) -> Option<Self> {
        let resp = ui.response_for(outer_wid(graph_ctx.graph()));
        let rect = resp.rect?;
        let size = Vec2::new(rect.size.w, rect.size.h);
        let inside = |local: &Vec2| {
            local.x >= 0.0 && local.y >= 0.0 && local.x <= size.x && local.y <= size.y
        };
        let local = resp.pointer_local.filter(inside).unwrap_or(size * 0.5);
        Some(Self {
            window: rect.min + local,
            world: graph_ctx.camera().to_world(local),
        })
    }
}

/// Where the left drag on `handle`, a widget of the inner canvas, went down, in canvas-world
/// coords; `None` with no such drag or off-surface. The press and its travel are the last record's,
/// whose camera is the stored one.
pub(super) fn world_press(ui: &Ui, graph_ctx: GraphCtx<'_>, handle: WidgetId) -> Option<Vec2> {
    let recorded = graph_ctx.view().viewport.landed(ui.display());
    let pointer = world_pointer(ui, graph_ctx.graph(), recorded)?;
    Some(pointer - ui.response_for(handle).left.drag.delta()?)
}

/// The pointer in canvas-world coords under `viewport`, or `None` off-surface.
pub(crate) fn world_pointer(ui: &Ui, graph: GraphId, viewport: Viewport) -> Option<Vec2> {
    ui.response_for(outer_wid(graph))
        .pointer_local
        .map(|local| viewport.to_world(local))
}
