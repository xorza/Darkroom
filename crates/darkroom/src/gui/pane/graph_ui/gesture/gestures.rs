//! [`Gestures`]: what a pointer holds on the canvases.

use std::collections::BTreeSet;

use palantir::{Drag, DragPhase, Modifiers, Window};
use scenarium::GraphId;

use crate::core::document::item_id::ItemId;
use crate::core::document::port_ref::PortRef;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::viewport::Viewport;
use crate::core::edit::document_queue::DocumentQueue;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::grip::Grip;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_ctx::CanvasCtx;
use crate::gui::pane::graph_ui::canvas_input::CanvasDrag;
use crate::gui::pane::graph_ui::draw::wire::WireSet;
use crate::gui::pane::graph_ui::draw_ctx::DrawCtx;
use crate::gui::pane::graph_ui::gesture::breaker_ui;
use crate::gui::pane::graph_ui::gesture::glyph_drag::GlyphDrag;
use crate::gui::pane::graph_ui::gesture::group_drag::{self, GroupDrag};
use crate::gui::pane::graph_ui::gesture::pan_zoom::camera_gesture::CameraGesture;
use crate::gui::pane::graph_ui::gesture::preview_drag;
use crate::gui::pane::graph_ui::gesture::selection_ui::SelectionUi;
use crate::gui::pane::graph_ui::gesture::subscription_ui::SubscriptionUi;
use crate::gui::pane::graph_ui::gesture::tie_ui;
use crate::gui::pane::graph_ui::gesture::tie_ui::knob_drag::KnobDrag;
use crate::gui::pane::graph_ui::gesture::wire_ui::WireUi;
use crate::gui::pane::graph_ui::palette::{PaletteAsk, Purpose};
use crate::gui::pane::graph_ui::probe::scribble::Scribble;
use crate::gui::pane::graph_ui::probe::stroke_probe::{CutMarks, StrokeProbe, TieMarks};
use crate::gui::pane::graph_ui::probe::tie_line::TieLine;
use crate::gui::pane::graph_ui::scene::glyph::Glyph;
use crate::gui::pane::graph_ui::selection::Selection;
use crate::gui::ui_action::Ui;

/// What one pointer does on the canvases of the window: the one drag that holds it, and the
/// camera's beside it, which can be on another canvas.
#[derive(Debug, Default)]
pub(crate) struct Gestures {
    held: Option<Held>,
    pub(crate) camera: CameraGesture,
}

/// A drag in flight, by the canvas it is on and what it holds there. A step of another, or of one
/// that Esc ended, finds nothing here and does nothing.
#[derive(Debug)]
pub(crate) struct Held {
    graph: GraphId,
    grip: Grip,
    /// Its last step, taken again where the canvas moves under a still pointer.
    last: Drag,
    /// The camera that step was read through.
    camera: Viewport,
    pub(crate) gesture: HeldGesture,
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

impl Gestures {
    /// Whether a press or a click may act: a second button starts nothing beside a gesture that
    /// holds the pointer, on any canvas, as Pointer Events fire no second `pointerdown` for a
    /// chorded button ([Pointer Events 3](https://www.w3.org/TR/pointerevents3/)). The camera's
    /// moves the canvas under any.
    pub(crate) const fn may_act(&self) -> bool {
        self.held.is_none()
    }

    /// The drag held on `graph`'s canvas.
    pub(crate) fn held(&self, graph: GraphId) -> Option<&Held> {
        self.held.as_ref().filter(|held| held.graph == graph)
    }

    /// Takes a step of the drag of `grip` on the canvas of `ctx`. A wire dropped on the bare canvas
    /// asks for the palette.
    pub(crate) fn drag(
        &mut self,
        grip: Grip,
        drag: Drag,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) -> Option<PaletteAsk> {
        let graph_ctx = ctx.graph_ctx();
        let graph = graph_ctx.graph();
        if drag.phase == DragPhase::Started {
            self.camera.start(grip, &drag, graph_ctx);
            if self.may_act() {
                let gesture = HeldGesture::start(grip, &drag, ctx, out);
                self.held = gesture.map(|gesture| Held {
                    graph,
                    grip,
                    last: drag,
                    camera: ctx.camera(),
                    gesture,
                });
            }
        }
        self.camera.step(grip, &drag, ctx, out);
        let held = self.held.as_mut().filter(|held| {
            held.graph == graph && held.grip == grip && held.gesture.stands(graph_ctx)
        })?;
        match drag.phase {
            DragPhase::Started | DragPhase::Moved => held.step(drag, ctx, out),
            DragPhase::Stopped => {
                let dropped = held.gesture.release(&drag, ctx, out);
                self.held = None;
                return dropped.map(|port| PaletteAsk {
                    purpose: Purpose::Wire(port),
                    at: Some(drag.at),
                });
            }
            // Nobody finished it.
            DragPhase::Cut => self.held = None,
        }
        None
    }

    /// Takes back what is held, as Esc does, which then does nothing else. Returns whether anything
    /// was.
    pub(crate) fn cancel(&mut self, ctx: DocCtx<'_>, out: &mut DocumentQueue) -> bool {
        self.end_unshown(ctx);
        let camera = self.camera.cancel(ctx, out);
        let Some(held) = self.held.take() else {
            return camera;
        };
        held.gesture.cancel(GraphCtx::of(ctx, held.graph), out);
        true
    }

    /// Ends what the actions before the record took the ground of, and has the rest follow the
    /// canvas they moved.
    pub(crate) fn settle(&mut self, window: &Window, ctx: DocCtx<'_>, out: &mut DocumentQueue) {
        self.end_unshown(ctx);
        let Some(held) = &mut self.held else {
            return;
        };
        let graph_ctx = GraphCtx::of(ctx, held.graph);
        if !held.gesture.stands(graph_ctx) {
            self.held = None;
            return;
        }
        let Some(canvas) = CanvasCtx::of(window, graph_ctx) else {
            return;
        };
        // A band sweeps the items where they are now, whatever moved them.
        let swept = matches!(held.gesture, HeldGesture::Band(_));
        if swept || held.camera != canvas.camera() {
            held.step(held.last, canvas, out);
        }
    }

    /// Drops each drag on a canvas no pane shows, which would resume under a pointer that moved on.
    fn end_unshown(&mut self, ctx: DocCtx<'_>) {
        let workspace = ctx.document().workspace();
        let shows = |graph| {
            workspace
                .shown_tabs()
                .any(|tab| tab == TabRef::Graph(graph))
        };
        if self.held.as_ref().is_some_and(|held| !shows(held.graph)) {
            self.held = None;
        }
        if self.camera.graph().is_some_and(|graph| !shows(graph)) {
            self.camera = CameraGesture::default();
        }
    }
}

impl Held {
    /// The item whose widget holds the pointer. The canvas records it wherever the camera goes:
    /// palantir ends the press of a widget that left the tree.
    pub(crate) const fn item(&self) -> Option<ItemId> {
        self.grip.item()
    }

    fn step(&mut self, drag: Drag, ctx: CanvasCtx<'_>, out: &mut DocumentQueue) {
        self.last = drag;
        self.camera = ctx.camera();
        self.gesture.step(&drag, ctx, out);
    }
}

impl HeldGesture {
    /// What the drag of `grip` that just latched does; `None` for one that takes hold of nothing,
    /// or of the camera alone.
    fn start(grip: Grip, drag: &Drag, ctx: CanvasCtx<'_>, out: &mut DocumentQueue) -> Option<Self> {
        let graph_ctx = ctx.graph_ctx();
        let graph = graph_ctx.graph();
        // Where the press went down, not where the drag latched past its threshold.
        let pressed_at = ctx.pressed(grip, drag);
        Some(match grip {
            Grip::Item(item) => {
                let start = group_drag::grab(graph_ctx, item)?;
                Self::Group(GroupDrag::start(start, pressed_at, graph, out))
            }
            Grip::Port(PortRef::Output(output)) if preview_drag::is_chord(drag.mods) => {
                let start = preview_drag::start(ctx, output)?;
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
            Grip::Canvas(button) => match CanvasDrag::of(button, drag.mods) {
                CanvasDrag::Select => {
                    let base = if drag.mods.contains(Modifiers::SHIFT) {
                        graph_ctx.selected().clone()
                    } else {
                        BTreeSet::new()
                    };
                    Self::Band(SelectionUi::new(pressed_at, base))
                }
                CanvasDrag::Breaker(_) => Self::Cut(Scribble::new(pressed_at)),
                CanvasDrag::Tie(_) => Self::Tie(TieLine::new(pressed_at, ctx.camera().zoom)),
                CanvasDrag::Pan => return None,
            },
            Grip::Zoom => return None,
        })
    }

    /// What reads as selected under it, where that is not what the document has: a band's sweep
    /// stays out of it, so no edit is recorded.
    pub(crate) fn swept(&self) -> Option<Selection<'_>> {
        match self {
            Self::Band(band) => Some(Selection::swept(band.preview())),
            Self::Group(_)
            | Self::Wire(_)
            | Self::Event(_)
            | Self::Cut(_)
            | Self::Tie(_)
            | Self::Knob(_) => None,
        }
    }

    /// The glyph a held wire would land on.
    pub(crate) fn snapped(&self) -> Option<Glyph> {
        match self {
            Self::Wire(wire) => wire.snapped(),
            Self::Event(wire) => wire.snapped(),
            Self::Group(_) | Self::Band(_) | Self::Cut(_) | Self::Tie(_) | Self::Knob(_) => None,
        }
    }

    /// How the standing wires show under it: any wire gesture fades them.
    pub(crate) const fn wire_set(&self) -> WireSet {
        match self {
            Self::Wire(_) | Self::Event(_) | Self::Cut(_) | Self::Tie(_) => WireSet::Faded,
            Self::Group(_) | Self::Band(_) | Self::Knob(_) => WireSet::Standing,
        }
    }

    /// What the draws test what they paint against, marking what it crosses.
    pub(crate) const fn probe<'a>(
        &'a self,
        cut: &'a mut CutMarks,
        tied: &'a mut TieMarks,
    ) -> StrokeProbe<'a> {
        match self {
            Self::Cut(scribble) => StrokeProbe::Cut {
                scribble,
                marks: cut,
            },
            Self::Tie(line) => StrokeProbe::Tie { line, marks: tied },
            Self::Group(_) | Self::Wire(_) | Self::Event(_) | Self::Band(_) | Self::Knob(_) => {
                StrokeProbe::Idle
            }
        }
    }

    /// Paints what of it lies under the wires and the nodes.
    pub(crate) fn record_under(&self, ui: &mut Ui, ctx: DrawCtx<'_>) {
        match self {
            Self::Band(band) => band.record(ui, ctx),
            Self::Group(_)
            | Self::Wire(_)
            | Self::Event(_)
            | Self::Cut(_)
            | Self::Tie(_)
            | Self::Knob(_) => {}
        }
    }

    /// Paints what of it lies over the nodes. `tied` is what this pass found a tie line crossing.
    pub(crate) fn record_over(&self, ui: &mut Ui, tied: &TieMarks, ctx: DrawCtx<'_>) {
        match self {
            Self::Cut(scribble) => breaker_ui::record(scribble, ui, ctx),
            Self::Tie(line) => tie_ui::record(line, tied, ui, ctx),
            Self::Wire(wire) => wire.record(ui, ctx),
            Self::Event(wire) => wire.record(ui, ctx),
            Self::Band(_) | Self::Group(_) | Self::Knob(_) => {}
        }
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

    fn step(&mut self, drag: &Drag, ctx: CanvasCtx<'_>, out: &mut DocumentQueue) {
        let graph_ctx = ctx.graph_ctx();
        let (at, zoom) = (ctx.world(drag.at), ctx.camera().zoom);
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
    fn release(
        &mut self,
        drag: &Drag,
        ctx: CanvasCtx<'_>,
        out: &mut DocumentQueue,
    ) -> Option<PortRef> {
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
            Self::Cut(_) => breaker_ui::release(&ctx.scene().cut, graph_ctx, out),
            Self::Tie(_) => tie_ui::release(&ctx.scene().tied, graph_ctx, out),
            Self::Group(_) | Self::Knob(_) => {}
        }
        None
    }

    fn cancel(self, graph_ctx: GraphCtx<'_>, out: &mut DocumentQueue) {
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
    use glam::Vec2;
    use palantir::{Modifiers, PointerButton, WidgetId};
    use scenarium::{EventPort, GraphId, InputPort, NodeId, OutputPort, PortId};

    use crate::core::document::internals::DocumentFixture;
    use crate::core::document::item_id::ItemId;
    use crate::core::document::port_ref::PortRef;
    use crate::core::document::tie::TieId;
    use crate::core::edit::graph_intent::GraphIntent;
    use crate::core::preview_func;
    use crate::gui::pane::graph_ui::gesture::gestures::HeldGesture;
    use crate::gui::pane::graph_ui::test_internals::CanvasHarness;
    use crate::gui::pane::graph_ui::wid;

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
        fixture.library.add(preview_func::func());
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
        assert!(matches!(h.held(), Some(HeldGesture::Group(_))));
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
            assert!(!h.palette_open(), "{at:?}");
            for item in [
                wid::body(GraphId::Main, node),
                wid::body(GraphId::Main, other),
                wid::tie_body(GraphId::Main, tie),
            ] {
                assert!(!h.menu_open(item), "{at:?}");
            }
            assert_eq!(menu(&h), 0, "{at:?}");
            assert!(matches!(h.held(), Some(HeldGesture::Group(_))), "{at:?}");
        }
        let stroke = |h: &mut CanvasHarness| {
            let at = h.screen(Vec2::new(300.0, 700.0));
            h.ui.press(at, PointerButton::Right);
            h.frame();
            h.ui.drag_to(at + Vec2::new(40.0, 0.0));
            h.frame();
            matches!(h.held(), Some(HeldGesture::Cut(_)))
        };
        assert!(!stroke(&mut h));
        assert!(
            matches!(h.held(), Some(HeldGesture::Group(_))),
            "it goes on"
        );
        h.ui.release(PointerButton::Right);
        h.ui.release(PointerButton::Left);
        h.prime(3);
        assert!(!matches!(h.held(), Some(HeldGesture::Group(_))));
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
                in_flight: |h| matches!(h.held(), Some(HeldGesture::Wire(_))),
            },
            Case {
                what: "event wire",
                modifiers: Modifiers::NONE,
                handle: |held| {
                    wid::event_glyph(GraphId::Main, EventPort::new(held.node, PortId::new(1)))
                },
                in_flight: |h| matches!(h.held(), Some(HeldGesture::Event(_))),
            },
            Case {
                what: "node",
                modifiers: Modifiers::NONE,
                handle: |held| wid::footer(GraphId::Main, held.node),
                in_flight: |h| matches!(h.held(), Some(HeldGesture::Group(_))),
            },
            Case {
                what: "preview",
                modifiers: Modifiers::CTRL,
                handle: |held| {
                    wid::port_circle(GraphId::Main, PortRef::output(held.node, PortId::new(1)))
                },
                in_flight: |h| matches!(h.held(), Some(HeldGesture::Group(_))),
            },
            Case {
                what: "tie",
                modifiers: Modifiers::NONE,
                handle: |held| wid::tie_tile(GraphId::Main, held.tie, 0),
                in_flight: |h| matches!(h.held(), Some(HeldGesture::Group(_))),
            },
            Case {
                what: "knob",
                modifiers: Modifiers::NONE,
                handle: |held| wid::tie_knob(GraphId::Main, held.tie),
                in_flight: |h| matches!(h.held(), Some(HeldGesture::Knob(_))),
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
                assert!(!h.palette_open(), "{what}");
            }
            h.ui.release(PointerButton::Left);
            h.frame_applied();
            assert!(!in_flight(h), "{what} ends on the release");
            assert_eq!(
                h.palette_open(),
                what == "wire",
                "a wire let go over bare canvas opens the palette: {what}"
            );
        }
    }
}
