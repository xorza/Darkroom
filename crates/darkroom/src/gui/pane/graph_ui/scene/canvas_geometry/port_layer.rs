//! [`PortLayer`]: where the glyphs of one key domain stand on their nodes.

use std::collections::HashMap;

use glam::Vec2;
use scenarium::NodeId;

use crate::core::document::graph_view::GraphView;
use crate::gui::node_key::NodeKey;

/// Where each glyph of one key domain stands on its node, and which reads as hovered.
///
/// An offset, `widget_rect.center - node_rect.min`, depends on the node's content alone and not on
/// where it stands, so it is kept across frames and tab switches: a node that was not recorded still
/// has its ports at `node.pos + offset`, and its wires draw.
#[derive(Debug)]
pub(crate) struct PortLayer<K> {
    offsets: HashMap<K, Vec2>,
    /// The glyph under the pointer, or the one a held drag started from, which keeps the hover.
    hovered: Option<K>,
    /// The glyph the wire held would land on, which palantir shows no hover on during a drag.
    snapped: Option<K>,
}

impl<K> Default for PortLayer<K> {
    fn default() -> Self {
        Self {
            offsets: HashMap::new(),
            hovered: None,
            snapped: None,
        }
    }
}

impl<K: NodeKey> PortLayer<K> {
    pub(super) fn measure(&mut self, key: K, offset: Vec2) {
        self.offsets.insert(key, offset);
    }

    pub(super) const fn hover(&mut self, key: K) {
        self.hovered = Some(key);
    }

    /// Show the glyph `key` as the one a wire would land on, for this pass.
    pub(crate) const fn snap(&mut self, key: K) {
        self.snapped = Some(key);
    }

    /// Drop the offsets of every glyph on a node `keep` refuses; see
    /// [`CanvasGeometry::retain_nodes`](crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry::retain_nodes).
    pub(super) fn retain_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.offsets.retain(|key, _| keep(key.node()));
    }

    /// Forget what the last pass hovered, keeping the offsets.
    pub(super) const fn begin_pass(&mut self) {
        self.hovered = None;
        self.snapped = None;
    }

    /// From its node's corner to the glyph's center; `None` when it has not measured yet.
    pub(super) fn offset(&self, key: K) -> Option<Vec2> {
        self.offsets.get(&key).copied()
    }

    /// The glyph's center in canvas-local pre-transform coords, its node placed as `view` has it:
    /// for a node off screen too, so a wire leaving the viewport stays anchored to the port it runs
    /// to. `None` when the glyph hasn't measured yet or `view` does not place its node. An offset
    /// outlives its port's declaration, so the caller asks only for a port the node shows.
    pub(crate) fn center(&self, view: &GraphView, key: K) -> Option<Vec2> {
        let offset = self.offset(key)?;
        Some(view.node_placements.get(&key.node())?.pos + offset)
    }

    pub(crate) fn is_hovered(&self, key: K) -> bool {
        self.hovered == Some(key) || self.snapped == Some(key)
    }
}
