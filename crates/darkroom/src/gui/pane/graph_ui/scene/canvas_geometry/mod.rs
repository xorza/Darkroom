use std::collections::HashMap;
use std::fmt::Debug;

use glam::Vec2;
use palantir::{Rect, Size, Ui};
use scenarium::{EventPort, NodeId, Subscription, TriggerPort};

use crate::core::document::wire_key::{DataWire, WireKey};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::node_key::NodeKey;
use crate::gui::pane::graph_ui::scene::canvas_geometry::port_layer::PortLayer;
use crate::gui::pane::graph_ui::scene::wire::WireForm;
use crate::gui::pane::graph_ui::wid;
use crate::gui::port_ref::{PortKind, PortRef};

pub(crate) mod port_layer;

/// The canvas's response-derived geometry: a per-frame snapshot of every port-ish glyph plus the
/// cross-frame node-size cache, all filled by one [`Self::rebuild`] pass polling
/// [`Ui::response_for`] on deterministic widget ids. Rebuilt in
/// [`crate::gui::pane::graph_ui::GraphUi::input`] and reused by
/// [`crate::gui::pane::graph_ui::GraphUi::record`]. Each glyph snapshot keeps the few fields read
/// of it, not the whole `Response`; a glyph that did not record answers every question with no.
///
/// Where a glyph sits is not stored: a center is its node's position in the view the caller reads
/// plus the glyph's measured offset ([`PortLayer::center`]), so nothing has to move with a node the
/// frame's drain moved.
///
/// **The one place a node body's rect is polled, and a port glyph's one level down.**
/// [`Self::rebuild`] reads each response once, so every caller agrees on where a node is: world
/// coords for gestures sharing the canvas's space (cull, breaker, rubber band, view fitting),
/// screen coords for those testing a raw pointer position. Nobody else calls
/// `response_for(wid::body(..))`.
#[derive(Default, Debug)]
pub(crate) struct CanvasGeometry {
    pub(crate) ports: PortLayer<PortRef>,
    /// Event glyphs (the white triangles under a node's outputs), keyed by [`EventPort`]; the drag
    /// source for event wires.
    pub(crate) events: PortLayer<EventPort>,
    /// Trigger glyphs, keyed by [`TriggerPort`]: a node's own, the arrow on the header of a sink
    /// and of an instance with a trigger, and the `Outputs` node's rows. The drop target for
    /// event wires.
    pub(crate) triggers: PortLayer<TriggerPort>,
    /// Ghost ports' hollow dots, where a ghost wire ends. A layer of its own, so no wire drag
    /// starts on one or snaps to one.
    pub(crate) ghost_ports: PortLayer<PortRef>,
    /// Ghost events' glyphs; [`Self::ghost_ports`] for a ghost subscription's emitter end.
    pub(crate) ghost_events: PortLayer<EventPort>,
    /// Ghost triggers, a node's own on its header and an `Outputs` node's rows;
    /// [`Self::ghost_ports`] for a ghost subscription's subscriber end.
    pub(crate) ghost_triggers: PortLayer<TriggerPort>,
    /// Last measured body size per node, from the pre-transform, unclipped `layout_rect`, kept
    /// across frames like `PortLayer::offsets`: a culled node records no response, yet view-fitting
    /// and the rubber band must see off-screen nodes. A stale entry is off only across a content
    /// edit applied while hidden, and self-heals on next record. Read through
    /// [`Self::node_world_rect`].
    ///
    /// Only the size is cached, never the position: `NodeCtx::pos` is mirrored pre-record and a
    /// cached corner would be a frame behind.
    node_sizes: HashMap<NodeId, Size>,
    /// Post-transform, clipped body rect per node, refilled every frame like `PortLayer::live`, for
    /// tests against a raw pointer position. Read through [`Self::node_screen_rect`] and
    /// [`Self::over_any_node`].
    ///
    /// Not a substitute for `node_sizes`: it is scaled by zoom, cut at the canvas edge, and absent
    /// exactly for the culled nodes that most need a size.
    node_screen: HashMap<NodeId, Rect>,
    has_unmeasured: bool,
}

impl CanvasGeometry {
    pub(crate) const fn has_unmeasured(&self) -> bool {
        self.has_unmeasured
    }

    /// The world-space (inner-canvas pre-transform) body rect of the node placed at `pos`: that and
    /// the cached size, so a node the document moved under a live gesture culls and hits where it is
    /// today. `None` until the node's first record. By id and place, not a resolved node: the cull
    /// asks for every node and drops most.
    pub(crate) fn node_world_rect(&self, node_id: NodeId, pos: Vec2) -> Option<Rect> {
        let size = *self.node_sizes.get(&node_id)?;
        Some(Rect { min: pos, size })
    }

    /// The node's post-transform, clipped body rect, the frame a raw `Ui::pointer_pos` lives in,
    /// for the release-time drop tests. `None` for a node that didn't record last frame (never
    /// shown, or culled off-screen), which reads as "not here".
    pub(crate) fn node_screen_rect(&self, node_id: NodeId) -> Option<Rect> {
        self.node_screen.get(&node_id).copied()
    }

    /// Whether `pointer` (screen coords) is over any node body: the "released into empty space"
    /// half of a wire drop.
    pub(crate) fn over_any_node(&self, pointer: Vec2) -> bool {
        self.node_screen.values().any(|r| r.contains(pointer))
    }

    /// Drops every cross-frame entry whose node `keep` rejects.
    ///
    /// `offsets` and `node_sizes` deliberately outlive the scene, as a graph whose tab is merely
    /// closed must still resolve its port centers the frame it comes back; deletion is the reason
    /// to evict, since a `NodeId` is never reused. Run beside the preview store's reconcile when
    /// the node set changed.
    pub(crate) fn retain_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.ports.retain_nodes(&keep);
        self.events.retain_nodes(&keep);
        self.triggers.retain_nodes(&keep);
        self.ghost_ports.retain_nodes(&keep);
        self.ghost_events.retain_nodes(&keep);
        self.ghost_triggers.retain_nodes(&keep);
        self.node_sizes.retain(|id, _| keep(*id));
    }

    /// One walk over every node and port; the body poll is at once the node's cached size and its
    /// screen rect. Clears and refills the per-frame snapshots whole.
    pub(crate) fn rebuild(&mut self, ui: &Ui, graph_ctx: GraphCtx<'_>) {
        self.ports.begin_frame();
        self.events.begin_frame();
        self.triggers.begin_frame();
        self.ghost_ports.begin_frame();
        self.ghost_events.begin_frame();
        self.ghost_triggers.begin_frame();
        self.node_screen.clear();
        self.has_unmeasured = false;
        for n in graph_ctx.nodes() {
            let body = ui.response_for(wid::body(graph_ctx.graph(), n.node_id));
            if let Some(r) = body.layout_rect {
                self.node_sizes.insert(n.node_id, r.size);
            }
            if let Some(r) = body.rect {
                self.node_screen.insert(n.node_id, r);
            }
            self.has_unmeasured |= !self.node_sizes.contains_key(&n.node_id);
            // A node that didn't record has no glyph that did either: nothing to measure, and
            // nothing of it interacts. A culled node costs one lookup, not one per glyph.
            let Some(node_min) = body.layout_rect.map(|r| r.min) else {
                continue;
            };
            for kind in [PortKind::Input, PortKind::Output] {
                for port in n.ports(kind) {
                    let r = ui.response_for(wid::port_circle(graph_ctx.graph(), port));
                    self.ports.record(port, r, node_min);
                }
            }
            for ev in n.event_ports() {
                let r = ui.response_for(wid::event_glyph(graph_ctx.graph(), ev));
                self.events.record(ev, r, node_min);
            }
            for ghost in n.ghost_trigger_ports() {
                let r = ui.response_for(wid::ghost_trigger_glyph(graph_ctx.graph(), ghost));
                self.ghost_triggers.record(ghost, r, node_min);
            }
            for trigger in n.trigger_ports() {
                let r = ui.response_for(wid::trigger_glyph(graph_ctx.graph(), trigger));
                self.triggers.record(trigger, r, node_min);
            }
            for ghost in n.ghost_inputs().chain(n.ghost_outputs()) {
                let r = ui.response_for(wid::ghost_port(graph_ctx.graph(), ghost.port));
                self.ghost_ports.record(ghost.port, r, node_min);
            }
            for ghost in n.ghost_events() {
                let r = ui.response_for(wid::ghost_event(graph_ctx.graph(), ghost.event));
                self.ghost_events.record(ghost.event, r, node_min);
            }
        }
    }

    /// Where a wire of `form` ends on the data port `port`: its circle's center, or its ghost dot's
    /// for a port its node does not declare.
    pub(crate) fn port_center(
        &self,
        graph_ctx: GraphCtx<'_>,
        port: PortRef,
        form: WireForm,
    ) -> Option<Vec2> {
        let layers = [&self.ports, &self.ghost_ports];
        end_center(layers, graph_ctx, port, form, |node| match port.kind {
            PortKind::Input => node.input(port.port).is_some(),
            PortKind::Output => node.output(port.port).is_some(),
        })
    }

    /// [`Self::port_center`] for an event wire's emitter end.
    pub(crate) fn event_center(
        &self,
        graph_ctx: GraphCtx<'_>,
        event: EventPort,
        form: WireForm,
    ) -> Option<Vec2> {
        let layers = [&self.events, &self.ghost_events];
        end_center(layers, graph_ctx, event, form, |node| {
            node.event(event.event).is_some()
        })
    }

    /// [`Self::port_center`] for an event wire's trigger end.
    pub(crate) fn trigger_center(
        &self,
        graph_ctx: GraphCtx<'_>,
        trigger: TriggerPort,
        form: WireForm,
    ) -> Option<Vec2> {
        let layers = [&self.triggers, &self.ghost_triggers];
        end_center(layers, graph_ctx, trigger, form, |node| {
            node.has_trigger(trigger.trigger)
        })
    }

    /// Whether the glyph at either end of `wire` is hovered. A port shows in one layer a frame, the
    /// live or the ghost one, so both are asked.
    pub(crate) fn wire_end_hovered(&self, wire: WireKey) -> bool {
        match wire {
            WireKey::Data(DataWire { output, input }) => {
                [PortRef::from(output), PortRef::from(input)]
                    .into_iter()
                    .any(|port| self.ports.is_hovered(port) || self.ghost_ports.is_hovered(port))
            }
            WireKey::Event(Subscription { event, trigger }) => {
                self.events.is_hovered(event)
                    || self.ghost_events.is_hovered(event)
                    || self.triggers.is_hovered(trigger)
                    || self.ghost_triggers.is_hovered(trigger)
            }
        }
    }
}

/// The center of `key` in the layer its wire ends in, of `[live, ghost]`. A committed wire joins
/// two declared ports, so its ends are live. A ghost's end is live where its node still `declares`
/// the port, which is asked: an offset outlives its port's declaration, so finding one in the live
/// layer says nothing.
fn end_center<K: NodeKey>(
    [live, ghost]: [&PortLayer<K>; 2],
    graph_ctx: GraphCtx<'_>,
    key: K,
    form: WireForm,
    declares: impl FnOnce(NodeCtx<'_>) -> bool,
) -> Option<Vec2> {
    let is_live = match form {
        WireForm::Live => true,
        WireForm::Ghost => graph_ctx.node(key.node()).is_some_and(declares),
    };
    let layer = if is_live { live } else { ghost };
    layer.center(graph_ctx.view(), key)
}

#[cfg(test)]
pub(crate) mod test_internals {
    use super::*;

    impl CanvasGeometry {
        pub(crate) fn seed_node_size(&mut self, id: NodeId, size: Size) {
            self.node_sizes.insert(id, size);
        }

        pub(crate) fn caches_node(&self, id: NodeId) -> bool {
            self.node_sizes.contains_key(&id)
        }
    }
}

#[cfg(test)]
mod tests;
