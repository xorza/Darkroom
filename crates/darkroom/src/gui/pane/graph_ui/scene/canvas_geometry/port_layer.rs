//! [`PortLayer`]: one key domain's glyph snapshot, live for a frame and anchored across frames.

use std::collections::HashMap;

use glam::Vec2;
use palantir::{DragState, Response, WidgetId};

use scenarium::NodeId;

use crate::core::document::graph_view::GraphView;
use crate::gui::node_key::NodeKey;

/// One key-domain's port snapshot, in two tiers by lifetime:
///
/// - `live` is cleared and rebuilt every frame from last frame's responses, and holds the glyphs of
///   the nodes that recorded in it alone.
/// - `offsets` (per-widget intra-node offset, `widget_rect.center - node_rect.min`) is kept across
///   frames and tab switches. An offset depends only on the node's content, not its position, so on
///   the frame after switching back to a graph's tab, where none of its widgets recorded, centers
///   still resolve from `node.pos + cached_offset` and wires draw. Keyed by the globally-unique
///   domain key, so it spans every open graph; a document reload drops the whole `GraphUi`.
#[derive(Debug)]
pub(crate) struct PortLayer<K> {
    live: HashMap<K, PortInfo>,
    offsets: HashMap<K, Vec2>,
    /// The glyph a drag started on this frame, noted as the walk records it. One press starts at
    /// most one drag, so the controllers latching off it need not probe every candidate glyph.
    started_drag: Option<K>,
    /// The glyph the pointer is over with nothing on top of it, a held drag or not.
    drop_target: Option<K>,
}

impl<K> Default for PortLayer<K> {
    fn default() -> Self {
        Self {
            live: HashMap::new(),
            offsets: HashMap::new(),
            started_drag: None,
            drop_target: None,
        }
    }
}

impl<K: NodeKey> PortLayer<K> {
    /// Snapshots one widget's response `r` into `live`, and its offset from `node_min`, the layout
    /// corner its node had in the same frame, so any shared canvas-origin term cancels.
    /// `drop_target` is [`Ui::drop_target`](palantir::widget::Recorder::drop_target)'s.
    pub(super) fn record(
        &mut self,
        key: K,
        r: Response,
        node_min: Vec2,
        drop_target: Option<WidgetId>,
    ) {
        if let Some(rect) = r.layout_rect {
            self.offsets.insert(key, rect.center() - node_min);
        }
        if r.left.drag.started() && self.started_drag.is_none() {
            self.started_drag = Some(key);
        }
        if drop_target == Some(r.id) {
            self.drop_target = Some(key);
        }
        self.live.insert(
            key,
            PortInfo {
                hovered: r.hovered(),
                drag: r.left.drag,
            },
        );
    }

    /// Drop the offsets of every glyph on a node `keep` refuses; see
    /// [`CanvasGeometry::retain_nodes`](crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry::retain_nodes).
    pub(super) fn retain_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.offsets.retain(|key, _| keep(key.node()));
    }

    /// Forget last frame's snapshots, keeping the offsets and the capacity.
    pub(super) fn begin_frame(&mut self) {
        self.live.clear();
        self.started_drag = None;
        self.drop_target = None;
    }

    /// The glyph's center in canvas-local pre-transform coords, its node placed as `view` has it:
    /// for a node off screen too, so a wire leaving the viewport stays anchored to the port it runs
    /// to. `None` when the glyph hasn't measured yet or `view` does not place its node. An offset
    /// outlives its port's declaration, so the caller asks only for a port the node shows.
    pub(crate) fn center(&self, view: &GraphView, key: K) -> Option<Vec2> {
        let offset = *self.offsets.get(&key)?;
        Some(view.node_placements.get(&key.node())?.pos + offset)
    }

    /// The glyph a wire let go now lands on, or `None`: the topmost widget under the pointer, so a
    /// glyph hidden behind another node is none. Read through a held drag, which keeps the hover on
    /// the glyph it started from.
    pub(crate) const fn drop_target(&self) -> Option<K> {
        self.drop_target
    }

    /// The glyph a drag started on this frame, or `None`; each drag-source controller (wire,
    /// preview spawn, event wire) latches on it and keeps only the glyphs it starts from.
    pub(crate) const fn started_drag(&self) -> Option<K> {
        self.started_drag
    }

    /// The left drag on `key`'s glyph: [`DragState::None`] for one its node no longer shows.
    pub(crate) fn drag(&self, key: K) -> DragState {
        self.live.get(&key).map_or(DragState::None, |i| i.drag)
    }

    pub(crate) fn is_hovered(&self, key: K) -> bool {
        self.live.get(&key).is_some_and(|i| i.hovered)
    }

    /// Force the hover flag on (idempotent): the active drag's snap target, which palantir's
    /// drag-capture suppression hides from `response.hovered`.
    pub(crate) fn set_hovered(&mut self, key: K) {
        if let Some(info) = self.live.get_mut(&key) {
            info.hovered = true;
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PortInfo {
    /// `true` when the port should paint with its hover color: filled from `response.hovered` in
    /// `rebuild`, and forced on via `set_hovered` for an active drag's snap target, which
    /// palantir's drag-capture suppression hides.
    hovered: bool,
    /// Read on the port a wire started from, for how its drag ends.
    drag: DragState,
}
