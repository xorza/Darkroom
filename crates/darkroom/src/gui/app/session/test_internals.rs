//! Whole-editor test harness: runs a [`Shell`] through palantir's [`Harness`], so a test can feed a
//! real pointer event and assert on what the editor did.
//!
//! [`Shell::apply`] and [`Shell::drain`] reach the edit path directly and record nothing.
//! [`SessionHarness::frame`] drives a real record pass, the only way to exercise hit-testing,
//! response routing and pane scoping. It returns the shell's commands of the update, in order, and
//! runs none.

use std::iter;

use glam::UVec2;
use palantir::{Assets, Commands, Window};
use scenarium::{GraphId, ProgramId, RunPhase, RunSummary};

use crate::core::document::internals::DocumentFixture;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::open_document::OpenDocument;
use crate::gui::app::session::internals::Shell;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::GraphUi;
use crate::gui::pane::graph_ui::canvas_scene::{CanvasScene, CanvasScenes};
use crate::gui::pane::graph_ui::gesture::gestures::Gestures;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::theme::themes::SchemeTheme;
use crate::gui::ui_action::UiAction;
use crate::gui::ui_action::test_internals::{self, Harness};

/// Wide enough that the dock strip lays its chips out unwrapped.
const SURFACE: UVec2 = UVec2::new(1200, 800);

impl Shell {
    /// [`Self::answer`] with every edit and navigation left queued in the requests.
    pub(crate) fn raise(
        &mut self,
        window: &Window,
        actions: impl IntoIterator<Item = UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.previews.reconcile(self.session.open.document());
        let (session, mut stage) = self.staged(window, commands);
        let doc = DocCtx {
            app: stage.ctx,
            open: &session.open,
        };
        session.main_window.open_update(&mut stage.with(doc));
        for action in actions {
            session.take(action, &mut stage);
        }
        let doc = DocCtx {
            app: stage.ctx,
            open: &session.open,
        };
        session.main_window.settle(&mut stage.with(doc));
    }

    /// Show the editor in `theme`.
    pub(crate) fn wear(&mut self, theme: SchemeTheme, assets: &mut Assets) {
        self.window.dark = theme.load(assets);
        self.theme = theme.own;
    }

    pub(crate) const fn doc_ctx(&self) -> DocCtx<'_> {
        DocCtx {
            app: self.app_ctx(&self.theme),
            open: &self.session.open,
        }
    }

    pub(crate) fn graph_ctx(&self, graph: GraphId) -> GraphCtx<'_> {
        GraphCtx::of(self.doc_ctx(), graph)
    }

    /// The pane of `graph`, which shows.
    pub(crate) fn graph_ui(&self, graph: GraphId) -> &GraphUi {
        &self.session.main_window.graph_panes[&graph]
    }

    pub(crate) const fn gestures(&self) -> &Gestures {
        &self.session.main_window.gestures
    }

    /// What the last record kept of `graph`'s canvas.
    pub(crate) fn scene<'a>(&'a self, window: &'a Window, graph: GraphId) -> &'a CanvasScene {
        CanvasScenes::of(window, self.graph_ctx(graph)).expect("the canvas recorded")
    }

    /// Take in `summary` as the completed run of the document's nodes it names.
    pub(crate) fn complete(&mut self, summary: RunSummary) {
        self.worker_record.complete(
            self.session.open.document(),
            &self.library,
            summary,
            &mut self.status,
        );
    }

    /// Take in `phase` as the worker's report on `node`.
    pub(crate) fn progress(&mut self, node: ProgramId, phase: RunPhase) {
        self.worker_record
            .progress(self.session.open.document(), &self.library, node, phase);
    }

    pub(crate) fn apply(&mut self, intent: GraphIntent) {
        self.commit(DocumentRequest::edit(GraphId::Main, intent));
    }

    pub(crate) fn commit(&mut self, edit: DocumentRequest) {
        self.session
            .apply_edits([edit], &self.library, &mut self.requests, &mut self.status);
    }

    pub(crate) fn drain(&mut self) {
        self.session
            .drain(&self.library, &mut self.requests, &mut self.status);
    }

    /// Take back the last undoable entry. Reports whether there was one.
    pub(crate) fn undo(&mut self) -> bool {
        let took = self.session.open.can_undo();
        self.session.undo(&mut self.requests, &mut self.status);
        took
    }
}

#[derive(Debug)]
pub(crate) struct SessionHarness {
    pub(crate) ui: Harness,
    pub(crate) shell: Shell,
    /// Whether the last [`Self::frame`] asked for another.
    pub(crate) repaint_requested: bool,
    /// How often the last [`Self::frame`] recorded.
    pub(crate) records: u32,
}

impl SessionHarness {
    /// Uses real text shaping: the dock strip and node headers size to their labels, so mono
    /// metrics would put every chip in the wrong place.
    pub(crate) fn new(fixture: DocumentFixture) -> Self {
        let ui = test_internals::harness(SURFACE);
        let open = OpenDocument::over(fixture.document);
        Self {
            shell: Shell::new(open, fixture.library, &mut ui.assets()),
            ui,
            repaint_requested: false,
            records: 0,
        }
    }

    /// One editor frame; returns its commands.
    pub(crate) fn frame(&mut self) -> Vec<AppCommand> {
        self.shell.records.set(0);
        self.repaint_requested = self.ui.frame_app(&mut self.shell).repaint_requested;
        self.records = self.shell.records.get();
        iter::from_fn(|| self.shell.requests.pop_app()).collect()
    }

    /// The main graph's canvas geometry, for which ports a pass could anchor a wire to.
    pub(crate) fn geometry(&self) -> &CanvasGeometry {
        let scene = self.shell.scene(self.ui.window(), GraphId::Main);
        &scene.geometry
    }

    /// `n` frames whose commands are discarded, as `Harness::prime`. Two is the minimum before
    /// reading geometry: one to lay out, one for `response_for` to resolve against a settled
    /// cascade.
    pub(crate) fn prime(&mut self, n: u32) {
        for _ in 0..n {
            let _ = self.frame();
        }
    }
}
