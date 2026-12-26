use palantir::Ui;
use scenarium::{EventPort, NodeId, Subscription, TriggerPort};

use crate::core::edit::graph_intent::GraphIntent;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::graph_ctx::node_ctx::NodeCtx;
use crate::gui::pane::graph_ui::canvas;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::draw::wire::WirePaint;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::glyph_drag::{GlyphDrag, GlyphStep};
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::scene::wire::Wire;

/// Owns the in-flight event wire, from an event or from a trigger. One wire at a time, so a single
/// `Option` suffices. Committed wires are painted by
/// [`WirePass::draw_event_wires`](crate::gui::pane::graph_ui::draw::wire::WirePass::draw_event_wires).
///
/// A sibling of [`crate::gui::pane::graph_ui::gesture::wire_ui::WireUi`] rather than a mode of
/// it: an event wire carries no data type, runs no cycle or const checks, and joins an event
/// glyph to a trigger glyph. What the two share is [`GlyphDrag`]'s. The drag starts from either
/// end. Held-drag only.
#[derive(Default, Debug)]
pub(crate) struct SubscriptionUi {
    state: Option<InFlight>,
}

/// The in-flight event wire, by the glyph it started from, which flips the drag's glyph domains.
/// Each commits the same `SetSubscription { to: true }`.
#[derive(Clone, Copy, Debug)]
enum InFlight {
    Event(GlyphDrag<EventPort, TriggerPort>),
    Trigger(GlyphDrag<TriggerPort, EventPort>),
}

impl InFlight {
    fn node(self) -> NodeId {
        match self {
            Self::Event(drag) => drag.node(),
            Self::Trigger(drag) => drag.node(),
        }
    }

    const fn subscription(self) -> Option<Subscription> {
        match self {
            Self::Event(GlyphDrag {
                from,
                snap: Some(trigger),
            }) => Some(Subscription {
                event: from,
                trigger,
            }),
            Self::Trigger(GlyphDrag {
                from,
                snap: Some(event),
            }) => Some(Subscription {
                event,
                trigger: from,
            }),
            Self::Event(_) | Self::Trigger(_) => None,
        }
    }
}

impl SubscriptionUi {
    pub(crate) const fn reset(&mut self) {
        self.state = None;
    }

    /// Whether an event wire is being dragged: the Esc policy and the wire-fade tier read it.
    pub(crate) const fn in_flight(&self) -> bool {
        self.state.as_ref().is_some()
    }

    /// The node whose glyph holds the drag.
    pub(crate) fn held_node(&self) -> Option<NodeId> {
        self.state.map(InFlight::node)
    }

    /// Starts an event wire off the event or the trigger glyph a drag started on this frame.
    /// Distinct widget-id spaces and one press mean at most one of the two did.
    pub(crate) fn latch(&mut self, geometry: &CanvasGeometry) {
        self.state = GlyphDrag::latch(&geometry.events, |_| true)
            .map(InFlight::Event)
            .or_else(|| GlyphDrag::latch(&geometry.triggers, |_| true).map(InFlight::Trigger));
    }

    /// Drops the event wire when its node no longer declares the glyph it starts from.
    pub(crate) fn settle(&mut self, graph_ctx: GraphCtx<'_>) {
        self.state = self.state.take().filter(|state| {
            graph_ctx
                .node(state.node())
                .is_some_and(|node| match state {
                    InFlight::Event(drag) => node.event(drag.from.event).is_some(),
                    InFlight::Trigger(drag) => node.has_trigger(drag.from.trigger),
                })
        });
    }

    /// Drives the in-flight event wire: tracks the snapped opposite end, and commits
    /// `SetSubscription { to: true }` on release over a valid target. The context's Esc drops the
    /// wire.
    pub(crate) fn input(&mut self, ui: &mut Ui, stage: &mut Stage<'_, CanvasCtx<'_>>) {
        let ctx = stage.ctx;
        let geometry = ctx.geometry();
        let Some(mut state) = self.state.take().filter(|_| !ctx.cancelled()) else {
            return;
        };
        let step = match &mut state {
            InFlight::Event(drag) => {
                drag.snap = scan_trigger_target(ui, ctx, drag.from);
                drag.step(&geometry.events)
            }
            InFlight::Trigger(drag) => {
                drag.snap = scan_event_target(ui, ctx, drag.from.node_id);
                drag.step(&geometry.triggers)
            }
        };
        match step {
            GlyphStep::Held => {
                self.state = Some(state);
                return;
            }
            GlyphStep::Dropped => return,
            GlyphStep::Released => {}
        }
        // Released over a valid target: either direction resolves to one subscription and commits
        // the same idempotent intent.
        if let Some(subscription) = state.subscription() {
            stage.out.push_graph(
                ctx.graph_ctx().graph(),
                GraphIntent::SetSubscription {
                    subscription,
                    to: true,
                },
            );
        }
    }

    /// Forces the hover flag on the glyph the wire is snapped to, so it paints as the drop target:
    /// palantir suppresses `response.hovered` on every widget but the drag-capture owner while a
    /// drag is live.
    pub(crate) fn bake_snap_hover(&self, geometry: &mut CanvasGeometry) {
        match self.state {
            Some(InFlight::Event(GlyphDrag {
                snap: Some(trigger),
                ..
            })) => geometry.triggers.set_hovered(trigger),
            Some(InFlight::Trigger(GlyphDrag {
                snap: Some(event), ..
            })) => geometry.events.set_hovered(event),
            Some(InFlight::Event(_) | InFlight::Trigger(_)) | None => {}
        }
    }

    /// Paints the in-flight drag preview: a cubic from the event side (`p0`) to the trigger side
    /// (`p3`), so it keeps a committed wire's shape in either direction. The started-from end is
    /// fixed to its glyph; the free end follows the snapped glyph, else the pointer.
    pub(crate) fn record(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        let (graph_ctx, geometry) = (ctx.graph_ctx(), ctx.geometry());
        let Some(state) = self.state.as_ref().copied() else {
            return;
        };
        let pointer = canvas::world_pointer(ui, graph_ctx.graph(), graph_ctx.camera());
        let view = graph_ctx.view();
        let ends = match state {
            InFlight::Event(drag) => geometry.events.center(view, drag.from).zip(drag.free_end(
                pointer,
                &geometry.triggers,
                view,
            )),
            InFlight::Trigger(drag) => drag
                .free_end(pointer, &geometry.events, view)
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

/// The trigger under the pointer that's a valid drop for `event`: on a node other than the
/// event's own, which a node cannot subscribe to.
fn scan_trigger_target(ui: &mut Ui, ctx: CanvasCtx<'_>, event: EventPort) -> Option<TriggerPort> {
    let pointer = ui.pointer_pos()?;
    let candidates = ctx
        .graph_ctx()
        .nodes()
        .filter(|n| n.node_id != event.node_id)
        .flat_map(NodeCtx::trigger_ports);
    ctx.geometry()
        .triggers
        .first_containing(pointer, candidates)
}

/// The event glyph under the pointer that's a valid drop for a wire dragged from a trigger on
/// `subscriber`: any node's event other than that node's own. Mirror of [`scan_trigger_target`].
fn scan_event_target(ui: &mut Ui, ctx: CanvasCtx<'_>, subscriber: NodeId) -> Option<EventPort> {
    let pointer = ui.pointer_pos()?;
    let candidates = ctx
        .graph_ctx()
        .nodes()
        .filter(|n| n.node_id != subscriber)
        .flat_map(NodeCtx::event_ports);
    ctx.geometry().events.first_containing(pointer, candidates)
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
    use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
    use crate::gui::pane::graph_ui::gesture::subscription_ui::{InFlight, SubscriptionUi};
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;

    /// A pass past the frame's input drops an event wire whose start its node declares no more: the
    /// plain func, a sink, has event 1 and its own trigger, and no event or trigger row 9.
    #[test]
    fn a_settle_drops_an_event_wire_off_an_undeclared_glyph() {
        let mut fixture = DocumentFixture::default();
        let node = fixture.node_at(glam::Vec2::ZERO);
        let ctx = GraphCtxFixture::over(fixture);
        let held = |state| {
            let mut ui = SubscriptionUi { state: Some(state) };
            ui.settle(ctx.graph_ctx());
            ui.in_flight()
        };
        let event = |id| InFlight::Event(GlyphDrag::new(EventPort::new(node, PortId::new(id))));
        assert!(held(event(1)));
        assert!(!held(event(9)));
        let trigger = |port| InFlight::Trigger(GlyphDrag::new(port));
        assert!(held(trigger(TriggerPort::from(node))));
        assert!(!held(trigger(TriggerPort::new(node, PortId::new(9)))));
    }

    /// An instance whose interface declares a trigger shows it on its header, as a sink does; an
    /// event wire pulled from a node's event lands on the trigger and commits the subscription,
    /// and one pulled back from the trigger to the event commits the same edge.
    #[test]
    fn an_event_wire_lands_on_an_instances_trigger() {
        let mut fixture = DocumentFixture::probes(0);
        let emitter = fixture.node_at(glam::Vec2::new(40.0, 40.0));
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

        // The interface loses the trigger the wire is held from: the wire drops.
        h.advance_past_double_click();
        h.ui.press(trigger, PointerButton::Left);
        h.frame();
        h.ui.drag_to(event_at);
        h.frame();
        assert!(h.graph_ui.gestures.subscription_ui.in_flight());
        h.redefine(id, Interface::default());
        let dropped = h.frame();
        assert!(dropped.is_empty(), "{dropped:?}");
        assert!(!h.graph_ui.gestures.subscription_ui.in_flight());
    }
}
