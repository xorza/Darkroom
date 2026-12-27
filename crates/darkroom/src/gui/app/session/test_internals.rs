//! Whole-editor test harness: drives [`Session::open_pass`] and [`Session::record`] through palantir's
//! [`Harness`], so a test can feed a real pointer event and assert on what the editor did.
//!
//! [`SessionHarness::apply`] / [`SessionHarness::drain`] reach the edit path directly and record
//! nothing. [`SessionHarness::frame`] drives a real record pass, the only way to exercise
//! hit-testing, response routing and pane scoping.
//!
//! The record runs once per record pass, not once per frame: on a frame with pending action input
//! it runs twice, as in production. [`SessionHarness::frame`] returns the commands of every pass,
//! in order.

use crate::gui::ui_action::Ui;
use glam::UVec2;
use palantir::{ColorScheme, Harness};
use scenarium::{GraphId, Library, RunSummary};

use crate::core::document::internals::DocumentFixture;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::io::preferences::Preferences;
use crate::core::open_document::OpenDocument;
use crate::core::shared_library::SharedLibrary;
use crate::core::status_log::StatusMessage;
use crate::core::wake;
use crate::gui::app::session::Session;
use crate::gui::frame::app_command::AppCommand;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::held_ask::HeldAsk;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::frame::window_parts::{StatusInputs, WindowParts};
use crate::gui::pane::graph_ui::scene::canvas_geometry::CanvasGeometry;
use crate::gui::state::run_state::RunState;
use crate::gui::theme::Theme;
use crate::gui::theme::checker::Checker;
use std::iter;

/// Wide enough that the dock strip lays its chips out unwrapped.
const SURFACE: UVec2 = UVec2::new(1200, 800);

/// One frame's run of the session, as `App::record` runs it.
#[derive(Debug)]
struct SessionFrame<'a> {
    session: &'a mut Session,
    theme: &'a Theme,
    checker: &'a Checker,
    library: &'a Library,
    run_state: &'a RunState,
    shared: &'a SharedLibrary,
    preferences: &'a mut Preferences,
    process_memory: u64,
    status_message: Option<StatusMessage<'a>>,
    requests: &'a mut Requests,
    commands: Vec<AppCommand>,
}

impl SessionFrame<'_> {
    fn record(&mut self, ui: &mut Ui) {
        let ctx = AppCtx::new(
            self.theme,
            self.library,
            self.run_state,
            self.shared,
            self.preferences.run_mode,
            None,
        );
        let mut stage = Stage {
            ctx,
            out: &mut *self.requests,
        };
        self.session.open_pass(ui, &mut stage);
        self.commands
            .extend(iter::from_fn(|| self.requests.pop_app()));
        self.session.record(
            ui,
            &mut Stage {
                ctx,
                out: self.requests,
            },
            WindowParts {
                preferences: self.preferences,
                status: StatusInputs {
                    message: self.status_message,
                    process_memory: self.process_memory,
                },
                checker: self.checker.tile(),
            },
        );
        for ask in self.requests.take_held() {
            let HeldAsk::Chord(command) = ask else {
                panic!("a session holds chords alone: {ask:?}");
            };
            let mut stage = Stage {
                ctx,
                out: &mut *self.requests,
            };
            self.session.raise(ui, command, &mut stage);
            self.requests.owe_relayout();
        }
        self.commands
            .extend(iter::from_fn(|| self.requests.pop_app()));
        self.requests.spend_relayout(ui);
    }
}

#[derive(Debug)]
pub(crate) struct SessionHarness {
    pub(crate) ui: Harness,
    pub(crate) session: Session,
    pub(crate) library: Library,
    pub(crate) theme: Theme,
    checker: Checker,
    /// `App`'s in production; a test writes one here to make a node look executed.
    pub(crate) run_state: RunState,
    /// `App`'s library scan in production.
    pub(crate) shared: SharedLibrary,
    pub(crate) preferences: Preferences,
    /// Footprint handed to the status bar. `0`, the default, is the no-reading path, so a
    /// geometry assertion does not read a figure that moves between runs; set it to pin `Memory`.
    pub(crate) process_memory: u64,
    /// `App`'s status log in production.
    pub(crate) status_message: Option<StatusMessage<'static>>,
    /// `App`'s in production; a test seeds it as a widget does.
    pub(crate) requests: Requests,
    /// Whether the last [`Self::frame`] asked for another.
    pub(crate) repaint_requested: bool,
}

impl Session {
    /// The main graph's canvas geometry, for which ports a pass could anchor a wire to.
    pub(crate) fn geometry(&self) -> &CanvasGeometry {
        self.main_window.graph_panes[&GraphId::Main].geometry()
    }
}

impl SessionHarness {
    /// Uses real text shaping: the dock strip and node headers size to their labels, so mono
    /// metrics would put every chip in the wrong place.
    pub(crate) fn new(fixture: DocumentFixture) -> Self {
        let theme = Theme::new(ColorScheme::Dark);
        let mut ui = Harness::new(SURFACE);
        // As `App::new` does before frame 1: without it a geometry assertion measures palantir's
        // stock theme rather than darkroom's.
        let mut assets = ui.assets();
        let dark = assets.load_theme(theme.palantir.clone()).unwrap();
        ui.edit_settings(|settings| settings.dark = dark);
        let checker = Checker::load(&mut assets, &theme);
        Self {
            ui,
            session: Session::new(OpenDocument::over(fixture.document)),
            library: fixture.library,
            theme,
            run_state: RunState::new(wake::internals::noop()),
            checker,
            shared: SharedLibrary::default(),
            preferences: Preferences::default(),
            process_memory: 0,
            status_message: None,
            requests: Requests::default(),
            repaint_requested: false,
        }
    }

    /// Take in `summary` as the completed run of the document's nodes it names.
    pub(crate) fn complete(&mut self, summary: RunSummary) {
        self.run_state
            .complete(self.session.open.document(), &self.library, summary);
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

    /// One editor frame, `App::sweep`'s work then its record passes; returns every pass's
    /// commands.
    pub(crate) fn frame(&mut self) -> Vec<AppCommand> {
        let Self {
            ui,
            session,
            library,
            theme,
            checker,
            run_state,
            shared,
            preferences,
            process_memory,
            status_message,
            requests,
            repaint_requested,
        } = self;
        // `App::sweep`'s work, once a frame before its first pass: the preview store against
        // the document and the window's caches. The rest of the sync drains a `RuntimeHost` this
        // harness has no reason to build.
        run_state.previews_mut().reconcile(session.open.document());
        session.reconcile_caches();
        let mut frame = SessionFrame {
            session,
            theme,
            checker,
            library,
            run_state,
            shared,
            preferences,
            process_memory: *process_memory,
            status_message: *status_message,
            requests,
            commands: Vec::new(),
        };
        *repaint_requested = ui.frame(|ui| frame.record(ui)).repaint_requested;
        frame.commands
    }

    /// A frame, then the one that answers what it asked of a pane, handed over as `App` does.
    pub(crate) fn frame_answered(&mut self) {
        for command in self.frame() {
            if let AppCommand::Pane { graph, ask } = command {
                self.session.ask_pane(graph, ask);
            }
        }
        self.frame();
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
