//! Whole-editor test harness: runs a [`Session`] as `App` runs it, through palantir's
//! [`Harness`], so a test can feed a real pointer event and assert on what the editor did.
//!
//! [`SessionHarness::apply`] / [`SessionHarness::drain`] reach the edit path directly and record
//! nothing. [`SessionHarness::frame`] drives a real record pass, the only way to exercise
//! hit-testing, response routing and pane scoping.
//!
//! [`SessionHarness::frame`] returns the shell's commands of the update, in order, and runs none.

use std::cell::Cell;
use std::{iter, vec};

use glam::UVec2;
use palantir::{App, ColorScheme, Commands, Frame, Window, WindowSettings};
use scenarium::{GraphId, Library, RunSummary};

use crate::core::document::internals::DocumentFixture;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::io::preferences::Preferences;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::SharedLibrary;
use crate::core::status_log::StatusLog;
use crate::core::wake;
use crate::core::worker_record::WorkerRecord;
use crate::gui::app::session::Session;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::doc_ctx::DocCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::canvas_scene::CanvasScenes;
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::stage::Stage;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::theme::Theme;
use crate::gui::theme::checker::Checker;
use crate::gui::theme::themes::SchemeTheme;
use crate::gui::ui_action::UiAction;
use crate::gui::ui_action::test_internals::{self, Harness};

/// Wide enough that the dock strip lays its chips out unwrapped.
const SURFACE: UVec2 = UVec2::new(1200, 800);

/// One frame's run of the session, as `App` runs it.
#[derive(Debug)]
struct SessionFrame<'a> {
    window: &'a WindowSettings,
    session: &'a mut Session,
    theme: &'a Theme,
    checker: &'a Checker,
    library: &'a Library,
    worker_record: &'a WorkerRecord,
    previews: &'a PreviewStore,
    shared: &'a SharedLibrary,
    preferences: &'a Preferences,
    process_memory: u64,
    status: &'a StatusLog,
    requests: &'a mut Requests,
    commands: Vec<AppCommand>,
    records: Cell<u32>,
}

impl<'a> SessionFrame<'a> {
    const fn ctx<'b>(&self, theme: &'b Theme) -> AppCtx<'b>
    where
        'a: 'b,
    {
        AppCtx::new(
            theme,
            self.library,
            self.worker_record,
            self.previews,
            self.shared,
            self.preferences.run_mode,
            None,
        )
    }

    fn take_commands(&mut self) {
        self.commands
            .extend(iter::from_fn(|| self.requests.pop_app()));
    }
}

impl App for SessionFrame<'_> {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        let mut stage = Stage {
            ctx: self.ctx(self.theme),
            window,
            out: &mut *self.requests,
            commands,
        };
        self.session.open_update(&mut stage);
        for action in actions {
            self.session.answer(action, &mut stage);
        }
        self.session.settle(&mut stage);
        self.take_commands();
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        self.records.update(|records| records + 1);
        let ui = frame.begin(self.window.clone());
        let theme = ui.theme_part::<Theme>();
        self.session.record(
            ui,
            self.ctx(&theme),
            WindowParts {
                preferences: self.preferences,
                status: self.status,
                process_memory: self.process_memory,
                over_picture: &theme,
                checker: self.checker.tile(),
            },
        );
    }
}

#[derive(Debug)]
pub(crate) struct SessionHarness {
    pub(crate) ui: Harness,
    window: WindowSettings,
    pub(crate) session: Session,
    pub(crate) library: Library,
    pub(crate) theme: Theme,
    checker: Checker,
    /// `App`'s in production; a test writes one here to make a node look executed.
    pub(crate) worker_record: WorkerRecord,
    pub(crate) previews: PreviewStore,
    /// `App`'s library scan in production.
    pub(crate) shared: SharedLibrary,
    pub(crate) preferences: Preferences,
    /// The figure the top bar shows. `0`, the default, is the no-reading path.
    pub(crate) process_memory: u64,
    /// `App`'s status log in production.
    pub(crate) status: StatusLog,
    /// `App`'s in production; a test seeds it as a widget does.
    pub(crate) requests: Requests,
    /// Whether the last [`Self::frame`] asked for another.
    pub(crate) repaint_requested: bool,
    /// How often the last [`Self::frame`] recorded.
    pub(crate) records: u32,
}

impl SessionHarness {
    /// Uses real text shaping: the dock strip and node headers size to their labels, so mono
    /// metrics would put every chip in the wrong place.
    pub(crate) fn new(fixture: DocumentFixture) -> Self {
        let theme = SchemeTheme::new(ColorScheme::Dark);
        let ui = test_internals::harness(SURFACE);
        // As `App::new` does before frame 1: without it a geometry assertion measures palantir's
        // stock theme rather than darkroom's.
        let mut assets = ui.assets();
        let dark = theme.load(&mut assets);
        let window = WindowSettings {
            dark,
            ..WindowSettings::default()
        };
        let checker = Checker::load(&mut assets, &theme.own);
        Self {
            ui,
            window,
            session: Session::new(OpenDocument::over(fixture.document)),
            library: fixture.library,
            theme: theme.own,
            worker_record: WorkerRecord::default(),
            previews: PreviewStore::new(wake::internals::noop()),
            checker,
            shared: SharedLibrary::default(),
            preferences: Preferences::default(),
            process_memory: 0,
            status: StatusLog::default(),
            requests: Requests::default(),
            repaint_requested: false,
            records: 0,
        }
    }

    /// The main graph's canvas geometry, for which ports a pass could anchor a wire to.
    pub(crate) fn geometry(&self) -> &CanvasGeometry {
        let window = self.ui.window();
        let app = AppCtx::new(
            &self.theme,
            &self.library,
            &self.worker_record,
            &self.previews,
            &self.shared,
            self.preferences.run_mode,
            None,
        );
        let doc = DocCtx::new(app, &self.session.open);
        let ctx = GraphCtx::of(doc, GraphId::Main);
        let scene = CanvasScenes::of(window, ctx).expect("the canvas recorded");
        scene.geometry()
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

    pub(crate) fn apply(&mut self, intent: GraphIntent) {
        self.session
            .apply_edit(GraphId::Main, intent, &self.library, &mut self.requests);
    }

    pub(crate) fn drain(&mut self) {
        self.session.drain(&self.library, &mut self.requests);
    }

    /// Take back the last undoable entry. Reports whether there was one.
    pub(crate) fn undo(&mut self) -> bool {
        let took = self.session.open.can_undo();
        self.session.undo(&mut self.requests);
        took
    }

    /// One editor frame, `App::sweep`'s work then its update and record; returns its commands.
    pub(crate) fn frame(&mut self) -> Vec<AppCommand> {
        let Self {
            ui,
            window,
            session,
            library,
            theme,
            checker,
            worker_record,
            previews,
            shared,
            preferences,
            process_memory,
            status,
            requests,
            repaint_requested,
            records,
        } = self;
        // `App::sweep`'s work, once a frame before its first pass: the preview store against
        // the document. The rest of the sync drains a `RuntimeHost` this
        // harness has no reason to build.
        previews.reconcile(session.open.document());
        let mut frame = SessionFrame {
            window,
            session,
            theme,
            checker,
            library,
            worker_record,
            previews,
            shared,
            preferences,
            process_memory: *process_memory,
            status,
            requests,
            commands: Vec::new(),
            records: Cell::new(0),
        };
        *repaint_requested = ui.frame_app(&mut frame).repaint_requested;
        *records = frame.records.get();
        frame.commands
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
