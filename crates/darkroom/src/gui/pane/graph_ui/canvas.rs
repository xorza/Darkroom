//! The canvas's widget ids, one set per graph pane, and the coordinate space between them.
//!
//! A graph pane is two nested palantir canvases: an **outer** one that fills the pane, paints the
//! backdrop, and routes input no node or port captured; and an **inner** one carrying the pan/zoom
//! [`TranslateScale`](palantir::TranslateScale), under which node bodies, wires and shapes are
//! recorded. The transform between them is
//! [`Viewport::to_world`](crate::core::document::viewport::Viewport::to_world).

use palantir::WidgetId;
use scenarium::GraphId;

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
