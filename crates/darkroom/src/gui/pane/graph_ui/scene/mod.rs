//! What a pass over the graph pane reads: last frame's port and node geometry, and the region
//! the viewport keeps. Both are resolved once a pass and shared through
//! [`DrawCtx`](crate::gui::pane::graph_ui::draw_ctx::DrawCtx).

pub(crate) mod canvas_geometry;
pub(crate) mod cull_region;
pub(crate) mod detail_level;
pub(crate) mod glyph;
pub(crate) mod node_shape;
pub(crate) mod tie_layout;
pub(crate) mod wire;
