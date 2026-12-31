use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::vec;

use common::{ErrorChain, process};
use glam::Vec2;
use palantir::{
    Assets, ColorScheme, Commands, DebugOverlayConfig, Frame, UiPreferences, Waker, Window,
    WindowSettings,
};
use scenarium::{Binding, CompoundId, GraphId, Library, NodeId, ProgramId};

use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::image_loader::ImageLoader;
use crate::core::edit::plan::Plan;
use crate::core::edit::replace_plan::ReplacePlan;
use crate::core::io::document;
use crate::core::io::document::document_format::DocumentFormat;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::file_jobs::{FileJobs, JobKind, JobResult};
use crate::core::io::document::job_progress::JobProgress;
use crate::core::io::document::resources::pack::Repointed;
use crate::core::io::document::resources::{self, pack, resource_name};
use crate::core::io::export;
use crate::core::io::preferences::WindowState;
use crate::core::io::preferences::live_preferences::LivePreferences;
use crate::core::io::preferences::ml_model_kind::MlModelKind;
use crate::core::io::preferences::preference_edit::PreferenceEdit;
use crate::core::io::preferences::preferences_store::{OpenedPreferences, PreferencesStore, Saved};
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::open_document::{LoadedDocument, OpenDocument, Overwrite, UNTITLED};
use crate::core::recovery::recovery_file::RecoveryFile;
use crate::core::recovery::{LeftBehind, OpenedRecovery, Recovery};
use crate::core::runtime_host::RuntimeHost;
use crate::core::runtime_host::run_ask::RunAsk;
use crate::core::shared_library::publish::{self, Publish, PublishError, Published};
use crate::core::shared_library::scanner::LibraryScanner;
use crate::core::shared_library::{self, Listing};
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::wake::Wake;
use crate::core::worker_record::WorkerRecord;
use crate::gui::MAIN_WINDOW;
use crate::gui::app::conflict_dialog::ConflictPrompt;
use crate::gui::app::discard_dialog::{DiscardPrompt, PendingTransition};
use crate::gui::app::document_dialog::DocumentDialog;
use crate::gui::app::error::{DrivenOpenError, ViewCaptureError};
use crate::gui::app::export_dialog::ExportDialog;
use crate::gui::app::quit_flag::QuitFlag;
use crate::gui::app::recover_dialog::RecoverPrompt;
use crate::gui::app::replace_dialog::ReplaceDialog;
use crate::gui::app::session::Session;
use crate::gui::app::view_capture::ViewCapture;
use crate::gui::app::waiting::{Awaited, AwaitedStep, Remember, Unpacked, Waiting};
use crate::gui::dialogs::dialog_start::DialogStart;
use crate::gui::dialogs::{DialogFallback, Dialogs, SavedFile};
use crate::gui::frame::app_command::{
    AppCommand, CaptureTarget, FileCommand, PathPick, RunCommand, ViewCommand,
};
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::canvas_action::CanvasAction;
use crate::gui::frame::dialog_choice::{
    ConflictChoice, DialogChoice, DiscardChoice, ExportChoice, RecoverChoice, ReplaceChoice,
};
use crate::gui::frame::requests::Requests;
use crate::gui::frame::sheet::Sheet;
use crate::gui::frame::view_framing::ViewFraming;
use crate::gui::frame::window_parts::WindowParts;
use crate::gui::main_window::notes;
use crate::gui::main_window::sheet;
use crate::gui::main_window::sheet::preferences;
use crate::gui::stage::Stage;
use crate::gui::state::memory_sampler::MemorySampler;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::theme::Theme;
use crate::gui::theme::checker::Checker;
use crate::gui::theme::themes::Themes;
use crate::gui::ui_action::{Ui, UiAction};

mod confirm_dialog;
mod conflict_dialog;
mod discard_dialog;
mod document_dialog;
pub(crate) mod error;
mod export_dialog;
mod image_save;
mod path_pick;
pub(crate) mod quit_flag;
mod recover_dialog;
mod replace_dialog;
pub(crate) mod session;
mod view_capture;
mod waiting;

/// The editor shell: it owns the open document and the runtime services evaluating it, and lends
/// the document to the [`Session`] that authors each frame, plus preferences, dialogs, theme and
/// exit policy. `update` takes in what came since the last frame, from the person and from what runs
/// off the frame, and `record`, once a pass, runs `Session::open_pass` and `Session::record`.
#[derive(Debug)]
pub(crate) struct App {
    /// Replaced as a unit when a different file is opened, as neither outlives the other.
    session: Session,
    /// The func library and the evaluation worker.
    runtime: RuntimeHost,
    /// The pictures of the values the open document's nodes published.
    previews: PreviewStore,
    /// The pack, export or unpack that runs off the frame.
    jobs: FileJobs,
    /// The library folder's shared compounds, scanned off the frame; lent through [`AppCtx`].
    library_scan: LibraryScanner,
    /// The outcome log behind the notes. On `App` rather than the runtime as
    /// most of what reports here is not the runtime's: file outcomes, load repairs, preferences
    /// failures and the startup restore.
    status: StatusLog,
    /// The theme in each scheme, which an update reads; a record reads the one `Ui` shows.
    themes: Themes,
    checker: Checker,
    assets: Assets,
    /// The window's settings no preference says.
    window: WindowSettings,
    /// A quit asked, which closes the window as the update ends.
    quitting: QuitFlag,
    /// Persisted session state, which an update edits and [`Self::sync_preferences`] carries on.
    preferences: LivePreferences,
    /// The copy of the unsaved work; `None` in a driven session, and where its folder cannot be
    /// used. Taken as the session ends, so nothing writes one after.
    recovery: Option<Recovery>,
    /// What crashed sessions left, asked about while no dialog of the document is up. Not the
    /// document's: a person who opens their file from the desktop after a crash is still asked.
    recover: Option<RecoverPrompt>,
    /// The page open over the window; never saved, and none of the document's.
    sheet: Option<Sheet>,
    /// Where path picks are answered: native dialogs, or a driver script.
    dialogs: Dialogs,
    view_capture: ViewCapture,
    /// Throttled sampler behind the top bar's memory. On `App` as it measures the
    /// process.
    memory_sampler: MemorySampler,
    /// The document the desktop handed over since the last frame, which opens it; the last one, as
    /// each takes the open document's place.
    handed_over: Option<PathBuf>,
    /// The frame's request queue, lent to the session and drained of its app tier in
    /// [`Self::update`](palantir::App::update). A field only so the allocation is reused.
    requests: Requests,
}

/// What a driver's open does with unsaved edits, in place of the prompt a person answers.
/// `crates/darkroom/AGENTS.md`, "The editor harness", "A project opens in place".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnsavedEdits {
    /// Refuse the open: in the window, the person at it may own them.
    Refuse,
    /// Discard them: no one but the driver edits an offscreen editor.
    Discard,
}

/// What the app is launched with, read before its window exists.
#[derive(Debug)]
pub(crate) struct LaunchInputs {
    /// The preferences as their store opened them, where they persist, and why the file did not
    /// load, when it did not.
    pub(crate) preferences: OpenedPreferences,
    /// The document the command line named, if it named one.
    pub(crate) document: Option<PathBuf>,
    /// Where the recovery copies are; `None` for an app with no person at it.
    pub(crate) recovery: Option<RecoveryInputs>,
    /// Where path picks are answered.
    pub(crate) dialogs: Dialogs,
    pub(crate) debug_overlay: DebugOverlayConfig,
}

/// The recovery copies as a launch takes them.
#[derive(Debug)]
pub(crate) struct RecoveryInputs {
    pub(crate) folder: PathBuf,
    pub(crate) left: LeftCopies,
}

/// What a launch does with the copies crashed sessions left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeftCopies {
    /// Ask the person about each.
    Offer,
    /// Leave them to the next launch that offers them.
    Leave,
}

impl LaunchInputs {
    /// Those of an app with no person at it: a new document, the preferences in memory, no recovery
    /// copy, and each dialog refused.
    pub(crate) fn offscreen() -> Self {
        Self {
            preferences: PreferencesStore::Memory.open(),
            document: None,
            recovery: None,
            dialogs: Dialogs::new(DialogFallback::Refuse),
            debug_overlay: DebugOverlayConfig::default(),
        }
    }
}

impl App {
    /// Build the app before the first frame: open the startup document (the `launch` one, else the
    /// preferred), assemble runtime services, and load palantir's half of the themes. A document
    /// restore failure degrades to an empty document and is kept in the status log.
    ///
    /// The window's host calls it with its loads and the window's `waker`; the driver calls it
    /// over its own host.
    pub(crate) fn new(mut assets: Assets, waker: Waker, launch: LaunchInputs) -> Self {
        let LaunchInputs {
            preferences:
                OpenedPreferences {
                    preferences,
                    store,
                    failure,
                },
            document,
            recovery,
            dialogs,
            debug_overlay,
        } = launch;
        let wake = wake_of(waker);
        let themes = Themes::new();
        let window = WindowSettings {
            light: themes.get(ColorScheme::Light).load(&mut assets),
            dark: themes.get(ColorScheme::Dark).load(&mut assets),
            debug_overlay,
            ..WindowSettings::default()
        };
        // `preferences` is loaded in `run` before the window exists, so its saved geometry sizes
        // the window.
        let mut status = StatusLog::default();
        if let Some(failure) = &failure {
            failure.report(&mut status);
        }
        let previews = PreviewStore::new(Arc::clone(&wake));
        let library_scan = LibraryScanner::new(Arc::clone(&wake));
        let jobs = FileJobs::new(Arc::clone(&wake));
        let runtime = RuntimeHost::new(
            Arc::clone(&wake),
            &preferences.ml_models,
            preferences.memory_headroom,
        );
        let (recovery, left) = open_recovery(recovery.as_ref(), &wake, &mut status);
        let mut app = Self {
            session: Session::new(OpenDocument::new_document()),
            runtime,
            previews,
            library_scan,
            jobs,
            status,
            checker: Checker::load(&mut assets, &themes.get(ColorScheme::Dark).own),
            themes,
            assets,
            window,
            quitting: QuitFlag::default(),
            preferences: LivePreferences::new(preferences, store),
            recovery,
            recover: RecoverPrompt::new(left),
            sheet: None,
            dialogs,
            view_capture: ViewCapture::new(wake),
            memory_sampler: MemorySampler::default(),
            handed_over: None,
            requests: Requests::default(),
        };
        app.open_at_launch(document);
        app
    }

    /// What the window shows under: darkroom's themes, in the scheme and at the size the
    /// preferences pick.
    fn window_settings(&self) -> WindowSettings {
        WindowSettings {
            preferences: UiPreferences {
                color_scheme: self.preferences.cur().color_scheme,
                ..self.window.preferences
            },
            user_scale: self.preferences.cur().interface_size.user_scale(),
            ..self.window.clone()
        }
    }

    /// Open the file the command line named, its `argument`, else the last document where the
    /// preferences reopen it.
    ///
    /// A named file that fails to load leaves the new document open rather than falling back to the
    /// last one, which would read as the file having loaded.
    fn open_at_launch(&mut self, argument: Option<PathBuf>) {
        let Some(argument) = argument else {
            if self.preferences.cur().load_last_document
                && let Some(last) = self.preferences.cur().document_path.clone()
            {
                self.load_document(last, Remember::AsLast, false);
            }
            return;
        };
        // Made absolute up front: a relative argument is against the shell's working directory,
        // which the file dialogs' anchor and the worker's disk cache outlive. One that cannot be
        // made absolute does not load, as memory holds every path absolute.
        match document::absolute_path(&argument) {
            Ok(path) => self.load_document(path, Remember::AsRecent, false),
            Err(error) => self.status.error(
                StatusFamily::Document,
                format!(
                    "load failed: {}: {}",
                    argument.display(),
                    ErrorChain::new(&error)
                ),
            ),
        }
    }

    /// Run every queued command, in order; one a command queues runs too. Popped one at a time,
    /// as running one needs all of `self`. What landed is taken before each command, as an undo
    /// run here lands an edit and queues its own: a warning about an earlier edit goes, and a run
    /// asked for next pays the refresh the edit owes.
    fn run_commands(&mut self, commands: &mut Commands<UiAction>) {
        loop {
            let landed = self.requests.take_landed();
            if landed.edit {
                self.status.clear(StatusFamily::Edit);
            }
            if landed.program {
                self.runtime.owe_refresh();
            }
            let Some(command) = self.requests.pop_app() else {
                break;
            };
            self.run_command(command, commands);
        }
    }

    /// Run a command ahead of the record: each needs `&mut App`, a blocking dialog, or both.
    fn run_command(&mut self, command: AppCommand, commands: &mut Commands<UiAction>) {
        match command {
            // Both replace the open document, so they clear the
            // unsaved-changes guard before doing anything.
            AppCommand::File(FileCommand::New) => self.guard_discard(PendingTransition::New),
            AppCommand::File(FileCommand::Open) => {
                self.guard_discard(PendingTransition::OpenPicked);
            }
            AppCommand::OpenAt(path) => self.open_document_at(path),
            AppCommand::OpenImage => self.open_image(commands),
            AppCommand::File(FileCommand::Save) => self.save_cur(None),
            AppCommand::File(FileCommand::SaveAs) => self.save_document_as(None),
            AppCommand::File(FileCommand::PackResources) => self.pack_resources(),
            AppCommand::File(FileCommand::CancelJob) => self.cancel_job(),
            // A run the person asks for is what they look at next, so a warning about an edit
            // makes room for its outcome.
            AppCommand::Run(run) => {
                self.status.clear(StatusFamily::Edit);
                self.run(run);
            }
            AppCommand::Look(program_id) => {
                self.status.clear(StatusFamily::Edit);
                self.look(program_id);
            }
            AppCommand::PickMlModel(kind) => {
                self.pick_ml_model(kind);
                preferences::recheck(commands, kind);
            }
            AppCommand::RecheckMlModel(kind) => preferences::recheck(commands, kind),
            AppCommand::Publish { compound } => self.publish(compound),
            AppCommand::Export { compound } => {
                if self.refused_by_job() {
                    return;
                }
                self.session.dialog = Some(DocumentDialog::Export(ExportDialog::new(
                    self.session.open.document(),
                    compound,
                    self.runtime.library.cur(),
                )));
            }
            AppCommand::ProposeReplace {
                graph,
                node_id,
                with,
            } => {
                self.session.dialog = ReplacePlan::propose(
                    self.session.open.document(),
                    graph,
                    self.runtime.library.cur(),
                    node_id,
                    *with,
                )
                .map(|plan| DocumentDialog::Replace(ReplaceDialog::new(plan)));
            }
            AppCommand::PickLibraryFolder => {
                let start = DialogStart::within(self.preferences.cur().library_folder.as_deref());
                if let Some(folder) = self.dialogs.dir(&start) {
                    self.preferences.cur_mut().library_folder = Some(folder);
                }
            }
            AppCommand::Answer(choice) => self.answer_dialog(choice, commands),
            AppCommand::Tick(tick) => {
                if let Some(dialog) = &mut self.session.dialog {
                    dialog.tick(tick);
                }
            }
            AppCommand::PickPath(pick) => self.pick_path(pick),
            AppCommand::View(ViewCommand::CopyImage) => {
                view_capture::ask(CaptureTarget::Clipboard, commands);
            }
            AppCommand::View(ViewCommand::Captured { target, shot }) => {
                let ended = self.view_capture.deliver(shot, target, commands);
                self.report_view(ended);
            }
            AppCommand::View(ViewCommand::ConvertFull { program_id }) => {
                self.previews.convert_full(program_id);
            }
            AppCommand::View(ViewCommand::SaveImage) => {
                view_capture::ask_file(self.session.open.path(), &mut self.dialogs, commands);
            }
            AppCommand::Sheet(sheet) => self.sheet = sheet,
            AppCommand::Undo => self.session.undo(&mut self.requests),
            AppCommand::Redo => self.session.redo(&mut self.requests),
            AppCommand::Quit => self.guard_discard(PendingTransition::Quit),
            AppCommand::Land => self.go_on(),
            AppCommand::Prefer(edit) => self.preferences.cur_mut().set(edit),
            // A missing opener logs and degrades: the link has no error to show.
            AppCommand::OpenUrl(url) => process::open_url(url, move |error| {
                tracing::warn!("failed to open url {url}: {}", ErrorChain::new(&error));
            }),
            AppCommand::CloseNote(family) => self.status.clear(family),
            AppCommand::Warn(line) => self.status.warn(StatusFamily::Edit, line),
        }
    }

    /// Mirror the window's geometry into the preferences, in memory only, so a save on quit
    /// writes it. A maximized window's is the one it returns to.
    fn track_window_state(&mut self, window: &Window) {
        let geom = window.geometry();
        self.preferences.cur_mut().window = Some(WindowState {
            size: geom.inner_size,
            maximized: geom.placement.maximized,
            desktop_pos: geom.placement.desktop_pos,
        });
    }

    /// Persist preferences (with the geometry [`Self::track_window_state`] mirrored) and close the
    /// window as this pass ends, which ends the host. Every way to quit ends here.
    fn quit(&mut self) {
        self.save_preferences();
        self.end_recovery();
        self.quitting.raise();
    }

    /// Hold `step` back until the file job it waits for ends, in place of what waited before.
    fn await_job(&mut self, step: AwaitedStep, dont_ask_again: bool) {
        self.session.awaited = Some(Awaited {
            step,
            content_revision: self.session.open.content_revision(),
            dont_ask_again,
        });
    }

    /// Raised once the editor quits; a driver keeps a clone, which outlives the app.
    pub(crate) const fn quit_flag(&self) -> &QuitFlag {
        &self.quitting
    }

    /// Whether a destructive transition has to prompt: unsaved changes and the confirm
    /// preference both hold.
    fn needs_discard_confirmation(&self) -> bool {
        self.session.open.is_dirty() && self.preferences.cur().confirm_unsaved_changes
    }

    /// Carry out `transition`, or raise the unsaved-changes prompt first when the document holds
    /// edits worth protecting. Every path that would discard the open document routes through here.
    fn guard_discard(&mut self, transition: PendingTransition) {
        if self.needs_discard_confirmation() {
            self.prompt_discard(transition);
        } else {
            self.perform(Waiting::new(transition));
        }
    }

    /// Ask about the unsaved edits before `transition`, in place of any dialog that is up.
    fn prompt_discard(&mut self, transition: PendingTransition) {
        self.session.dialog = Some(DocumentDialog::Discard(DiscardPrompt::new(transition)));
    }

    /// Run a transition whose way is clear, on this frame, or once a file job it takes ends.
    /// `OpenPicked` picks its file here, after the prompt.
    fn perform(&mut self, waiting: Waiting) {
        let Waiting {
            transition,
            dont_ask_again,
        } = waiting;
        match transition {
            PendingTransition::Quit if self.jobs.is_exporting() => {
                self.jobs.cancel(JobKind::Open);
                self.await_job(AwaitedStep::Export, dont_ask_again);
                self.status.warn(
                    StatusFamily::Job,
                    "the export is being written: the editor closes once it is".to_owned(),
                );
            }
            PendingTransition::Quit => {
                self.went_through(dont_ask_again);
                self.quit();
            }
            PendingTransition::New => {
                self.new_document();
                self.went_through(dont_ask_again);
            }
            PendingTransition::OpenPicked => {
                let start = DialogStart::beside(self.session.open.path());
                if let Some(path) = self.dialogs.project_open_path(&start) {
                    self.load_document(path, Remember::AsLast, dont_ask_again);
                }
            }
            PendingTransition::OpenAt(path) => {
                self.load_document(path, Remember::AsLast, dont_ask_again);
            }
            PendingTransition::Adopt(unpacked) => {
                self.adopt_unpacked(*unpacked);
                self.went_through(dont_ask_again);
            }
        }
    }

    /// A transition went through, and with it what its prompt was ticked to do.
    const fn went_through(&mut self, dont_ask_again: bool) {
        if dont_ask_again {
            self.preferences.cur_mut().confirm_unsaved_changes = false;
        }
    }

    /// Open `path`, prompting first if the open document has unsaved edits.
    fn open_document_at(&mut self, path: PathBuf) {
        self.guard_discard(PendingTransition::OpenAt(path));
    }

    /// Open `path`, a document the desktop hands over through
    /// [`crate::platform::route_opened_documents`], in the next frame's update.
    pub(crate) fn hand_over(&mut self, path: PathBuf) {
        self.handed_over = Some(path);
    }

    /// What a frame reads, under `theme`.
    fn ctx<'a>(&'a self, theme: &'a Theme) -> AppCtx<'a> {
        AppCtx::new(
            theme,
            self.runtime.library.cur(),
            self.runtime.record(),
            &self.previews,
            self.library_scan.library(),
            self.preferences.cur().run_mode,
            self.jobs.status(),
        )
    }

    /// The session beside the stage its input runs over.
    fn staged<'a>(
        &'a mut self,
        window: &'a Window,
        commands: &'a mut Commands<UiAction>,
    ) -> (&'a mut Session, Stage<'a, AppCtx<'a>>) {
        let ctx = AppCtx::new(
            self.themes.settled(window),
            self.runtime.library.cur(),
            self.runtime.record(),
            &self.previews,
            self.library_scan.library(),
            self.preferences.cur().run_mode,
            self.jobs.status(),
        );
        let stage = Stage {
            ctx,
            window,
            out: &mut self.requests,
            commands,
        };
        (&mut self.session, stage)
    }

    /// The session ends, its unsaved work saved or given up: no launch offers it, and no later
    /// frame writes it.
    fn end_recovery(&mut self) {
        if let Some(mut recovery) = self.recovery.take() {
            recovery.remove();
        }
    }

    /// Write the recovery copy where it is due, and say how the last write ended.
    fn tick_recovery(&mut self, now: Duration) {
        let Some(recovery) = &mut self.recovery else {
            return;
        };
        match recovery.tick(&self.session.open, self.runtime.library.cur(), now) {
            None => {}
            Some(Ok(())) => self.status.clear(StatusFamily::Recovery),
            Some(Err(error)) => self.status.error(
                StatusFamily::Recovery,
                format!(
                    "the recovery copy was not written: {}",
                    ErrorChain::new(&error)
                ),
            ),
        }
    }

    /// Open what `left` holds in place of the open document, unsaved as it was.
    fn restore(&mut self, left: LeftBehind) {
        let recovery = self
            .recovery
            .as_mut()
            .expect("a copy was found by this session's recovery");
        let RecoveryFile {
            on_disk,
            manifest,
            document,
        } = recovery.restore(left);
        let LoadedDocument { open, report } =
            OpenDocument::restored(on_disk, document, &manifest, self.runtime.library.cur());
        self.replace_session(open);
        self.remember_document_path();
        report.report(&mut self.status);
    }

    /// Apply the prompt's answer. The transition goes with the save it waits for.
    fn answer_discard(&mut self, prompt: DiscardPrompt, choice: DiscardChoice) {
        let DiscardPrompt { waiting } = prompt;
        match choice {
            DiscardChoice::Cancel => {}
            DiscardChoice::Discard => self.perform(waiting),
            DiscardChoice::Save => self.save_cur(Some(waiting)),
        }
    }

    /// What stands over the window, one at a time: the document's dialog, then the question about a
    /// crashed session, then the open sheet, which waits behind either.
    fn record_over(&self, ui: &mut Ui) {
        let theme = ui.theme_part::<Theme>();
        if let Some(dialog) = &self.session.dialog {
            let path = self.session.open.path();
            let file_name = path.and_then(Path::file_name).and_then(OsStr::to_str);
            dialog.record(ui, &theme, file_name);
        } else if let Some(prompt) = &self.recover {
            prompt.record(ui, &theme);
        } else if let Some(sheet) = self.sheet {
            sheet::show(ui, &theme, sheet, self.preferences.cur());
        }
    }

    /// Do what the dialog that is up was answered; one that answers another question is dropped, as
    /// the dialog it was given to is gone. The dialog leaves its place before the answer acts, so one
    /// that replaces the document leaves none behind.
    fn answer_dialog(&mut self, choice: DialogChoice, commands: &mut Commands<UiAction>) {
        if let DialogChoice::Recover(choice) = choice {
            self.answer_recover(choice, commands);
            return;
        }
        match (self.session.dialog.take(), choice) {
            (Some(DocumentDialog::Discard(prompt)), DialogChoice::Discard(choice)) => {
                self.answer_discard(prompt, choice);
            }
            (Some(DocumentDialog::Conflict(prompt)), DialogChoice::Conflict(choice)) => {
                let ConflictPrompt { path, then } = prompt;
                match choice {
                    ConflictChoice::Cancel => {}
                    ConflictChoice::Overwrite => self.save_document(&path, Overwrite::Always, then),
                    ConflictChoice::SaveAs => self.save_document_as(then),
                }
            }
            (Some(DocumentDialog::Export(dialog)), DialogChoice::Export(choice)) => match choice {
                ExportChoice::Cancel => {}
                ExportChoice::Export => self.export(&dialog),
            },
            (Some(DocumentDialog::Replace(dialog)), DialogChoice::Replace(choice)) => {
                match choice {
                    ReplaceChoice::Cancel => {}
                    ReplaceChoice::Replace => {
                        let plan = dialog.into_plan();
                        self.session.apply_edit(
                            plan.graph,
                            plan.intent(),
                            self.runtime.library.cur(),
                            &mut self.requests,
                        );
                    }
                }
            }
            (dialog, _) => self.session.dialog = dialog,
        }
    }

    fn answer_recover(&mut self, choice: RecoverChoice, commands: &mut Commands<UiAction>) {
        let Some(prompt) = self.recover.take() else {
            return;
        };
        match choice {
            RecoverChoice::Later => {}
            RecoverChoice::Discard => {
                self.recover = prompt.discard();
                if self.recover.is_some() {
                    commands.focus(RecoverPrompt::default_wid());
                }
            }
            RecoverChoice::Restore => self.restore(prompt.into_asked()),
        }
    }

    /// Pick the file of the export `dialog` confirmed, then write the library document,
    /// bundling what the person ticked.
    fn export(&mut self, dialog: &ExportDialog) {
        let bundled = dialog.bundled();
        let kind = if bundled.is_empty() {
            SavedFile::project(DocumentFormat::Ron)
        } else {
            SavedFile::ARCHIVE
        };
        let document = self.session.open.document();
        let compound = document.graphs.compound(dialog.compound());
        let name = &compound.expect("an export names a held compound").decl.name;
        let start = DialogStart::beside(self.session.open.path())
            .named(resource_name::portable_name(&kind.file_name(name)));
        let Some(path) = self.dialogs.save_path(kind, &start) else {
            return;
        };
        if self.refused_by_job() {
            return;
        }
        let library = self.runtime.library.cur();
        let document = export::exported(
            self.session.open.document(),
            dialog.compound(),
            library,
            &bundled,
        );
        let manifest = document.graphs.manifest(library);
        self.status.clear(StatusFamily::Job);
        self.jobs.start_export(document, manifest, path, bundled);
    }

    /// Whether a job runs, which a command that would start one is refused for, and says so.
    fn refused_by_job(&mut self) -> bool {
        let Some(job) = self.jobs.status() else {
            return false;
        };
        let line = match job.kind {
            JobKind::Pack => "resources are being packed: wait for it to end, or cancel it",
            JobKind::Export => "an export is being written: wait for it to end",
            JobKind::Open => "an archive is being unpacked: wait for it to end, or cancel it",
        };
        self.status.warn(StatusFamily::Job, line.to_owned());
        true
    }

    /// Stop a pack or an open that runs or waits, and take down the word a command it refused left.
    fn cancel_job(&mut self) {
        self.jobs.cancel_running();
        self.session.awaited.take_if(|awaited| !awaited.is_quit());
        self.status.clear(StatusFamily::Job);
    }

    /// Take in the job that ended.
    fn land_job(&mut self, commands: &mut Commands<UiAction>) {
        let Some(result) = self.jobs.poll() else {
            return;
        };
        self.status.clear(StatusFamily::Job);
        match result {
            JobResult::Cancelled => {}
            JobResult::Packed(Ok(copies)) => {
                let library = self.runtime.library.cur();
                let edits = pack::repointed(self.session.open.document(), library, &copies)
                    .into_iter()
                    .map(|repointed| match repointed {
                        Repointed::Input { graph, port, value } => {
                            let to = Binding::Const(value);
                            DocumentRequest::edit(graph, GraphIntent::set_input(port, to))
                        }
                        Repointed::Interface { compound, to } => {
                            DocumentRequest::Compound(CompoundIntent::SetInterface {
                                id: compound,
                                to,
                            })
                        }
                    });
                self.session.apply_edits(edits, library, &mut self.requests);
            }
            JobResult::Packed(Err(error)) => self
                .status
                .error(StatusFamily::Job, ErrorChain::new(&error).to_string()),
            JobResult::Exported(Ok(report)) => {
                if let Some(line) = report.missing_line("exported") {
                    self.status.warn(StatusFamily::Job, line);
                    self.stay_open();
                } else if let Some(awaited) = &mut self.session.awaited
                    && awaited.is_quit()
                {
                    awaited.step = AwaitedStep::Close;
                    land(AppCommand::Land, commands);
                }
            }
            JobResult::Exported(Err(error)) => {
                self.status
                    .error(StatusFamily::Job, ErrorChain::new(&error).to_string());
                self.stay_open();
            }
            JobResult::Opened {
                path,
                loaded: Err(error),
            } => {
                self.session.awaited = None;
                self.open_failed(&path, &error);
            }
            JobResult::Opened {
                path,
                loaded: Ok(loaded),
            } => {
                let awaited = self.session.awaited.as_mut();
                let step = &mut awaited.expect("what drops an open stops its job").step;
                let &mut AwaitedStep::Unpack { remember } = step else {
                    unreachable!("what takes the place of an open stops its job: {step:?}");
                };
                *step = AwaitedStep::Adopt(Box::new(Unpacked {
                    path,
                    loaded: *loaded,
                    remember,
                }));
                land(AppCommand::Land, commands);
            }
        }
    }

    /// Drop a quit that waited, as the window shows what became of the export.
    fn stay_open(&mut self) {
        self.session.awaited.take_if(|awaited| awaited.is_quit());
    }

    /// Go on with what waited for a file job that ended, unless another took its place while the open
    /// edit handed over what is typed. The guard asks again where the document took an edit since it was
    /// asked, or a dialog of it is up, as a save that found the file changed raises.
    fn go_on(&mut self) {
        let Some(awaited) = self.session.awaited.take() else {
            return;
        };
        let Awaited {
            step,
            content_revision,
            dont_ask_again,
        } = awaited;
        let transition = match step {
            AwaitedStep::Adopt(unpacked) => PendingTransition::Adopt(unpacked),
            AwaitedStep::Close => PendingTransition::Quit,
            AwaitedStep::Unpack { .. } | AwaitedStep::Export => {
                self.session.awaited = Some(Awaited {
                    step,
                    content_revision,
                    dont_ask_again,
                });
                return;
            }
        };
        let given_up = content_revision == self.session.open.content_revision();
        if given_up && self.session.dialog.is_none() {
            self.perform(Waiting {
                transition,
                dont_ask_again,
            });
        } else {
            self.guard_discard(transition);
        }
    }

    /// Pick a picture's file, add the node that loads it to the main graph, show it in the viewer
    /// and bring the node into view.
    fn open_image(&mut self, commands: &mut Commands<UiAction>) {
        let library = self.runtime.library.cur();
        let extensions = ImageLoader::extensions(library);
        let start = DialogStart::beside(self.session.open.path());
        let Some(path) = self.dialogs.existing_file(&extensions, &start) else {
            return;
        };
        let Some(loader) = ImageLoader::of(library, &path) else {
            let refused = format!("no node loads {}", path.display());
            self.status.error(StatusFamily::Edit, refused);
            return;
        };
        let file = match path_pick::fs_path(path) {
            Ok(file) => file,
            Err(error) => {
                self.status
                    .error(StatusFamily::Edit, ErrorChain::new(&error).to_string());
                return;
            }
        };
        self.status.clear(StatusFamily::Edit);
        let graph = GraphId::Main;
        let node_id = NodeId::unique();
        let mut plan = Plan::default();
        // The framing below decides where it shows.
        plan.graph(graph, loader.intents(node_id, Vec2::ZERO, file));
        self.session.apply_edits(
            [DocumentRequest::Plan { graph, plan }],
            library,
            &mut self.requests,
        );
        self.look(ProgramId::from(node_id));
        commands.send(UiAction::Canvas {
            graph,
            action: CanvasAction::Frame(ViewFraming::Fit),
        });
    }

    /// Pick a path for a constant and apply what the dialog answered as an edit, after authoring.
    fn pick_path(&mut self, pick: PathPick) {
        let open = &self.session.open;
        if !open
            .document()
            .holds_tab(TabRef::Graph(pick.target.graph()))
        {
            return;
        }
        let library = self.runtime.library.cur();
        let value = match path_pick::ask(&pick, open, library, &mut self.dialogs) {
            Ok(Some(value)) => value,
            Ok(None) => return,
            Err(error) => {
                self.status
                    .error(StatusFamily::Edit, ErrorChain::new(&error).to_string());
                return;
            }
        };
        self.status.clear(StatusFamily::Edit);
        if let Some(edit) = pick.target.set(value, &open.document().graphs, library) {
            self.session
                .apply_edits([edit], library, &mut self.requests);
        }
    }

    /// Replace the document with an empty one, on the workspace a new document starts on.
    fn new_document(&mut self) {
        self.adopt_document(OpenDocument::new_document());
        self.remember_document_path();
    }

    /// Swap in `open` and reset every piece of state derived from the document it replaces.
    ///
    /// A fresh [`Session`] drops the undo history (Cmd-Z would otherwise replay intents that no
    /// longer match the live tree) and gesture state. The pictures are `App`'s and what the
    /// last run said the runtime's, and each goes here: node ids are persisted, so a document opened
    /// again would otherwise show them on nodes that have not run.
    ///
    /// The worker's disk cache repoints to the new document's store, a note about the
    /// replaced document is cleared, and the new document owes a run. Its followers update from
    /// the library last, as one undo entry of its own.
    fn adopt_document(&mut self, open: OpenDocument) {
        // The unsaved work was saved or given up.
        if let Some(recovery) = &mut self.recovery {
            recovery.remove();
        }
        self.replace_session(open);
    }

    fn replace_session(&mut self, open: OpenDocument) {
        // A pack's copies are the old document's, and an open was to take its place. An export is
        // written from a document of its own, and how it ended stays in a note.
        self.jobs.cancel_running();
        if self.session.awaited.as_ref().is_some_and(Awaited::is_quit) {
            // Its word that the editor will close.
            self.status.clear(StatusFamily::Job);
        }
        self.previews.clear();
        self.runtime.swap_document(open.path());
        // One assignment, so no window holds fresh panes over a stale graph's gesture state.
        self.session = Session::new(open);
        self.status.document_replaced();
        self.follow_library();
    }

    /// Open the file at `path` in place of the open document, on this frame, or once its job is
    /// done where an archive has files to unpack. One that does not load leaves the open document
    /// as it is and says so.
    fn load_document(&mut self, path: PathBuf, remember: Remember, dont_ask_again: bool) {
        let loaded = match document::decode(&path) {
            Ok(decoded) if decoded.needs_unpack(&path) => {
                self.status.clear(StatusFamily::Job);
                self.await_job(AwaitedStep::Unpack { remember }, dont_ask_again);
                self.jobs.open(path, decoded);
                return;
            }
            Ok(decoded) => decoded.into_loaded(&path, &JobProgress::default()),
            Err(error) => Err(error),
        };
        match loaded {
            Ok(loaded) => {
                self.adopt_unpacked(Unpacked {
                    path,
                    loaded,
                    remember,
                });
                self.went_through(dont_ask_again);
            }
            Err(error) => {
                self.open_failed(&path, &error);
            }
        }
    }

    /// Make the file `unpacked` the open document, consistent with the library as it is now, which may
    /// have moved while it waited.
    fn adopt_unpacked(&mut self, unpacked: Unpacked) {
        let Unpacked {
            path,
            loaded,
            remember,
        } = unpacked;
        let library = self.runtime.library.cur();
        self.adopt_loaded(OpenDocument::from_loaded(path, loaded, library), remember);
    }

    /// Make `loaded` the open document, and say what the load changed.
    fn adopt_loaded(&mut self, loaded: LoadedDocument, remember: Remember) {
        let LoadedDocument { open, report } = loaded;
        self.adopt_document(open);
        match remember {
            Remember::AsLast => self.remember_document_path(),
            Remember::AsRecent => self.note_recent(),
        }
        report.report(&mut self.status);
    }

    /// The file at `path` did not load, for `error`. It leaves the recent documents, so File stops
    /// offering it, and is no longer the last one, so no launch fails on it again. Returns the line it
    /// writes.
    fn open_failed(&mut self, path: &Path, error: &DocumentLoadError) -> String {
        let line = format!("load failed: {}", ErrorChain::new(error));
        self.status.error(StatusFamily::Document, line.clone());
        self.preferences.cur_mut().recent.forget(path);
        // The open document's own file is still where a save goes.
        if self.session.open.path() != Some(path) {
            self.preferences
                .cur_mut()
                .document_path
                .take_if(|last| last.as_path() == path);
        }
        line
    }

    /// Cmd+S: overwrite the current file in the form it has, else Save As. One that changed since
    /// it was opened is asked about first. `then` is what the save is for.
    fn save_cur(&mut self, then: Option<Waiting>) {
        match self.session.open.path().map(Path::to_path_buf) {
            Some(path) => self.save_document(&path, Overwrite::IfUnchanged, then),
            None => self.save_document_as(then),
        }
    }

    /// Cmd+Shift+S / "Save As…": always prompt for a destination, whose file type names the
    /// format, plain or compressed, the open project's first; a new document's is plain. `then` is what
    /// the save is for.
    fn save_document_as(&mut self, then: Option<Waiting>) {
        let own = self.session.open.on_disk();
        let kind = SavedFile::project(own.map_or(DocumentFormat::Ron, |own| own.format));
        let start = own.map_or_else(
            || DialogStart::default().named(kind.file_name(UNTITLED)),
            |own| DialogStart::at(&own.path),
        );
        if let Some(path) = self.dialogs.save_path(kind, &start) {
            self.save_document(&path, Overwrite::Always, then);
        }
    }

    /// Copy each file the document reads into its resources folder, beside its file, off the frame;
    /// [`Self::land_job`] points the paths there as one edit. An untitled document has no folder
    /// until it is saved.
    fn pack_resources(&mut self) {
        let Some(path) = self.session.open.path().map(Path::to_path_buf) else {
            self.status.warn(
                StatusFamily::Document,
                "save the document first: its resources go beside its file".to_owned(),
            );
            return;
        };
        if self.refused_by_job() {
            return;
        }
        let root = resources::folder(&path);
        let library = self.runtime.library.cur();
        let sources = pack::sources(self.session.open.document(), library, &root);
        self.status.clear(StatusFamily::Job);
        if !sources.is_empty() {
            self.jobs.start_pack(sources, root);
        }
    }

    /// Write the document to `path` and adopt it as the save target. Save As moves the document, so
    /// the worker's disk cache repoints to the new location's store, the old one staying, and a pack
    /// into the old location's folder stops.
    ///
    /// `then` goes on once the document is written with all it holds. One that lacks a bundled file
    /// stays open under its warning, as does one that was not written; a conflict takes `then` along.
    fn save_document(&mut self, path: &Path, overwrite: Overwrite, then: Option<Waiting>) {
        let from = self.session.open.path().map(Path::to_path_buf);
        match self.session.open.save_to(
            self.runtime.library.cur(),
            path,
            self.preferences.cur().saved_paths(),
            overwrite,
        ) {
            Ok(report) => {
                self.runtime.set_document_cache(self.session.open.path());
                self.remember_document_path();
                self.status.clear(StatusFamily::Document);
                let moved = from.as_deref() != self.session.open.path();
                let stopped = (moved && self.jobs.cancel(JobKind::Pack)).then(|| {
                    "the pack stopped, as the document moved: pack its resources again".to_owned()
                });
                let missing = report.missing_line("saved");
                let whole = missing.is_none();
                self.warn_lines(StatusFamily::Document, [missing, stopped]);
                if let Some(waiting) = then.filter(|_| whole) {
                    self.perform(waiting);
                }
            }
            Err(DocumentSaveError::ChangedOnDisk { path }) => {
                self.session.dialog = Some(DocumentDialog::Conflict(ConflictPrompt { path, then }));
            }
            Err(err) => self.status.error(
                StatusFamily::Document,
                format!("save failed: {}", ErrorChain::new(&err)),
            ),
        }
    }

    /// Mirror the open document's active path into the preferences after a successful transition,
    /// and put it first among the recent documents.
    fn remember_document_path(&mut self) {
        self.note_recent();
        self.preferences.cur_mut().document_path = self.session.open.path().map(Path::to_path_buf);
    }

    fn note_recent(&mut self) {
        if let Some(path) = self.session.open.path() {
            self.preferences.cur_mut().recent.note(path);
        }
    }

    /// Carry a changed choice to what depends on it and persist it, as each update ends, past
    /// everything that edits one, so no edit has to report itself and none can forget to. Allocates
    /// only on a change. Refused: a clone per frame; a setter per field.
    fn sync_preferences(&mut self) {
        if !self.preferences.has_changed() {
            return;
        }
        let cur = self.preferences.cur();
        self.runtime.set_ml_model_paths(&cur.ml_models);
        self.runtime.set_memory_headroom(cur.memory_headroom);
        self.save_preferences();
    }

    /// Persist the preferences, surfacing a failed write as a note. The next change tries a
    /// failed one again, and an unchanged frame writes nothing.
    fn save_preferences(&mut self) {
        match self.preferences.save() {
            Ok(Saved::File) => self.status.clear(StatusFamily::Preferences),
            // The session keeps them: a failed load's report stays up.
            Ok(Saved::Memory) => {}
            Err(err) => self
                .status
                .error(StatusFamily::Preferences, ErrorChain::new(&err).to_string()),
        }
    }

    fn pick_ml_model(&mut self, kind: MlModelKind) {
        let start = DialogStart::beside(kind.path(&self.preferences.cur().ml_models));
        if let Some(path) = self.dialogs.existing_file(&["onnx"], &start) {
            let path = Some(path);
            self.preferences
                .cur_mut()
                .set(PreferenceEdit::MlModel { kind, path });
        }
    }

    /// Write `compound`'s definition and those it places into the library file that holds it, then
    /// record each as last shared at what the file now holds. A failure names itself on the status
    /// bar and writes nothing.
    fn publish(&mut self, compound: CompoundId) {
        let open = &self.session.open;
        let outcome = publish::publish(
            Publish {
                shared: self.library_scan.library(),
                compound,
                document: open.document(),
                open: open.canonical_path(),
            },
            self.runtime.library.cur(),
        );
        match outcome {
            Ok(Published {
                digests,
                report,
                repairs,
            }) => {
                self.status.clear(StatusFamily::Publish);
                let repaired = (repairs > 0)
                    .then(|| format!("the publish made {repairs} repair(s) to the library file"));
                let lines = [report.missing_line("published"), repaired];
                self.warn_lines(StatusFamily::Publish, lines);
                let synced = digests.into_iter().map(|(id, library)| {
                    DocumentRequest::Compound(CompoundIntent::Synced { id, library })
                });
                self.session
                    .apply_edits(synced, self.runtime.library.cur(), &mut self.requests);
                self.library_scan.rescan();
            }
            Err(PublishError::Unlisted(why)) => {
                self.status.warn(StatusFamily::Publish, why.to_string());
            }
            Err(error) => {
                self.status
                    .error(StatusFamily::Publish, ErrorChain::new(&error).to_string());
                // The file is not the one the scan read.
                if matches!(error, PublishError::Moved { .. } | PublishError::Load(_)) {
                    self.library_scan.rescan();
                }
            }
        }
    }

    /// Warn of each of `lines`, in one note; of none, nothing.
    fn warn_lines<const N: usize>(&mut self, family: StatusFamily, lines: [Option<String>; N]) {
        let lines: Vec<String> = lines.into_iter().flatten().collect();
        if !lines.is_empty() {
            self.status.warn(family, lines.join("; "));
        }
    }

    /// Show `program_id` in the viewer that follows, then run what it takes.
    fn look(&mut self, program_id: ProgramId) {
        self.session.apply_edits(
            [DocumentRequest::Navigate(Navigation::ViewNode(program_id))],
            self.runtime.library.cur(),
            &mut self.requests,
        );
        self.run(RunCommand::Ask(RunAsk::View(program_id)));
    }

    /// Hand `command` to the runtime and report its outcome. A run supersedes the last one's failure,
    /// and a cache command the last cache command's; the ids were read frames ago, so a node may be
    /// gone, which the runtime answers as nothing to run.
    fn run(&mut self, command: RunCommand) {
        let document = self.session.open.document();
        let shown = |program_id| self.previews.holds(program_id);
        let (family, outcome) = match command {
            RunCommand::Ask(ask) => {
                let mode = self.preferences.cur().run_mode;
                let outcome = self.runtime.ask(document, shown, mode, ask);
                // What the last run left stands until the picture lands, as under a refresh.
                if matches!(ask, RunAsk::View(_)) {
                    return;
                }
                (StatusFamily::Run, outcome)
            }
            RunCommand::EvictCache(addr) => (
                StatusFamily::Cache,
                self.runtime.evict_cache(document, addr),
            ),
            RunCommand::FlushCache(addr) => (
                StatusFamily::Cache,
                self.runtime.flush_cache(document, addr),
            ),
            RunCommand::Cancel => {
                return self.runtime.cancel_run(self.preferences.cur().run_mode);
            }
            RunCommand::StopEvents => return self.runtime.stop_event_loop(),
        };
        match outcome {
            Ok(()) => self.status.clear(family),
            Err(error) => self
                .status
                .error(family, ErrorChain::new(&error).to_string()),
        }
    }

    /// In On Change, bring the previews and a running event loop up to the document where a run asked
    /// for did not. The refresh an earlier edit started stops first, so the last edit's is the one
    /// that finishes; a run the person asked for goes on, and the refresh waits behind it. What the
    /// last run left stands until the refresh lands, so a failure does not blink at each step of a
    /// slider.
    fn refresh(&mut self) {
        if self.preferences.cur().run_mode == RunMode::OnChange {
            let shown = |program_id| self.previews.holds(program_id);
            self.runtime.refresh(self.session.open.document(), shown);
        }
    }

    /// Take in what the host and the worker queued.
    fn sweep(&mut self, window: &Window, commands: &mut Commands<UiAction>) {
        self.track_window_state(window);
        self.memory_sampler.refresh(window.now());

        // Everything derived from the run and the document is swept here, once a frame. These
        // caches outlive the scene on purpose (a closed tab must resolve its port centers the frame
        // it comes back), so only the document knows an entry is dead; a node id is never reused. A
        // new cache gets a line here, not a third call site.
        //
        // A node deleted later in the frame is swept next frame; nothing reads a dead entry
        // meanwhile, as geometry is reached through a `NodeCtx` that resolves only live nodes.
        let news = self.runtime.sync(&mut self.status);
        let document = self.session.open.document();
        // A value queues before the landing, so a conversion of an older publish of its node finds
        // itself superseded.
        self.previews.take(news, document);
        self.previews.land(&mut self.assets);
        self.previews.reconcile(document);
        self.checker
            .refill(&mut self.assets, self.themes.settled(window));
        let (session, mut stage) = self.staged(window, commands);
        session.open_update(&mut stage);
        self.land_job(commands);
        if let Some(saved) = self.view_capture.poll() {
            self.report_view(saved);
        }
        self.library_scan
            .follow(self.preferences.cur().library_folder.as_deref());
        if self.library_scan.poll() {
            self.report_library_scan();
            self.follow_library();
        }
    }

    /// Name each library file the last scan could not load, and each bundled file it could not
    /// unpack: logged, and counted in a note, which a scan with none clears.
    fn report_library_scan(&mut self) {
        let problems = self.library_scan.library().problems();
        for problem in problems {
            tracing::warn!(target: "darkroom::library", "{}", ErrorChain::new(problem));
        }
        match shared_library::problems_line(problems) {
            None => self.status.clear(StatusFamily::LibraryScan),
            Some(line) => self.status.warn(StatusFamily::LibraryScan, line),
        }
    }

    /// Update each compound that follows the library from the library as last scanned, where the
    /// library's copy moved and this one is as it last synced, as one undo entry, and say so.
    fn follow_library(&mut self) {
        let open = &self.session.open;
        let updates = self
            .library_scan
            .library()
            .follower_updates(open.document(), open.canonical_path());
        let ids: Vec<CompoundId> = updates.iter().map(|update| update.id).collect();
        let updates: Vec<DocumentRequest> = updates
            .into_iter()
            .map(|update| DocumentRequest::Compound(CompoundIntent::Update(Box::new(update))))
            .collect();
        self.status.clear(StatusFamily::Follow);
        if updates.is_empty() {
            return;
        }
        self.session
            .apply_edits(updates, self.runtime.library.cur(), &mut self.requests);
        // One the document refused is named by the edit's own line.
        let (library, open) = (self.library_scan.library(), &self.session.open);
        let count = ids
            .iter()
            .filter(|&&id| {
                let Listing::One(entry) = library.listing(id, open.canonical_path()) else {
                    return false;
                };
                let synced = &open.document().sides[&id].marks.synced;
                synced.as_ref().map(|synced| synced.library.whole) == Some(entry.digest)
            })
            .count();
        if count > 0 {
            self.status.warn(
                StatusFamily::Follow,
                format!("updated {count} followed compound(s) from the library"),
            );
        }
    }

    /// Say how a copy or a save of the view's image ended.
    fn report_view(&mut self, ended: Result<(), ViewCaptureError>) {
        match ended {
            Ok(()) => self.status.clear(StatusFamily::View),
            Err(error) => self
                .status
                .error(StatusFamily::View, ErrorChain::new(&error).to_string()),
        }
    }

    /// Record the window, under [`Self::window_settings`].
    fn show(&self, ui: &mut Ui) {
        ui.on_close_request(|()| UiAction::App(AppCommand::Quit));
        // Ahead of the session, so a menu open when one comes up is gone from its frame.
        self.record_over(ui);
        // While nodes are computing, wake ten times a second so the running node's elapsed-so-far
        // timer ticks; a long node emits no progress events.
        if self.runtime.record().activity().run.is_some() {
            ui.request_repaint_after(Duration::from_millis(100));
        }
        let recovery_due = self
            .recovery
            .as_ref()
            .and_then(|recovery| recovery.due(&self.session.open, ui.now()));
        if let Some(due) = recovery_due {
            ui.request_repaint_after(due);
        }
        if let Some(due) = self.status.next_leave(ui.now()) {
            ui.request_repaint_after(due);
        }

        let theme = ui.theme_part::<Theme>();
        self.session.record(
            ui,
            self.ctx(&theme),
            WindowParts {
                preferences: self.preferences.cur(),
                status: &self.status,
                process_memory: self.memory_sampler.bytes(),
                over_picture: &self.themes.get(ColorScheme::Dark).own,
                checker: self.checker.tile(),
            },
        );
    }

    pub(crate) const fn open_document(&self) -> &OpenDocument {
        &self.session.open
    }

    pub(crate) const fn status(&self) -> &StatusLog {
        &self.status
    }

    pub(crate) const fn worker_record(&self) -> &WorkerRecord {
        self.runtime.record()
    }

    pub(crate) const fn runs_asked(&self) -> u64 {
        self.runtime.runs_asked()
    }

    /// Whether each run asked for so far has ended, was cancelled or had nothing to run.
    pub(crate) const fn runs_are_over(&self) -> bool {
        self.runtime.runs_are_over()
    }

    /// Whether a preview converts, a job or an image's save runs or the library is scanned: work on
    /// a thread of its own, which wakes the window when its result lands. A graph's run is no part
    /// of it, as [`Self::runs_are_over`] tells one.
    pub(crate) fn is_busy(&self) -> bool {
        self.previews.in_flight()
            || self.jobs.status().is_some()
            || self.view_capture.is_saving()
            || self.library_scan.is_scanning()
    }

    pub(crate) const fn library(&self) -> &Library {
        self.runtime.library.cur()
    }

    /// Open `path` for a driver, as File ▸ Open does, with what `unsaved` says for unsaved edits
    /// in place of the prompt. A file that does not load leaves the open document as it was.
    pub(crate) fn open_driven(
        &mut self,
        path: &Path,
        unsaved: UnsavedEdits,
    ) -> Result<(), DrivenOpenError> {
        debug_assert!(path.is_absolute(), "{}", path.display());
        self.check_unsaved(unsaved)?;
        // On the frame, an archive's unpack included: the caller waits, and is owed whether it opened.
        match OpenDocument::load(path.to_path_buf(), self.runtime.library.cur()) {
            Ok(loaded) => {
                self.adopt_loaded(loaded, Remember::AsLast);
                Ok(())
            }
            Err(error) => {
                let line = self.open_failed(path, &error);
                Err(DrivenOpenError::NotOpened {
                    path: path.to_path_buf(),
                    line,
                })
            }
        }
    }

    /// Start a new document for a driver, as File ▸ New does, with what `unsaved` says for
    /// unsaved edits.
    pub(crate) fn new_driven(&mut self, unsaved: UnsavedEdits) -> Result<(), DrivenOpenError> {
        self.check_unsaved(unsaved)?;
        self.new_document();
        Ok(())
    }

    fn check_unsaved(&self, unsaved: UnsavedEdits) -> Result<(), DrivenOpenError> {
        if unsaved == UnsavedEdits::Refuse && self.session.open.is_dirty() {
            Err(DrivenOpenError::Unsaved {
                document: self.session.open.path().map(Path::to_path_buf),
            })
        } else {
            Ok(())
        }
    }

    pub(crate) const fn dialogs_mut(&mut self) -> &mut Dialogs {
        &mut self.dialogs
    }
}

fn wake_of(waker: Waker) -> Wake {
    Arc::new(move || waker.wake())
}

/// This session's recovery copy, and the ones crashed sessions left to offer. A folder that
/// cannot be used leaves the session without one, and a copy that does not read is not offered:
/// `status` says so, and the log names each.
fn open_recovery(
    inputs: Option<&RecoveryInputs>,
    wake: &Wake,
    status: &mut StatusLog,
) -> (Option<Recovery>, Vec<LeftBehind>) {
    let Some(RecoveryInputs {
        folder,
        left: left_copies,
    }) = inputs
    else {
        return (None, Vec::new());
    };
    match Recovery::open(folder, Arc::clone(wake)) {
        Ok(OpenedRecovery {
            recovery,
            left,
            unread,
        }) => {
            for copy in &unread {
                tracing::warn!(target: "darkroom::recovery", "{}", ErrorChain::new(copy));
            }
            let folder = folder.display();
            match unread.len() {
                0 => {}
                1 => status.warn(
                    StatusFamily::Recovery,
                    format!("1 recovery copy in {folder} was not read"),
                ),
                count => status.warn(
                    StatusFamily::Recovery,
                    format!("{count} recovery copies in {folder} were not read"),
                ),
            }
            let left = match left_copies {
                LeftCopies::Offer => left,
                // Their claims go with them, and the files stay.
                LeftCopies::Leave => Vec::new(),
            };
            (Some(recovery), left)
        }
        Err(error) => {
            status.error(
                StatusFamily::Recovery,
                format!(
                    "unsaved work has no recovery copy in this session: {}",
                    ErrorChain::new(&error)
                ),
            );
            (None, Vec::new())
        }
    }
}

/// Do `command`, of what comes from outside the window, once the open edit handed over what is typed
/// in it, which may be of the document `command` replaces.
fn land(command: AppCommand, commands: &mut Commands<UiAction>) {
    commands.commit_edit();
    commands.send(UiAction::App(command));
}

impl palantir::App for App {
    type Action = UiAction;

    fn update(
        &mut self,
        window: &Window,
        actions: vec::Drain<'_, UiAction>,
        commands: &mut Commands<UiAction>,
    ) {
        self.sweep(window, commands);
        if let Some(path) = self.handed_over.take() {
            land(AppCommand::OpenAt(path), commands);
        }
        for action in actions {
            let (session, mut stage) = self.staged(window, commands);
            session.answer(action, &mut stage);
            self.run_commands(commands);
        }
        self.run_commands(commands);
        let (session, mut stage) = self.staged(window, commands);
        session.settle(&mut stage);
        self.run_commands(commands);
        // Every edit of the update has owed by here, so one refresh answers them all.
        self.refresh();

        self.sync_preferences();
        // Past every command that may park one, so each counts from the frame that shows it first.
        self.status
            .age(window.now(), notes::are_held(window, &self.status));
        if self.quitting.is_raised() {
            commands.close_window(MAIN_WINDOW);
        } else {
            self.tick_recovery(window.now());
        }
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        self.show(frame.begin(self.window_settings()));
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::Arc;

    use palantir::{Assets, Waker};
    use scenarium::{CompiledGraph, WorkerMessage};

    use crate::core::document::Document;

    use crate::core::io::preferences::run_mode::RunMode;
    use crate::core::worker_record::WorkerRecord;
    use crate::gui::app::{App, LaunchInputs};
    use crate::gui::state::preview_store::PreviewStore;

    impl App {
        pub(crate) const fn run_mode(&self) -> RunMode {
            self.preferences.cur().run_mode
        }

        /// The open document, to edit between frames.
        pub(crate) fn document_mut(&mut self) -> &mut Document {
            self.session.open.document_mut()
        }

        /// The run's state, for a test that takes in a run as the worker reports one.
        pub(crate) const fn worker_record_mut(&mut self) -> &mut WorkerRecord {
            self.runtime.record_mut()
        }

        pub(crate) const fn previews(&self) -> &PreviewStore {
            &self.previews
        }

        /// The pictures, for a test that publishes a value as a run does.
        pub(crate) const fn previews_mut(&mut self) -> &mut PreviewStore {
            &mut self.previews
        }

        /// Ask for a run of the sinks of `compiled`, a program of a test's own funcs.
        pub(crate) fn run_program(&mut self, compiled: Arc<CompiledGraph>) {
            self.runtime.run_program(compiled, WorkerMessage::RunSinks);
        }

        /// An app launched with [`LaunchInputs::offscreen`], for a test that drives it frame by
        /// frame.
        pub(crate) fn offscreen(assets: Assets, waker: Waker) -> Self {
            Self::new(assets, waker, LaunchInputs::offscreen())
        }
    }
}

#[cfg(test)]
mod tests;
