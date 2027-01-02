//! [`Shell`]: the editor's frame without its `App`, for the tests and the bench.

use std::cell::Cell;
use std::vec;

use palantir::{App, Assets, ColorScheme, Commands, Frame, Window, WindowSettings};
use scenarium::Library;

use crate::core::open_document::OpenDocument;
use crate::core::preferences::Preferences;
use crate::core::shared_library::SharedLibrary;
use crate::core::status_log::StatusLog;
use crate::core::wake;
use crate::core::worker_record::WorkerRecord;
use crate::gui::app::session::Session;
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::stage::Stage;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::theme::Theme;
use crate::gui::theme::checker::Checker;
use crate::gui::theme::themes::SchemeTheme;
use crate::gui::ui_action::UiAction;

/// A [`Session`] and what `App` lends it, with no runtime, no file jobs and no dialogs: the app
/// commands a frame raises stay queued in [`Self::requests`].
#[derive(Debug)]
pub(crate) struct Shell {
    pub(crate) window: WindowSettings,
    pub(crate) session: Session,
    pub(crate) library: Library,
    pub(crate) theme: Theme,
    checker: Checker,
    pub(crate) worker_record: WorkerRecord,
    pub(crate) previews: PreviewStore,
    pub(crate) shared: SharedLibrary,
    pub(crate) preferences: Preferences,
    /// The figure the top bar shows; 0 is the no-reading path.
    pub(crate) process_memory: u64,
    pub(crate) status: StatusLog,
    pub(crate) requests: Requests,
    /// The record passes so far.
    pub(crate) records: Cell<u32>,
}

impl Shell {
    pub(crate) fn new(open: OpenDocument, library: Library, assets: &mut Assets) -> Self {
        let theme = SchemeTheme::new(ColorScheme::Dark);
        Self {
            window: WindowSettings {
                dark: theme.load(assets),
                ..WindowSettings::default()
            },
            session: Session::new(open),
            library,
            checker: Checker::load(assets, &theme.own),
            theme: theme.own,
            worker_record: WorkerRecord::default(),
            previews: PreviewStore::new(wake::internals::noop()),
            shared: SharedLibrary::default(),
            preferences: Preferences::default(),
            process_memory: 0,
            status: StatusLog::default(),
            requests: Requests::default(),
            records: Cell::new(0),
        }
    }

    pub(super) const fn app_ctx<'a>(&'a self, theme: &'a Theme) -> AppCtx<'a> {
        AppCtx {
            theme,
            library: &self.library,
            worker_record: &self.worker_record,
            previews: &self.previews,
            shared: &self.shared,
            preferences: &self.preferences,
            job: None,
        }
    }

    /// The session beside the stage its update runs over.
    pub(super) const fn staged<'a>(
        &'a mut self,
        window: &'a Window,
        commands: &'a mut Commands<UiAction>,
    ) -> (&'a mut Session, Stage<'a, AppCtx<'a>>) {
        let stage = Stage {
            ctx: AppCtx {
                theme: &self.theme,
                library: &self.library,
                worker_record: &self.worker_record,
                previews: &self.previews,
                shared: &self.shared,
                preferences: &self.preferences,
                job: None,
            },
            window,
            out: &mut self.requests,
            status: &mut self.status,
            commands,
        };
        (&mut self.session, stage)
    }

    /// The update as `App` runs it, but for what its app commands do.
    pub(crate) fn answer(
        &mut self,
        window: &Window,
        actions: impl IntoIterator<Item = UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.previews.reconcile(self.session.open.document());
        let (session, mut stage) = self.staged(window, commands);
        session.open_update(&mut stage);
        for action in actions {
            session.answer(action, &mut stage);
        }
        session.settle(&mut stage);
    }
}

impl App for Shell {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.answer(window, actions, commands);
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        self.records.update(|records| records + 1);
        let ui = frame.begin(self.window.clone());
        let theme = ui.theme_part::<Theme>();
        self.session.record(
            ui,
            self.app_ctx(&theme),
            WindowParts {
                status: &self.status,
                process_memory: self.process_memory,
                over_picture: &theme,
                checker: self.checker.tile(),
            },
        );
    }
}
