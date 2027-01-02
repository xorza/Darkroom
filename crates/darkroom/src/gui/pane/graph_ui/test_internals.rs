//! The canvas a test drives real input at: the editor's own frame ([`Shell`]), with the main graph
//! filling the window, so a test never exercises a frame the app never performs.

use std::{iter, mem, vec};

use glam::{UVec2, Vec2};
use palantir::{App, Commands, Frame, Menu, Rect, SystemScale, TextShaper, WidgetId, Window};
use scenarium::{CompoundId, GraphId, Interface, NodeId};

use crate::core::document::Document;
use crate::core::document::internals::{self, DocumentFixture};
use crate::core::document::navigation::Navigation;
use crate::core::document::port_ref::PortRef;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::gesture_id::GestureId;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::OpenDocument;
use crate::gui::app::session::internals::Shell;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::GraphUi;
use crate::gui::pane::graph_ui::canvas_place::CanvasPlace;
use crate::gui::pane::graph_ui::canvas_scene::CanvasScene;
use crate::gui::pane::graph_ui::gesture::gestures::{Gestures, HeldGesture};
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::pane::graph_ui::wid;
use crate::gui::ui_action::UiAction;
use crate::gui::ui_action::test_internals::{self, Harness};

/// Assert that `actual` is `expected` but for rounding: a few steps of an `f32` of the wire tests' size.
pub(crate) fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "expected ~{expected}, got {actual}"
    );
}

/// Surface every canvas test records at unless it is about size, wide enough for
/// [`DocumentFixture`]'s row of nodes.
const SURFACE: UVec2 = UVec2::new(1200, 800);

/// How far down from the anchor [`menu_rows`] sweeps, how far in from its left edge, and how fine
/// its step: the sweep clears the whole menu, an instance's longest, and the step is finer than
/// its thinnest band (a separator).
const PROBE_DEPTH: f32 = 480.0;
const PROBE_INSET: f32 = 20.0;
const PROBE_STEP: f32 = 2.0;

#[derive(Debug)]
pub(crate) struct CanvasHarness {
    pub(crate) ui: Harness,
    /// The editor around the canvas. A test can edit its document between frames, as an undo edits
    /// it under a running gesture.
    pub(crate) shell: Shell,
    /// What the next frame asks of the pane, ahead of the actions of its rows.
    pub(crate) asks: Vec<CanvasAction>,
    /// The held gesture of each edit the last [`Self::frame`] raised as part of one.
    pub(crate) gestures: Vec<GestureId>,
    /// The app commands the last [`Self::frame`] raised, apart from the intents it returns.
    pub(crate) commands: Vec<AppCommand>,
    /// The moves of the window's view the last [`Self::frame`] raised, the camera's among them.
    pub(crate) navigations: Vec<Navigation>,
    pub(crate) compound_edits: Vec<CompoundIntent>,
}

impl CanvasHarness {
    /// [`SURFACE`] with mono metrics, which a canvas test wants unless it is about measured text or
    /// the surface itself. Takes a [`DocumentFixture`] or anything that converts into one.
    pub(crate) fn new(fixture: impl Into<DocumentFixture>) -> Self {
        Self::over(test_internals::mono_harness(SURFACE), fixture)
    }

    pub(crate) fn sized(fixture: impl Into<DocumentFixture>, surface: UVec2) -> Self {
        Self::over(test_internals::mono_harness(surface), fixture)
    }

    /// [`SURFACE`], still mono, on a display at `scale`, for tests about where the canvas lands on
    /// physical pixels.
    pub(crate) fn scaled(fixture: impl Into<DocumentFixture>, scale: SystemScale) -> Self {
        Self::over(
            palantir::Harness::builder(SURFACE)
                .actions()
                .shaper(TextShaper::mono())
                .system_scale(scale)
                .build(),
            fixture,
        )
    }

    pub(crate) fn shaping_text(fixture: impl Into<DocumentFixture>, surface: UVec2) -> Self {
        Self::over(test_internals::harness(surface), fixture)
    }

    fn over(ui: Harness, fixture: impl Into<DocumentFixture>) -> Self {
        let DocumentFixture { document, library } = fixture.into();
        let mut shell = Shell::new(OpenDocument::over(document), library, &mut ui.assets());
        let fill = Navigation::Fill(Some(TabRef::Graph(GraphId::Main)));
        shell.commit(DocumentRequest::Navigate(fill));
        Self {
            ui,
            shell,
            asks: Vec::new(),
            gestures: Vec::new(),
            commands: Vec::new(),
            navigations: Vec::new(),
            compound_edits: Vec::new(),
        }
    }

    /// One frame whose edits stay out of the document, returning the graph intents it raised, so a
    /// test reads exactly what a gesture raised. App commands land in [`Self::commands`],
    /// navigations in [`Self::navigations`].
    pub(crate) fn frame(&mut self) -> Vec<GraphIntent> {
        self.run(Edits::Raised);
        self.gestures.clear();
        self.navigations.clear();
        self.compound_edits.clear();
        let mut intents: Vec<GraphIntent> = Vec::new();
        for request in self.shell.requests.document.drain() {
            match request {
                // A test reads what a gesture raised: a cancel by the move it falls back on.
                DocumentRequest::Graph {
                    intent, gesture, ..
                } => {
                    self.gestures.extend(gesture);
                    intents.push(intent);
                }
                DocumentRequest::Cancel { otherwise, .. } => intents.push(otherwise),
                DocumentRequest::Plan { plan, .. } => {
                    self.compound_edits.extend(plan.compound_edits().cloned());
                    intents.extend(plan.graph_edits().map(|(_, intent)| intent.clone()));
                }
                DocumentRequest::Navigate(to) => self.navigations.push(to),
                DocumentRequest::Compound(intent) => self.compound_edits.push(intent),
            }
        }
        self.commands.clear();
        self.commands
            .extend(iter::from_fn(|| self.shell.requests.pop_app()));
        intents
    }

    /// One frame as the editor runs it, its edits in the document the record reads.
    pub(crate) fn frame_applied(&mut self) {
        self.run(Edits::Landed);
        while self.shell.requests.pop_app().is_some() {}
    }

    /// A frame that must record: one that did not raised nothing a test can read.
    fn run(&mut self, edits: Edits) {
        assert!(self.run_any(edits), "the last frame ran no record pass");
    }

    fn run_any(&mut self, edits: Edits) -> bool {
        self.shell.records.set(0);
        self.ui.frame_app(&mut CanvasFrame {
            shell: &mut self.shell,
            asks: &mut self.asks,
            edits,
        });
        self.shell.records.get() > 0
    }

    /// `n` frames whose intents are discarded. Two is the minimum before reading geometry: one to
    /// lay out, one for the caches the passes read.
    pub(crate) fn prime(&mut self, n: u32) {
        for _ in 0..n {
            let _ = self.frame();
        }
    }

    /// Lets the double-click interval lapse, so the next press opens a fresh click. Records no
    /// frame: a press is stamped when it arrives.
    pub(crate) fn advance_past_double_click(&mut self) {
        self.ui.advance_past_double_click();
    }

    /// One frame that is allowed to be paint-only (a focused `TextEdit`'s caret blink wake is
    /// enough), reporting whether a record pass ran. [`Self::frame`] panics on those.
    pub(crate) fn try_frame(&mut self) -> bool {
        let recorded = self.run_any(Edits::Raised);
        let _ = self.shell.requests.document.drain();
        recorded
    }

    pub(crate) fn document(&self) -> &Document {
        self.shell.session.open.document()
    }

    /// The document, to edit between frames, as an undo moving a node under a live gesture does.
    pub(crate) fn document_mut(&mut self) -> &mut Document {
        self.shell.session.open.document_mut()
    }

    /// The `i`th node in placement order, as [`DocumentFixture::node`].
    pub(crate) fn node(&self, i: usize) -> NodeId {
        internals::nth_in_paint_order(&self.document().main_view, i)
    }

    pub(crate) fn graph_ui(&self) -> &GraphUi {
        self.shell.graph_ui(GraphId::Main)
    }

    pub(crate) fn gestures(&self) -> &Gestures {
        self.shell.gestures()
    }

    /// What the drag held on the canvas does.
    pub(crate) fn held(&self) -> Option<&HeldGesture> {
        self.gestures()
            .held(GraphId::Main)
            .map(|held| &held.gesture)
    }

    pub(crate) fn graph_ctx(&self) -> GraphCtx<'_> {
        self.shell.graph_ctx(GraphId::Main)
    }

    /// Gives compound `id` the interface `to` under whatever is in flight, as an undo or a library
    /// update does.
    pub(crate) fn redefine(&mut self, id: CompoundId, to: Interface) {
        let to = Box::new(to);
        let edit = CompoundIntent::SetInterface { id, to };
        self.shell.commit(DocumentRequest::Compound(edit));
    }

    /// Applies `intent` to the main graph behind the canvas's back, as an undo or a dialog does.
    pub(crate) fn edit(&mut self, intent: GraphIntent) {
        self.shell
            .commit(DocumentRequest::edit(GraphId::Main, intent));
    }

    /// Whether the menu of the widget `trigger` is open.
    pub(crate) fn menu_open(&self, trigger: WidgetId) -> bool {
        Menu::is_open(self.ui.window(), trigger)
    }

    /// Whether the new-node palette, the main canvas's menu, is open.
    pub(crate) fn palette_open(&self) -> bool {
        self.menu_open(wid::outer_canvas(GraphId::Main))
    }

    /// The clickable rows of the canvas menu open at `anchor`, top to bottom.
    ///
    /// The menus leave their rows on ids derived from the call site, which a test cannot name, so
    /// it sweeps a vertical line down the open popup and keeps every widget it lands on. The
    /// popup's panel shows through the padding, gaps and separators, so it is the one widget the
    /// sweep meets repeatedly, and its first and last sightings bracket exactly the rows.
    pub(crate) fn menu_rows(&self, anchor: Vec2) -> Vec<WidgetId> {
        let mut runs: Vec<WidgetId> = Vec::new();
        let mut y = anchor.y;
        while y < anchor.y + PROBE_DEPTH {
            if let Some(wid) = self.ui.hit_at(Vec2::new(anchor.x + PROBE_INSET, y))
                && runs.last() != Some(&wid)
            {
                runs.push(wid);
            }
            y += PROBE_STEP;
        }
        let sightings = |wid: &WidgetId| runs.iter().filter(|other| *other == wid).count();
        let panel = *runs
            .iter()
            .max_by_key(|wid| sightings(wid))
            .expect("the sweep crossed the open menu");
        let first = runs.iter().position(|wid| *wid == panel).unwrap();
        let last = runs.iter().rposition(|wid| *wid == panel).unwrap();
        runs[first..last]
            .iter()
            .copied()
            .filter(|wid| *wid != panel)
            .collect()
    }

    /// Where `node_id`'s body last painted, post-transform: the rect a pointer aimed at the node
    /// has to land in.
    pub(crate) fn node_rect(&self, node_id: NodeId) -> Rect {
        self.ui
            .rect(wid::body(GraphId::Main, node_id))
            .unwrap_or_else(|| panic!("{node_id:?} recorded no body — was the frame primed?"))
    }

    /// The point a press grabs `node_id`'s body at: the middle of its footer, past the run status
    /// at its left. The body's own center can land on a port row's field.
    pub(crate) fn node_center(&self, node_id: NodeId) -> Vec2 {
        self.ui
            .rect(wid::footer(GraphId::Main, node_id))
            .expect("the widget shows")
            .center()
    }

    /// The point a wire drag leaves `port` from, or lands on: the snap scan tests the
    /// post-transform rect.
    pub(crate) fn port_center(&self, port: PortRef) -> Vec2 {
        self.ui
            .rect(wid::port_circle(GraphId::Main, port))
            .expect("the widget shows")
            .center()
    }

    /// Where the canvas draws the world point `world`, on screen: the band above the canvas moves
    /// it off the window's top.
    pub(crate) fn screen(&self, world: Vec2) -> Vec2 {
        let pane = self.ui.rect(wid::outer_canvas(GraphId::Main));
        let place = CanvasPlace {
            pane: pane.expect("the canvas recorded"),
            camera: self.document().main_view.viewport,
        };
        place.window_point(world)
    }

    /// What the last record kept of the canvas.
    pub(crate) fn scene(&self) -> &CanvasScene {
        self.shell.scene(self.ui.window(), GraphId::Main)
    }

    /// The canvas's geometry, for tests that assert on what a record filled into it and what a sweep
    /// released.
    pub(crate) fn geometry(&self) -> &CanvasGeometry {
        &self.scene().geometry
    }

    /// The size of the pane on screen.
    pub(crate) fn pane_size(&self) -> Vec2 {
        let pane = self.ui.rect(wid::outer_canvas(GraphId::Main));
        Vec2::from(pane.expect("the canvas recorded").size)
    }

    /// The cached world rect wires anchor to and the cull reads, or `None` once the node's entry
    /// was evicted. Unlike [`Self::node_rect`] it survives the node being culled.
    pub(crate) fn node_world_rect(&self, node_id: NodeId) -> Option<Rect> {
        let graph_ctx = self.graph_ctx();
        let node = graph_ctx
            .node(node_id)
            .expect("the document still holds that node");
        self.geometry().node_world_rect(node_id, node.pos)
    }
}

/// What a frame does with the edits it raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edits {
    /// They stay queued for the test.
    Raised,
    /// They reach the document, as the session's drains have them.
    Landed,
}

/// One frame of the editor, and what the test asks ahead of its rows.
#[derive(Debug)]
struct CanvasFrame<'a> {
    shell: &'a mut Shell,
    asks: &'a mut Vec<CanvasAction>,
    edits: Edits,
}

impl App for CanvasFrame<'_> {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        let asked = mem::take(self.asks).into_iter();
        let asked = asked.map(|action| UiAction::Canvas {
            graph: GraphId::Main,
            action,
        });
        let raised = actions.inspect(|action| {
            assert!(
                !matches!(
                    action,
                    UiAction::RenameTab(_)
                        | UiAction::Interface { .. }
                        | UiAction::AddPort { .. }
                        | UiAction::Pin(_)
                        | UiAction::Unpin(_)
                        | UiAction::Viewer { .. }
                ),
                "no canvas raises {action:?}"
            );
        });
        match self.edits {
            Edits::Raised => self.shell.raise(window, asked.chain(raised), commands),
            Edits::Landed => self.shell.answer(window, asked.chain(raised), commands),
        }
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        self.shell.record(frame);
    }
}
