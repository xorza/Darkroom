//! [`Gestures`]: what a pointer holds on a graph pane, and the menus over it.

use std::collections::BTreeSet;

use palantir::{Click, Drag, DragPhase, Modifiers, PointerButton};
use scenarium::Node;

use crate::core::document::item_id::ItemId;
use crate::core::document::viewport::Viewport;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::graph_intent::click_mode::ClickMode;
use crate::gui::frame::canvas_action::ClickTarget;
use crate::gui::frame::grip::Grip;
use crate::gui::frame::requests::Requests;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasGesture;
use crate::gui::pane::graph_ui::gesture::aim::Aim;
use crate::gui::pane::graph_ui::gesture::breaker_ui;
use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
use crate::gui::pane::graph_ui::gesture::group_drag::{self, GroupDrag};
use crate::gui::pane::graph_ui::gesture::new_node_ui::{NewNodeUi, Purpose};
use crate::gui::pane::graph_ui::gesture::node_menu_ui::NodeMenuUi;
use crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::CameraGesture;
use crate::gui::pane::graph_ui::gesture::preview_drag;
use crate::gui::pane::graph_ui::gesture::selection_ui::SelectionUi;
use crate::gui::pane::graph_ui::gesture::subscription_ui::SubscriptionUi;
use crate::gui::pane::graph_ui::gesture::tie_ui;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_menu_ui::TieMenuUi;
use crate::gui::pane::graph_ui::gesture::tie_ui::tie_widget::KnobDrag;
use crate::gui::pane::graph_ui::gesture::wire_ui::WireUi;
use crate::gui::pane::graph_ui::probe::scribble::Scribble;
use crate::gui::pane::graph_ui::probe::tie_line::TieLine;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::port_ref::{PortKind, PortRef};
use crate::gui::stage::Stage;

/// The one drag that holds the pointer, the camera's beside it, and the canvas's menus.
#[derive(Debug, Default)]
pub(crate) struct Gestures {
    held: Option<Held>,
    pub(crate) camera: CameraGesture,
    pub(crate) new_node_ui: NewNodeUi,
    pub(crate) node_menu: NodeMenuUi,
    pub(crate) tie_menu: TieMenuUi,
}

/// A drag in flight, by what it holds. A step of another grip, or of one that Esc ended, finds
/// nothing here and does nothing.
#[derive(Debug)]
struct Held {
    grip: Grip,
    /// Its last step, taken again where the canvas moves under a still pointer.
    last: Drag,
    /// The camera that step was read through.
    camera: Viewport,
    gesture: HeldGesture,
}

/// What a held drag does.
#[derive(Debug)]
pub(crate) enum HeldGesture {
    Group(GroupDrag),
    Wire(WireUi),
    Event(SubscriptionUi),
    Band(SelectionUi),
    Cut(Scribble),
    Tie(TieLine),
    Knob(KnobDrag),
}

/// Whether a gesture of another pane holds the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointerClaim {
    Free,
    Held,
}

impl Gestures {
    /// Drops every gesture and closes every menu.
    pub(crate) fn reset(&mut self) {
        self.held = None;
        self.camera.reset();
        self.new_node_ui.reset();
        self.node_menu.reset();
        self.tie_menu.reset();
    }

    /// Whether a gesture, a menu or the palette is in flight, which Esc cancels before it would
    /// deselect.
    pub(crate) const fn in_flight(&self) -> bool {
        self.held.is_some()
            || self.camera.in_flight()
            || self.new_node_ui.in_flight()
            || self.node_menu.in_flight()
            || self.tie_menu.in_flight()
    }

    /// Whether a gesture holds a pressed button. A second one starts none beside it, but for the
    /// camera's, which moves the canvas under any.
    pub(crate) const fn holds_pointer(&self) -> bool {
        self.held.is_some()
    }

    /// Whether a press or a click may act: a second button starts nothing beside a gesture that
    /// holds the pointer, in this pane or another, as Pointer Events fire no second `pointerdown`
    /// for a chorded button ([Pointer Events 3](https://www.w3.org/TR/pointerevents3/)).
    pub(crate) const fn may_act(&self, others: PointerClaim) -> bool {
        matches!(others, PointerClaim::Free) && !self.holds_pointer()
    }

    pub(crate) fn held(&self) -> Option<&HeldGesture> {
        self.held.as_ref().map(|held| &held.gesture)
    }

    /// The item whose widget holds the pointer. The canvas records it wherever the camera goes:
    /// palantir ends the press of a widget that left the tree.
    pub(crate) fn held_item(&self) -> Option<ItemId> {
        self.held.as_ref()?.grip.item()
    }

    /// Takes a step of the drag of `grip`.
    pub(crate) fn drag(
        &mut self,
        grip: Grip,
        drag: Drag,
        others: PointerClaim,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
    ) {
        let ctx = stage.ctx;
        if CameraGesture::takes(grip) {
            self.camera.drag(grip, &drag, ctx, stage.out);
            return;
        }
        if drag.phase == DragPhase::Started && self.may_act(others) {
            let gesture = HeldGesture::start(grip, &drag, ctx, stage.out);
            self.held = gesture.map(|gesture| Held {
                grip,
                last: drag,
                camera: ctx.graph_ctx().camera(),
                gesture,
            });
        }
        let Some(held) = self
            .held
            .as_mut()
            .filter(|held| held.grip == grip && held.gesture.stands(ctx.graph_ctx()))
        else {
            return;
        };
        match drag.phase {
            DragPhase::Started | DragPhase::Moved => held.step(drag, ctx, stage.out),
            DragPhase::Stopped => {
                let dropped = held.gesture.release(&drag, ctx, stage.out);
                self.held = None;
                if let Some(port) = dropped {
                    let aim = Aim::of(ctx, Some(drag.at));
                    let purpose = Purpose::Wire(port);
                    self.new_node_ui
                        .open(purpose, aim, &mut stage.with(ctx.graph_ctx()));
                }
            }
            // Nobody finished it.
            DragPhase::Cut => self.held = None,
        }
    }

    /// Takes a click, which [`Self::may_act`] let through.
    pub(crate) fn click(
        &mut self,
        on: ClickTarget,
        button: PointerButton,
        click: Click,
        stage: &mut Stage<'_, CanvasCtx<'_>>,
    ) {
        let ctx = stage.ctx;
        let graph_ctx = ctx.graph_ctx();
        let graph = graph_ctx.graph();
        let item = match on {
            ClickTarget::Canvas => {
                match CanvasGesture::of_click(button, click.count) {
                    Some(CanvasGesture::NewNode) => {
                        let aim = Aim::of(ctx, Some(click.at));
                        self.new_node_ui
                            .open(Purpose::Add, aim, &mut stage.with(graph_ctx));
                    }
                    Some(CanvasGesture::Deselect) if !graph_ctx.selected().is_empty() => {
                        stage.out.push_graph(graph, GraphIntent::clear_selection());
                    }
                    _ => {}
                }
                return;
            }
            ClickTarget::Item(item) => item,
        };
        if !graph_ctx.view().holds(item) {
            return;
        }
        if button == PointerButton::Right {
            let selected = match item {
                ItemId::Node(node) => self.node_menu.open_on(click.at, graph_ctx, node),
                ItemId::Tie(tie) => self.tie_menu.open_on(click.at, graph_ctx, tie),
            };
            stage.out.extend_graph(graph, selected);
            return;
        }
        // A double click on an instance enters its compound; its first click selected it.
        if click.count == 2
            && let ItemId::Node(node) = item
            && let Some(compound) = graph_ctx.body().find(node).and_then(Node::compound)
        {
            stage
                .out
                .push_enter(compound, graph_ctx.through().map(|path| path.child(node)));
            return;
        }
        let mode = ClickMode::with_shift(click.mods.contains(Modifiers::SHIFT));
        stage
            .out
            .extend_graph(graph, GraphIntent::click(mode, graph_ctx.selected(), item));
    }

    /// Takes back what is held and closes every menu, as Esc does.
    pub(crate) fn cancel(&mut self, graph_ctx: GraphCtx<'_>, out: &mut Requests) {
        self.camera.cancel(graph_ctx, out);
        if let Some(held) = self.held.take() {
            held.gesture.cancel(graph_ctx, out);
        }
        self.reset();
    }

    /// Ends what the actions before the record took the ground of, and has the rest follow the
    /// canvas they moved. `ctx` is `None` where the canvas does not show.
    pub(crate) fn settle(
        &mut self,
        graph_ctx: GraphCtx<'_>,
        ctx: Option<CanvasCtx<'_>>,
        out: &mut Requests,
    ) {
        self.node_menu.settle(graph_ctx);
        self.tie_menu.settle(graph_ctx);
        self.new_node_ui.settle(graph_ctx);
        self.held = self
            .held
            .take()
            .filter(|held| held.gesture.stands(graph_ctx));
        let (Some(held), Some(ctx)) = (&mut self.held, ctx) else {
            return;
        };
        // A band sweeps the items where they are now, whatever moved them.
        let swept = matches!(held.gesture, HeldGesture::Band(_));
        if swept || held.camera != graph_ctx.camera() {
            held.step(held.last, ctx, out);
        }
    }

    /// Shows the glyph a held wire would land on as hovered.
    pub(crate) const fn mark_snap(&self, geometry: &mut CanvasGeometry) {
        match &self.held {
            Some(Held {
                gesture: HeldGesture::Wire(wire),
                ..
            }) => wire.mark_snap(geometry),
            Some(Held {
                gesture: HeldGesture::Event(wire),
                ..
            }) => wire.mark_snap(geometry),
            _ => {}
        }
    }
}

impl Held {
    fn step(&mut self, drag: Drag, ctx: CanvasCtx<'_>, out: &mut Requests) {
        self.last = drag;
        self.camera = ctx.graph_ctx().camera();
        self.gesture.step(&drag, ctx, out);
    }
}

impl HeldGesture {
    /// What the drag of `grip` that just latched does; `None` for one that takes hold of nothing.
    fn start(grip: Grip, drag: &Drag, ctx: CanvasCtx<'_>, out: &mut Requests) -> Option<Self> {
        let graph_ctx = ctx.graph_ctx();
        let graph = graph_ctx.graph();
        // Where the press went down, not where the drag latched past its threshold.
        let pressed_at = ctx.pressed(grip, drag);
        Some(match grip {
            Grip::Item(item) => {
                let start = group_drag::grab(graph_ctx, item)?;
                Self::Group(GroupDrag::start(start, pressed_at, graph, out))
            }
            Grip::Port(port)
                if port.kind == PortKind::Output && preview_drag::is_chord(drag.mods) =>
            {
                let start = preview_drag::start(ctx, port.output_port()?)?;
                Self::Group(GroupDrag::start(start, pressed_at, graph, out))
            }
            Grip::Port(port) => Self::Wire(WireUi::new(port, pressed_at)),
            Grip::Event(event) => {
                Self::Event(SubscriptionUi::Event(GlyphDrag::new(event, pressed_at)))
            }
            Grip::Trigger(trigger) => {
                Self::Event(SubscriptionUi::Trigger(GlyphDrag::new(trigger, pressed_at)))
            }
            Grip::Knob(tie) => Self::Knob(KnobDrag::start(tie, pressed_at, ctx, out)?),
            Grip::Canvas(button) => match CanvasGesture::of_drag(button, drag.mods) {
                CanvasGesture::Select => {
                    let base = if drag.mods.contains(Modifiers::SHIFT) {
                        graph_ctx.selected().clone()
                    } else {
                        BTreeSet::new()
                    };
                    Self::Band(SelectionUi::new(pressed_at, base))
                }
                CanvasGesture::Breaker(_) => Self::Cut(Scribble::new(pressed_at)),
                CanvasGesture::Tie(_) => {
                    Self::Tie(TieLine::new(pressed_at, graph_ctx.camera().zoom))
                }
                CanvasGesture::Pan | CanvasGesture::NewNode | CanvasGesture::Deselect => {
                    unreachable!("the camera takes a pan, and a click is no drag")
                }
            },
            Grip::Zoom => unreachable!("the camera takes the zoom control"),
        })
    }

    /// Whether the graph still holds what the drag started on: an item deleted mid-drag, as by an
    /// undo, takes its drag with it, and a port that is gone its wire.
    fn stands(&self, graph_ctx: GraphCtx<'_>) -> bool {
        match self {
            Self::Group(group) => graph_ctx.view().holds(group.item()),
            Self::Wire(wire) => wire.stands(graph_ctx),
            Self::Event(wire) => wire.stands(graph_ctx),
            Self::Knob(knob) => graph_ctx.view().ties.contains_key(&knob.tie()),
            Self::Band(_) | Self::Cut(_) | Self::Tie(_) => true,
        }
    }

    fn step(&mut self, drag: &Drag, ctx: CanvasCtx<'_>, out: &mut Requests) {
        let graph_ctx = ctx.graph_ctx();
        let (at, zoom) = (ctx.world(drag.at), graph_ctx.camera().zoom);
        match self {
            Self::Group(group) => group.step(at, graph_ctx.graph(), out),
            Self::Wire(wire) => wire.step(drag, ctx),
            Self::Event(wire) => wire.step(drag, ctx),
            Self::Band(band) => band.step(at, ctx),
            Self::Cut(scribble) => scribble.add_point(at, zoom),
            Self::Tie(line) => line.reach(at, zoom),
            Self::Knob(knob) => knob.step(at, drag.mods, graph_ctx, out),
        }
    }

    /// Does what letting go means, at the pointer's place the step before left. Returns the port of
    /// a wire dropped on the bare canvas.
    fn release(&mut self, drag: &Drag, ctx: CanvasCtx<'_>, out: &mut Requests) -> Option<PortRef> {
        let graph_ctx = ctx.graph_ctx();
        let graph = graph_ctx.graph();
        match self {
            // Against the document as it is now, which an action since may have moved.
            Self::Wire(wire) => {
                wire.step(drag, ctx);
                return wire.release(drag.over, ctx, out);
            }
            Self::Event(wire) => {
                wire.step(drag, ctx);
                out.extend_graph(graph, wire.release());
            }
            Self::Band(band) => {
                band.step(ctx.world(drag.at), ctx);
                out.push_graph(graph, band.release());
            }
            Self::Cut(_) => breaker_ui::release(ctx.scene().cut(), graph_ctx, out),
            Self::Tie(_) => tie_ui::release(ctx.scene().tied(), graph_ctx, out),
            Self::Group(_) | Self::Knob(_) => {}
        }
        None
    }

    fn cancel(self, graph_ctx: GraphCtx<'_>, out: &mut Requests) {
        let graph = graph_ctx.graph();
        match self {
            Self::Group(group) => group.cancel(graph, out),
            Self::Knob(knob) => knob.cancel(graph, out),
            Self::Wire(_) | Self::Event(_) | Self::Band(_) | Self::Cut(_) | Self::Tie(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Vec2;
    use palantir::{Modifiers, PointerButton, WidgetId};
    use scenarium::{EventPort, GraphId, InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::tie::TieId;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::preview_func;
    use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;
    use crate::gui::port_ref::PortRef;

    /// A wire from `node` through a selected `tie`, and a preview func to spawn.
    struct Held {
        h: CanvasHarness,
        node: NodeId,
        tie: TieId,
    }

    struct Case {
        what: &'static str,
        modifiers: Modifiers,
        handle: fn(&Held) -> WidgetId,
        in_flight: fn(&CanvasHarness) -> bool,
    }

    fn fixture() -> Held {
        let mut fixture = DocumentFixture::default();
        fixture.library.add(preview_func::func(Arc::default()));
        let node = fixture.node_at(Vec2::new(40.0, 200.0));
        let to = fixture.node_at(Vec2::new(700.0, 200.0));
        let wire = fixture.wire(
            OutputPort::new(node, PortId::new(1)),
            InputPort::new(to, PortId::new(1)),
        );
        let tie = fixture.tie(Vec2::new(470.0, 450.0), [wire]);
        fixture.document.main_view.selected.insert(ItemId::Tie(tie));
        let mut h = CanvasHarness::new(fixture);
        h.prime(3);
        Held { h, node, tie }
    }

    /// A second button starts nothing beside the gesture held: the right button's cut across a
    /// wire, its click on bare canvas, on another node, on a tie and on a port do nothing while the
    /// left holds a node. The cut starts once the node is let go, and so does the port's menu.
    #[test]
    fn one_gesture_holds_the_pointer_at_a_time() {
        let Held { mut h, node, tie } = fixture();
        let menu = |h: &CanvasHarness| h.ui.widgets(Some("Clear binding")).len();
        let from = h.node_center(node);
        let other = *h
            .document()
            .main_view
            .node_placements
            .keys()
            .find(|&&other| other != node)
            .unwrap();
        let port = h.port_center(PortRef::input(other, PortId::new(1)));
        let clicked = [
            h.screen(Vec2::new(300.0, 700.0)),
            h.node_center(other),
            h.ui.rect(wid::tie_tile(GraphId::Main, tie, 0))
                .unwrap()
                .center(),
            port,
        ];
        h.ui.press(from, PointerButton::Left);
        h.frame();
        h.ui.drag_to(from + Vec2::new(0.0, 300.0));
        h.frame();
        assert!(matches!(
            h.graph_ui.gestures.held(),
            Some(HeldGesture::Group(_))
        ));
        for at in clicked {
            h.advance_past_double_click();
            h.ui.press(at, PointerButton::Right);
            h.frame();
            h.ui.release(PointerButton::Right);
            let raised = h.frame();
            assert!(
                raised
                    .iter()
                    .all(|intent| matches!(intent, GraphIntent::MoveSelection { .. })),
                "{at:?}: {raised:?}"
            );
            h.frame();
            let gestures = &h.graph_ui.gestures;
            assert!(!gestures.new_node_ui.in_flight(), "{at:?}");
            assert!(!gestures.node_menu.in_flight(), "{at:?}");
            assert!(!gestures.tie_menu.in_flight(), "{at:?}");
            assert_eq!(menu(&h), 0, "{at:?}");
            assert!(
                matches!(gestures.held(), Some(HeldGesture::Group(_))),
                "{at:?}"
            );
        }
        let stroke = |h: &mut CanvasHarness| {
            let at = h.screen(Vec2::new(300.0, 700.0));
            h.ui.press(at, PointerButton::Right);
            h.frame();
            h.ui.drag_to(at + Vec2::new(40.0, 0.0));
            h.frame();
            matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Cut(_)))
        };
        assert!(!stroke(&mut h));
        assert!(
            matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Group(_))),
            "it goes on"
        );
        h.ui.release(PointerButton::Right);
        h.ui.release(PointerButton::Left);
        h.prime(3);
        assert!(!matches!(
            h.graph_ui.gestures.held(),
            Some(HeldGesture::Group(_))
        ));
        assert!(stroke(&mut h));
        h.ui.release(PointerButton::Right);
        h.prime(3);
        h.advance_past_double_click();
        h.ui.right_click(port);
        h.prime(2);
        assert_eq!(menu(&h), 1, "the port's menu opens again");
    }

    /// A gesture goes on while the camera carries the item that holds it out of view: the item
    /// stays recorded, so its press is not ended under the pointer.
    #[test]
    fn a_gesture_outlives_the_cull_of_the_item_that_holds_it() {
        let cases = [
            Case {
                what: "wire",
                modifiers: Modifiers::NONE,
                handle: |held| {
                    wid::port_circle(GraphId::Main, PortRef::output(held.node, PortId::new(1)))
                },
                in_flight: |h| matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Wire(_))),
            },
            Case {
                what: "event wire",
                modifiers: Modifiers::NONE,
                handle: |held| {
                    wid::event_glyph(GraphId::Main, EventPort::new(held.node, PortId::new(1)))
                },
                in_flight: |h| matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Event(_))),
            },
            Case {
                what: "node",
                modifiers: Modifiers::NONE,
                handle: |held| wid::footer(GraphId::Main, held.node),
                in_flight: |h| matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Group(_))),
            },
            Case {
                what: "preview",
                modifiers: Modifiers::CTRL,
                handle: |held| {
                    wid::port_circle(GraphId::Main, PortRef::output(held.node, PortId::new(1)))
                },
                in_flight: |h| matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Group(_))),
            },
            Case {
                what: "tie",
                modifiers: Modifiers::NONE,
                handle: |held| wid::tie_tile(GraphId::Main, held.tie, 0),
                in_flight: |h| matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Group(_))),
            },
            Case {
                what: "knob",
                modifiers: Modifiers::NONE,
                handle: |held| wid::tie_knob(GraphId::Main, held.tie),
                in_flight: |h| matches!(h.graph_ui.gestures.held(), Some(HeldGesture::Knob(_))),
            },
        ];
        for Case {
            what,
            modifiers,
            handle,
            in_flight,
        } in cases
        {
            let mut held = fixture();
            let handle = handle(&held);
            let h = &mut held.h;
            let from = h.ui.rect(handle).expect("the handle shows").center();
            h.ui.hold_modifiers(modifiers);
            h.ui.press(from, PointerButton::Left);
            h.frame_applied();
            h.ui.drag_to(from + Vec2::new(40.0, 0.0));
            h.frame_applied();
            assert!(in_flight(h), "{what} latches");
            h.document_mut().main_view.viewport.pan = Vec2::new(-5000.0, -5000.0);
            for _ in 0..3 {
                h.frame_applied();
                assert!(in_flight(h), "{what} goes on");
                assert!(!h.graph_ui.gestures.new_node_ui.in_flight(), "{what}");
            }
            h.ui.release(PointerButton::Left);
            h.frame_applied();
            assert!(!in_flight(h), "{what} ends on the release");
            assert_eq!(
                h.graph_ui.gestures.new_node_ui.in_flight(),
                what == "wire",
                "a wire let go over bare canvas opens the palette: {what}"
            );
        }
    }
}
