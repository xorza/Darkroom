//! [`PortLayer`]: one key domain's glyph snapshot, live for a frame and anchored across frames.

use std::collections::HashMap;

use glam::Vec2;
use palantir::{Rect, Response};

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
}

impl<K> Default for PortLayer<K> {
    fn default() -> Self {
        Self {
            live: HashMap::new(),
            offsets: HashMap::new(),
            started_drag: None,
        }
    }
}

impl<K: NodeKey> PortLayer<K> {
    /// Snapshots one widget's response `r` into `live`, and its offset from `node_min`, the layout
    /// corner its node had in the same frame, so any shared canvas-origin term cancels.
    pub(super) fn record(&mut self, key: K, r: Response, node_min: Vec2) {
        if let Some(rect) = r.layout_rect {
            self.offsets.insert(key, rect.center() - node_min);
        }
        let started = r.left.drag.started();
        if started && self.started_drag.is_none() {
            self.started_drag = Some(key);
        }
        self.live.insert(
            key,
            PortInfo {
                screen_rect: r.rect,
                hovered: r.hovered(),
                dragging: started || r.left.drag.delta().is_some(),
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
    }

    /// The glyph's center in canvas-local pre-transform coords, its node placed as `view` has it:
    /// for a node off screen too, so a wire leaving the viewport stays anchored to the port it runs
    /// to. `None` when the glyph hasn't measured yet or `view` does not place its node. An offset
    /// outlives its port's declaration, so the caller asks only for a port the node shows.
    pub(crate) fn center(&self, view: &GraphView, key: K) -> Option<Vec2> {
        let offset = *self.offsets.get(&key)?;
        Some(view.node_placements.get(&key.node())?.pos + offset)
    }

    /// First key in `keys` whose widget contains `pointer` (screen coords), or `None`.
    /// Geometrically at most one glyph sits under the pointer, so a rejected winner means "no
    /// snap", not "keep looking". Tests the post-transform/clip rect, so it sees through palantir's
    /// drag-capture hover suppression.
    pub(crate) fn first_containing(
        &self,
        pointer: Vec2,
        mut keys: impl Iterator<Item = K>,
    ) -> Option<K> {
        keys.find(|k| {
            self.live
                .get(k)
                .and_then(|i| i.screen_rect)
                .is_some_and(|r| r.contains(pointer))
        })
    }

    /// The glyph a drag started on this frame, or `None`; each drag-source controller (wire,
    /// preview spawn, event wire) latches on it and keeps only the glyphs it starts from.
    pub(crate) const fn started_drag(&self) -> Option<K> {
        self.started_drag
    }

    pub(crate) fn dragging(&self, key: K) -> bool {
        self.live.get(&key).is_some_and(|i| i.dragging)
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
    /// Post-transform/clip screen rect for pointer hit-test (snap), which bypasses palantir's
    /// drag-capture hover suppression by reading geometry directly.
    screen_rect: Option<Rect>,
    /// `true` when the port should paint with its hover color: filled from `response.hovered` in
    /// `rebuild`, and forced on via `set_hovered` for an active drag's snap target, which
    /// palantir's drag-capture suppression hides.
    hovered: bool,
    /// Continuous: a drag is live on this port, the frame it started among them. Read on the start
    /// port to detect release.
    dragging: bool,
}
