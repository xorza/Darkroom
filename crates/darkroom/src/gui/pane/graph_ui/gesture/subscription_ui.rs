//! [`SubscriptionUi`]: the event wire a drag off an event or a trigger pulls.

use palantir::Drag;
use scenarium::{EventPort, Subscription, TriggerPort};

use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::draw::wire::WirePaint;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::wire::Wire;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::Ui;

/// An event wire in flight, by the glyph it started from, which flips the drag's glyph domains.
/// Committed wires are painted by
/// [`WirePass::draw_event_wires`](crate::gui::pane::graph_ui::draw::wire::WirePass::draw_event_wires).
///
/// A sibling of [`crate::gui::pane::graph_ui::gesture::wire_ui::WireUi`] rather than a mode of
/// it: an event wire carries no data type, runs no cycle or const checks, and joins an event
/// glyph to a trigger glyph. What the two share is [`GlyphDrag`]'s.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SubscriptionUi {
    Event(GlyphDrag<EventPort, TriggerPort>),
    Trigger(GlyphDrag<TriggerPort, EventPort>),
}

impl SubscriptionUi {
    /// Whether the node still declares the glyph the wire starts from.
    pub(crate) fn stands(self, graph_ctx: GraphCtx<'_>) -> bool {
        match self {
            Self::Event(GlyphDrag { from, .. }) => graph_ctx
                .node(from.node_id)
                .is_some_and(|node| node.event(from.event).is_some()),
            Self::Trigger(GlyphDrag { from, .. }) => graph_ctx
                .node(from.node_id)
                .is_some_and(|node| node.has_trigger(from.trigger)),
        }
    }

    /// Moves the free end to the pointer, onto a glyph of the other kind under it but the node's
    /// own, which it cannot subscribe to.
    pub(crate) fn step(&mut self, drag: &Drag, ctx: CanvasCtx<'_>) {
        let (graph, at) = (ctx.graph_ctx().graph(), ctx.world(drag.at));
        let under = ctx.node_under(drag.over);
        match self {
            Self::Event(held) => {
                held.at = at;
                held.snap = under
                    .filter(|node| node.node_id != held.from.node_id)
                    .and_then(|node| {
                        node.trigger_ports()
                            .find(|&trigger| drag.over == Some(wid::trigger_glyph(graph, trigger)))
                    });
            }
            Self::Trigger(held) => {
                held.at = at;
                held.snap = under
                    .filter(|node| node.node_id != held.from.node_id)
                    .and_then(|node| {
                        node.event_ports()
                            .find(|&event| drag.over == Some(wid::event_glyph(graph, event)))
                    });
            }
        }
    }

    /// What a release makes: either direction gives one subscription and the same idempotent
    /// intent.
    pub(crate) fn release(self) -> Option<GraphIntent> {
        let (event, trigger) = match self {
            Self::Event(GlyphDrag { from, snap, .. }) => (from, snap?),
            Self::Trigger(GlyphDrag { from, snap, .. }) => (snap?, from),
        };
        Some(GraphIntent::SetSubscription {
            subscription: Subscription { event, trigger },
            to: true,
        })
    }

    /// Shows the glyph the wire is snapped to as hovered: palantir gives a hover to no widget but
    /// the one that holds the drag.
    pub(crate) const fn mark_snap(self, geometry: &mut CanvasGeometry) {
        match self {
            Self::Event(GlyphDrag {
                snap: Some(trigger),
                ..
            }) => geometry.triggers.snap(trigger),
            Self::Trigger(GlyphDrag {
                snap: Some(event), ..
            }) => geometry.events.snap(event),
            Self::Event(_) | Self::Trigger(_) => {}
        }
    }

    /// Paints the in-flight drag preview: a cubic from the event side (`p0`) to the trigger side
    /// (`p3`), so it keeps a committed wire's shape in either direction. The started-from end is
    /// fixed to its glyph; the free end follows the snapped glyph, else the pointer.
    pub(crate) fn record(self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (graph_ctx, geometry) = (ctx.graph_ctx(), ctx.geometry());
        let view = graph_ctx.view();
        let ends = match self {
            Self::Event(drag) => geometry
                .events
                .center(view, drag.from)
                .zip(drag.free_end(&geometry.triggers, view)),
            Self::Trigger(drag) => drag
                .free_end(&geometry.events, view)
                .zip(geometry.triggers.center(view, drag.from)),
        };
        let Some((p0, p3)) = ends else {
            return;
        };
        let theme = graph_ctx.theme();
        let width = theme.canvas.wire_at(ctx.zoom());
        WirePaint::from(theme.port.event).stroke(ui, &Wire::new(p0, p3), width, None);
    }
}

#[cfg(test)]
mod tests {
    use palantir::PointerButton;
    use scenarium::{
        Compound, CompoundId, EventDecl, EventPort, EventPorts, GraphId, Interface, PortId,
        Subscription, TriggerPort,
    };

    use crate::core::document::internals::{DocumentFixture, insert_compound};
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::gui::graph_ctx::test_internals::GraphCtxFixture;
    use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
    use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
    use crate::gui::pane::graph_ui::gesture::subscription_ui::SubscriptionUi;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;

    /// An event wire stands while its node declares the glyph it starts from: the plain func, a sink,
    /// has event 1 and its own trigger, and no event or trigger row 9.
    #[test]
    fn an_event_wire_stands_on_a_declared_glyph_alone() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.node_at(glam::Vec2::ZERO);
        let ctx = GraphCtxFixture::over(fixture);
        let at = glam::Vec2::ZERO;
        let event = |id| {
            let from = EventPort::new(node, PortId::new(id));
            SubscriptionUi::Event(GlyphDrag::new(from, at)).stands(ctx.graph_ctx())
        };
        assert!(event(1));
        assert!(!event(9));
        let trigger =
            |from| SubscriptionUi::Trigger(GlyphDrag::new(from, at)).stands(ctx.graph_ctx());
        assert!(trigger(TriggerPort::from(node)));
        assert!(!trigger(TriggerPort::new(node, PortId::new(9))));
    }

    /// An instance whose interface declares a trigger shows it on its header, as a sink does; an
    /// event wire pulled from a node's event lands on the trigger and commits the subscription,
    /// and one pulled back from the trigger to the event commits the same edge.
    #[test]
    fn an_event_wire_lands_on_an_instances_trigger() {
        let mut fixture = DocumentFixture::probes(0);
        let emitter = fixture.node_at(glam::Vec2::new(40.0, 40.0));
        let cover = fixture.node_at(glam::Vec2::new(40.0, 500.0));
        let id = CompoundId::from_u128(1);
        let interface = Interface::default()
            .with_event_ports(EventPorts {
                events: vec![],
                trigger: Some(EventDecl::new("go")),
            })
            .unwrap();
        insert_compound(&mut fixture.document, id, Compound::new("relay", interface));
        let instance = fixture.add_instance(id);
        let mut h = CanvasHarness::new(fixture);
        h.prime(2);
        let event = EventPort::new(emitter, PortId::new(1));
        let trigger = wid::trigger_glyph(GraphId::Main, TriggerPort::from(instance));
        let expected = Subscription::new(event, instance);
        let committed = |intents: &[GraphIntent]| {
            matches!(
                intents,
                [GraphIntent::SetSubscription { subscription, to: true }] if *subscription == expected
            )
        };
        let trigger_at = h.ui.rect(trigger).expect("the trigger shows").center();
        h.ui.press(wid::event_glyph(GraphId::Main, event), PointerButton::Left);
        h.frame();
        h.ui.drag_to(trigger_at);
        h.frame();
        h.ui.release(PointerButton::Left);
        let released = h.frame();
        assert!(committed(&released), "{released:?}");

        h.advance_past_double_click();
        let event_at =
            h.ui.rect(wid::event_glyph(GraphId::Main, event))
                .expect("the event shows")
                .center();
        h.ui.press(trigger, PointerButton::Left);
        h.frame();
        h.ui.drag_to(event_at);
        h.frame();
        h.ui.release(PointerButton::Left);
        let released = h.frame();
        assert!(committed(&released), "{released:?}");

        // Under another node, the event takes no wire.
        let at = h.document().main_view.node_placements[&emitter].pos;
        let cover = h.document_mut().main_view.node_placements.get_mut(&cover);
        cover.unwrap().pos = at + glam::Vec2::new(30.0, 0.0);
        h.prime(3);
        h.advance_past_double_click();
        h.ui.press(trigger, PointerButton::Left);
        h.frame();
        h.ui.drag_to(event_at);
        h.frame();
        h.ui.release(PointerButton::Left);
        let released = h.frame();
        assert!(released.is_empty(), "{released:?}");

        // The interface loses the trigger the wire is held from: the wire drops.
        h.advance_past_double_click();
        h.ui.press(trigger, PointerButton::Left);
        h.frame();
        h.ui.drag_to(event_at);
        h.frame();
        assert!(matches!(
            h.graph_ui.gestures.held(),
            Some(HeldGesture::Event(_))
        ));
        h.redefine(id, Interface::default());
        let dropped = h.frame();
        assert!(dropped.is_empty(), "{dropped:?}");
        assert!(!matches!(
            h.graph_ui.gestures.held(),
            Some(HeldGesture::Event(_))
        ));
    }
}
