use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::ErrorChain;
use palantir::{RecordPass, Ui, UiPreferences};
use scenarium::Binding;
use scenarium::CompoundId;
use scenarium::ConstValue;
use scenarium::FileMode;
use scenarium::Library;

use crate::core::edit::compound_intent::CompoundIntent;
use crate::core::edit::document_request::DocumentRequest;
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::port_edit::PortEdit;
use crate::core::edit::replace_plan::ReplacePlan;
use crate::core::io::document;
use crate::core::io::document::document_format::DocumentFormat;
use crate::core::io::document::error::{DocumentLoadError, DocumentSaveError};
use crate::core::io::document::file_job::{FileJobs, JobKind, JobProgress, JobResult};
use crate::core::io::document::resources::pack::Repointed;
use crate::core::io::document::resources::{self, pack};
use crate::core::io::export;
use crate::core::io::preferences::preferences_store::{OpenedPreferences, PreferencesStore, Saved};
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::io::preferences::{Preferences, WindowState};
use crate::core::open_document::{Loaded, OpenDocument, Overwrite};
use crate::core::recovery::{LeftBehind, OpenedRecovery, Recovery};
use crate::core::runtime_host::RuntimeHost;
use crate::core::shared_library::publish::{self, Publish, PublishError, Published};
use crate::core::shared_library::scanner::LibraryScanner;
use crate::core::shared_library::{self, Listing};
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::wake::Wake;
use crate::gui::MAIN_WINDOW;
use crate::gui::app::conflict_dialog::{ConflictPrompt, Waiting};
use crate::gui::app::discard_dialog::{
    DiscardChoice, DiscardOutcome, DiscardPrompt, PendingTransition,
};
use crate::gui::app::document_dialog::{DialogStep, DocumentAnswer, DocumentDialog};
use crate::gui::app::error::DrivenOpenError;
use crate::gui::app::error::NonUnicodePath;
use crate::gui::app::export_dialog::ExportDialog;
use crate::gui::app::opening::{Opening, Remember, Unpacked};
use crate::gui::app::quit_flag::QuitFlag;
use crate::gui::app::recover_dialog::{RecoverPrompt, RecoverStep};
use crate::gui::app::replace_dialog::ReplaceDialog;
use crate::gui::app::session::Session;
use crate::gui::app::view_capture::{CaptureTarget, ViewCapture};
use crate::gui::dialogs::{DialogFallback, Dialogs, SavedFile};
use crate::gui::frame::app_command::{
    AppCommand, FileCommand, MlModelKind, PathPick, PathPickTarget, RunCommand, ViewCommand,
};
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::frame::window_parts::{StatusInputs, WindowParts};
use crate::gui::path_type::PathType;
use crate::gui::state::memory_sampler::MemorySampler;
use crate::gui::state::run_state::{RunFeed, RunState};
use crate::gui::theme::themes::Themes;

mod confirm_dialog;
mod conflict_dialog;
mod discard_dialog;
mod document_dialog;
pub(crate) mod error;
mod export_dialog;
mod opening;
pub(crate) mod quit_flag;
mod recover_dialog;
mod replace_dialog;
pub(crate) mod screenshot_ask;
pub(crate) mod session;
pub(crate) mod view_capture;

/// The editor shell: it owns the open document and the runtime services evaluating it, and lends
/// the document to the [`Session`] that authors each frame, plus preferences, dialogs, theme and
/// exit policy. `record` runs once per pass: the first drains external queues, and each runs
/// `Session::open_pass` and `Session::record`.
#[derive(Debug)]
pub(crate) struct App {
    /// Replaced as a unit when a different file is opened, as neither outlives the other.
    session: Session,
    /// The func library, the evaluation worker, and the status log they report into.
    runtime: RuntimeHost,
    /// The last completed run's per-node state, keyed by `NodeId`: status, log lines, and the
    /// values previews and viewers read. `App` is its only writer; lent through [`AppCtx`].
    run_state: RunState,
    /// The pack, export or unpack that runs off the frame.
    jobs: FileJobs,
    /// The library folder's shared compounds, scanned off the frame; lent through [`AppCtx`].
    library_scan: LibraryScanner,
    /// The outcome log behind the status bar's sticky slot. On `App` rather than the runtime as
    /// most of what reports here is not the runtime's: file outcomes, load repairs, preferences
    /// failures and the startup restore.
    status: StatusLog,
    /// The theme in each scheme; a frame reads the one `Ui` shows.
    themes: Themes,
    /// A quit asked, which closes the window as the pass ends.
    quitting: QuitFlag,
    /// Persisted session state. A form edits it in place and [`Self::sync_preferences`] finds the
    /// change.
    preferences: Preferences,
    /// The copy last handed to the store, which [`Self::sync_preferences`] compares with.
    synced_preferences: Preferences,
    /// The copy the store last took, or loaded: what a save's changes are told by. Behind
    /// [`Self::synced_preferences`] while a save failed, so the next one still brings its changes.
    saved_preferences: Preferences,
    /// Where [`Self::preferences`] persist: [`PreferencesStore::Memory`] when the file existed
    /// but could not be read or set aside, so the file stays as it is.
    preferences_store: PreferencesStore,
    /// The copy of the unsaved work; `None` in a driven session, and where its folder cannot be
    /// used. Taken as the session ends, so nothing writes one after.
    recovery: Option<Recovery>,
    /// What crashed sessions left, asked about while no dialog of the document is up. Not the
    /// document's: a person who opens their file from the desktop after a crash is still asked.
    recover: Option<RecoverPrompt>,
    /// Where path picks are answered: native dialogs, or a driver script.
    dialogs: Dialogs,
    /// The image of the window a View command waits on; a second command replaces the first.
    capture: Option<ViewCapture>,
    /// Throttled sampler behind the status bar's `Memory` clause. On `App` as it measures the
    /// process; [`MemorySampler::sample`] refreshes at most once per interval, so a second record
    /// pass repeats the first one's reading.
    memory_sampler: MemorySampler,
    /// The frame's request queue, lent to [`Session::input`] and [`Session::record`] and drained of
    /// its app tier once the pass is over. A field only so the allocation is reused.
    requests: Requests,
}

/// Whether a transition went through: a cancelled picker and a file that does not load drop it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transition {
    Done,
    /// The open waits for its archive to unpack, as [`Session::opening`] says.
    Started,
    Dropped,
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
    /// The folder of the recovery copies; `None` for a driven session, which neither reads nor
    /// writes a person's.
    pub(crate) recovery: Option<PathBuf>,
    /// Where path picks are answered.
    pub(crate) dialogs: Dialogs,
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
        }
    }
}

impl App {
    /// Build the app before the first frame: open the startup document (the `launch` one, else the
    /// preferred), assemble runtime services, and push the resolved palantir theme onto `Ui`. A
    /// document restore failure degrades to an empty document and is kept in the status log.
    ///
    /// Handed to [`palantir::WinitHost::run`], which calls it once the `Ui` and host handle exist;
    /// the driver calls it over its own host.
    pub(crate) fn new(ui: &mut Ui, launch: LaunchInputs) -> Self {
        let LaunchInputs {
            preferences:
                OpenedPreferences {
                    preferences,
                    store: preferences_store,
                    failure,
                },
            document,
            recovery,
            dialogs,
        } = launch;
        let waker = ui.waker();
        let wake: Wake = Arc::new(move || waker.wake());
        // `preferences` is loaded in `run` before the window exists, so its saved geometry sizes
        // the window.
        let mut status = StatusLog::default();
        if let Some(failure) = &failure {
            failure.report(&mut status);
        }
        let run_state = RunState::new(Arc::clone(&wake));
        let library_scan = LibraryScanner::new(Arc::clone(&wake));
        let jobs = FileJobs::new(Arc::clone(&wake));
        let runtime = RuntimeHost::new(wake, &preferences.ml_models, preferences.memory_headroom);
        let (recovery, left) = open_recovery(recovery.as_deref());
        let mut app = Self {
            session: Session::new(OpenDocument::new_document()),
            runtime,
            run_state,
            library_scan,
            jobs,
            status,
            themes: Themes::new(),
            quitting: QuitFlag::default(),
            synced_preferences: preferences.clone(),
            saved_preferences: preferences.clone(),
            preferences,
            preferences_store,
            recovery,
            recover: RecoverPrompt::new(left),
            dialogs,
            capture: None,
            memory_sampler: MemorySampler::default(),
            requests: Requests::default(),
        };
        // The document the launch opened owes a run, as one a later open adopts does.
        app.requests.owe_run();
        // Onto the Ui before frame 1, so palantir's own widgets paint right, in the scheme the
        // preferences pick, and the first frame is at the remembered size.
        app.themes.install(ui);
        ui.set_preferences(UiPreferences {
            scheme: app.preferences.color_scheme,
            ..ui.preferences()
        });
        ui.set_user_scale(app.preferences.interface_size.user_scale());
        app.open_at_launch(document);
        app
    }

    /// Open the file the command line named, its `argument`, else the last document where the
    /// preferences reopen it.
    ///
    /// A named file that fails to load leaves the new document open rather than falling back to the
    /// last one, which would read as the file having loaded.
    fn open_at_launch(&mut self, argument: Option<PathBuf>) {
        let Some(argument) = argument else {
            if self.preferences.load_last_document
                && let Some(last) = self.preferences.document_path.clone()
            {
                self.load_document(last, Remember::AsLast);
            }
            return;
        };
        // Made absolute up front: a relative argument is against the shell's working directory,
        // which the file dialogs' anchor and the worker's disk cache outlive. One that cannot be
        // made absolute does not load, as memory holds every path absolute.
        match document::absolute_path(&argument) {
            Ok(path) => {
                self.load_document(path, Remember::AsRecent);
            }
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
    /// as running one needs all of `self`. An edit that landed takes a warning about an earlier
    /// one down, asked before each command, as an undo run here lands one and queues its own.
    fn run_commands(&mut self) {
        loop {
            if self.requests.take_edit_landed() {
                self.status.succeeded(StatusFamily::Edit);
            }
            let Some(command) = self.requests.pop_app() else {
                break;
            };
            self.run_command(command);
        }
    }

    /// Run a command the frame raised, once the pass is over: each needs `&mut App`, a blocking
    /// dialog, or both. Only an edit can strand the canvas's cached geometry, and it owes that on
    /// the requests.
    fn run_command(&mut self, command: AppCommand) {
        match command {
            // Both replace the open document, so they clear the
            // unsaved-changes guard before doing anything.
            AppCommand::File(FileCommand::New) => self.guard_discard(PendingTransition::New),
            AppCommand::File(FileCommand::Open) => {
                self.guard_discard(PendingTransition::OpenPicked);
            }
            AppCommand::OpenAt(path) => self.open_document_at(path),
            AppCommand::File(FileCommand::Save) => self.save_cur(),
            AppCommand::File(FileCommand::SaveAs) => self.save_document_as(),
            AppCommand::File(FileCommand::PackResources) => self.pack_resources(),
            AppCommand::File(FileCommand::CancelJob) => self.cancel_job(),
            // A run the person asks for is what they look at next, so a warning about an edit
            // makes room for its outcome.
            AppCommand::Run(run) => {
                self.status.succeeded(StatusFamily::Edit);
                self.run(run);
            }
            AppCommand::PickMlModel(kind) => self.pick_ml_model(kind),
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
                if let Some(folder) = self.dialogs.dir() {
                    self.preferences.library_folder = Some(folder);
                }
            }
            AppCommand::PickPath(pick) => self.pick_path(pick),
            AppCommand::View(ViewCommand::CopyImage) => {
                self.capture = Some(ViewCapture::new(CaptureTarget::Clipboard));
            }
            AppCommand::View(ViewCommand::ConvertFull {
                program_id,
                max_dim,
            }) => {
                self.run_state
                    .previews_mut()
                    .convert_full(program_id, max_dim);
            }
            AppCommand::View(ViewCommand::SaveImage) => {
                if let Some(path) = self.dialogs.save_path(SavedFile::PNG, None) {
                    self.capture = Some(ViewCapture::new(CaptureTarget::Png(path)));
                }
            }
            AppCommand::Pane { graph, ask } => self.session.ask_pane(graph, ask),
            AppCommand::Undo => self.session.undo(&mut self.requests),
            AppCommand::Redo => self.session.redo(&mut self.requests),
            AppCommand::Quit => self.guard_discard(PendingTransition::Quit),
            AppCommand::SetRunMode(mode) => self.preferences.run_mode = mode,
            AppCommand::Warn(line) => self.status.warn(StatusFamily::Edit, line),
        }
    }

    /// Mirror the window's geometry into the preferences, in memory only, so a save on quit
    /// writes it. A maximized window's is the one it returns to.
    fn track_window_state(&mut self, ui: &Ui) {
        let geom = ui.window_geometry();
        self.preferences.window = Some(WindowState {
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

    /// Raised once the editor quits; a driver keeps a clone, which outlives the app.
    pub(crate) const fn quit_flag(&self) -> &QuitFlag {
        &self.quitting
    }

    /// Whether a destructive transition has to prompt: unsaved changes and the confirm
    /// preference both hold.
    const fn needs_discard_confirmation(&self) -> bool {
        self.session.open.is_dirty() && self.preferences.confirm_unsaved_changes
    }

    /// Carry out `transition`, or raise the unsaved-changes prompt first when the document holds
    /// edits worth protecting. Every path that would discard the open document routes through here.
    fn guard_discard(&mut self, transition: PendingTransition) {
        if self.needs_discard_confirmation() {
            self.prompt_discard(transition);
        } else {
            self.perform(transition);
        }
    }

    /// Ask about the unsaved edits before `transition`, in place of any dialog that is up.
    fn prompt_discard(&mut self, transition: PendingTransition) {
        self.session.dialog = Some(DocumentDialog::Discard(DiscardPrompt { transition }));
    }

    /// Run a transition the guard cleared, and say whether it went through. `OpenPicked` picks its
    /// file here, after the prompt.
    fn perform(&mut self, transition: PendingTransition) -> Transition {
        match transition {
            PendingTransition::Quit => {
                self.quit();
                Transition::Done
            }
            PendingTransition::New => {
                self.new_document();
                Transition::Done
            }
            PendingTransition::OpenPicked => self.load_picked_document(),
            PendingTransition::OpenAt(path) => self.load_document(path, Remember::AsLast),
            PendingTransition::Adopt(unpacked) => {
                let Unpacked {
                    path,
                    loaded,
                    remember,
                } = *unpacked;
                // Consistent with the library as it is now, which may have moved under the prompt.
                let library = self.runtime.library.cur();
                self.adopt_loaded(OpenDocument::from_loaded(path, loaded, library), remember);
                Transition::Done
            }
        }
    }

    /// Run `waiting`'s transition, the way cleared by the person's answer.
    fn carry_on(&mut self, waiting: Waiting) {
        let Waiting {
            transition,
            dont_ask_again,
        } = waiting;
        match self.perform(transition) {
            Transition::Done if dont_ask_again => self.preferences.confirm_unsaved_changes = false,
            Transition::Started => {
                let opening = self.session.opening.as_mut();
                opening.expect("a started open waits").dont_ask_again = dont_ask_again;
            }
            Transition::Done | Transition::Dropped => {}
        }
    }

    /// Open `path`, prompting first if the open document has unsaved edits. The entry point for a
    /// document the desktop hands over through [`crate::platform::route_opened_documents`].
    pub(crate) fn open_document_at(&mut self, path: PathBuf) {
        self.guard_discard(PendingTransition::OpenAt(path));
    }

    /// The window's close button, which asks what File ▸ Quit does. The window never closes by
    /// itself: a quit closes it, whichever way it was asked.
    fn answer_close_request(&mut self, ui: &mut Ui) {
        if ui.close_requested() {
            ui.keep_open();
            self.guard_discard(PendingTransition::Quit);
        }
    }

    /// The session ends, its unsaved work saved or given up: no launch offers it, and no later
    /// frame writes it.
    fn end_recovery(&mut self) {
        if let Some(mut recovery) = self.recovery.take() {
            recovery.remove();
        }
    }

    /// Open what `left` holds in place of the open document, unsaved as it was.
    fn restore(&mut self, left: LeftBehind) {
        let recovery = self
            .recovery
            .as_mut()
            .expect("a copy was found by this session's recovery");
        let contents = recovery.restore(left);
        let Loaded { open, report } = OpenDocument::restored(contents, self.runtime.library.cur());
        self.replace_session(open);
        self.remember_document_path();
        report.report(&mut self.status);
    }

    /// Apply the prompt's answer. The transition waits for the save it asked for: one that was
    /// cancelled or failed drops it, and a conflict takes it along.
    fn apply_discard_outcome(&mut self, transition: PendingTransition, outcome: DiscardOutcome) {
        let DiscardOutcome {
            choice,
            dont_ask_again,
        } = outcome;
        let waiting = Waiting {
            transition,
            dont_ask_again,
        };
        match choice {
            DiscardChoice::Cancel => {}
            DiscardChoice::Discard => self.carry_on(waiting),
            DiscardChoice::Save => {
                self.save_cur();
                if let Some(DocumentDialog::Conflict(conflict)) = &mut self.session.dialog {
                    conflict.then = Some(waiting);
                } else {
                    self.carry_on_if_saved(Some(waiting));
                }
            }
        }
    }

    /// What a save was for goes on once it left nothing unsaved.
    fn carry_on_if_saved(&mut self, then: Option<Waiting>) {
        if let Some(waiting) = then
            && !self.session.open.is_dirty()
        {
            self.carry_on(waiting);
        }
    }

    /// The dialog that is up, the document's ahead of the question about a crashed session, and
    /// what its answer asks for. It leaves its place before the answer acts, so one that replaces
    /// the document leaves none behind.
    fn record_dialog(&mut self, ui: &mut Ui) {
        if let Some(dialog) = self.session.dialog.take() {
            let path = self.session.open.path();
            let file_name = path.and_then(Path::file_name).and_then(OsStr::to_str);
            match dialog.record(ui, self.themes.shown(ui), file_name) {
                DialogStep::Up(dialog) => {
                    self.session.dialog = Some(dialog);
                    return;
                }
                DialogStep::Answered(answer) => self.apply_answer(answer),
            }
        } else if let Some(prompt) = self.recover.take() {
            match prompt.record(ui, self.themes.shown(ui)) {
                RecoverStep::Up(prompt) => {
                    self.recover = Some(prompt);
                    return;
                }
                RecoverStep::Later => {}
                RecoverStep::Restore(left) => self.restore(left),
            }
        } else {
            return;
        }
        // The answer raised another, as a save that found the file changed, or uncovered the
        // question about a crash: it shows next frame.
        if self.asks() {
            ui.request_repaint();
        }
    }

    /// Whether a dialog is up.
    const fn asks(&self) -> bool {
        self.session.dialog.is_some() || self.recover.is_some()
    }

    fn apply_answer(&mut self, answer: DocumentAnswer) {
        match answer {
            DocumentAnswer::Dismissed => {}
            DocumentAnswer::Discard {
                transition,
                outcome,
            } => self.apply_discard_outcome(transition, outcome),
            DocumentAnswer::Overwrite(ConflictPrompt { path, then }) => {
                self.save_document(&path, Overwrite::Always);
                self.carry_on_if_saved(then);
            }
            DocumentAnswer::SaveAs(ConflictPrompt { path: _, then }) => {
                self.save_document_as();
                self.carry_on_if_saved(then);
            }
            DocumentAnswer::Export(dialog) => self.export(&dialog),
            DocumentAnswer::Replace(plan) => self.session.apply_edit(
                plan.graph,
                plan.intent(),
                self.runtime.library.cur(),
                &mut self.requests,
            ),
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
        let Some(path) = self.dialogs.save_path(kind, None) else {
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
        self.status.succeeded(StatusFamily::Job);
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

    /// Stop a pack or an open that runs, and take down the word a command it refused left.
    fn cancel_job(&mut self) {
        for kind in [JobKind::Pack, JobKind::Open] {
            self.jobs.cancel(kind);
        }
        self.status.succeeded(StatusFamily::Job);
    }

    /// Take in the job that ended.
    fn land_job(&mut self) {
        let Some(result) = self.jobs.poll() else {
            return;
        };
        self.status.succeeded(StatusFamily::Job);
        match result {
            JobResult::Cancelled => self.session.opening = None,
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
                }
            }
            JobResult::Exported(Err(error)) => self
                .status
                .error(StatusFamily::Job, ErrorChain::new(&error).to_string()),
            JobResult::Opened { path, loaded } => self.land_open(path, loaded),
        }
    }

    /// The archive at `path` is unpacked: open it in place of the document that stood meanwhile. The
    /// guard asks again where that one took an edit since the open was asked, or a dialog of it is
    /// up, as a save that found the file changed raises.
    fn land_open(
        &mut self,
        path: PathBuf,
        loaded: Result<Box<document::Loaded>, DocumentLoadError>,
    ) {
        let Opening {
            remember,
            content_revision,
            dont_ask_again,
        } = self
            .session
            .opening
            .take()
            .expect("a document that was replaced cancelled its open");
        let loaded = match loaded {
            Ok(loaded) => *loaded,
            Err(error) => return self.open_failed(&path, &error),
        };
        let transition = PendingTransition::Adopt(Box::new(Unpacked {
            path,
            loaded,
            remember,
        }));
        let given_up = content_revision == self.session.open.content_revision();
        if given_up && self.session.dialog.is_none() {
            self.carry_on(Waiting {
                transition,
                dont_ask_again,
            });
        } else {
            self.guard_discard(transition);
        }
    }

    /// Open a file dialog for a path constant and apply what it answered as an edit, after
    /// authoring.
    fn pick_path(&mut self, pick: PathPick) {
        let extensions: Vec<&str> = pick
            .path_type
            .extensions(self.runtime.library.cur())
            .iter()
            .map(String::as_str)
            .collect();
        let picked = match pick.path_type {
            PathType::Dir => self.dialogs.dir().map(fs_path),
            PathType::File { mode, .. } => match mode {
                FileMode::Open => self.dialogs.existing_file(&extensions).map(fs_path),
                FileMode::OpenMany => self.dialogs.existing_files(&extensions).map(fs_paths),
                FileMode::Save => self.dialogs.new_file(&extensions).map(fs_path),
            },
        };
        let value = match picked {
            None => return,
            Some(Ok(value)) => value,
            Some(Err(error)) => {
                self.status
                    .error(StatusFamily::Edit, ErrorChain::new(&error).to_string());
                return;
            }
        };
        self.status.succeeded(StatusFamily::Edit);
        let library = self.runtime.library.cur();
        let edit = match pick.target {
            PathPickTarget::Input { graph, port } => {
                DocumentRequest::edit(graph, GraphIntent::set_input(port, Binding::Const(value)))
            }
            PathPickTarget::InterfaceDefault { compound, port } => {
                let graphs = &self.session.open.document().graphs;
                let Some(held) = graphs.compound(compound) else {
                    return;
                };
                let edit = PortEdit::Default {
                    port,
                    value: Some(value),
                };
                DocumentRequest::Compound(CompoundIntent::SetInterface {
                    id: compound,
                    to: Box::new(edit.apply(&held.decl.interface, library)),
                })
            }
        };
        self.session
            .apply_edits([edit], library, &mut self.requests);
    }

    /// Prompt for a project file and load it: the [`PendingTransition::OpenPicked`] body.
    fn load_picked_document(&mut self) -> Transition {
        match self.dialogs.project_open_path(self.session.open.path()) {
            Some(path) => self.load_document(path, Remember::AsLast),
            None => Transition::Dropped,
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
    /// longer match the live tree) and gesture state. The run projections are `App`'s, so they are
    /// cleared here: node ids are persisted, so reopening a document would otherwise reattach the
    /// previous session's statuses, logs and previews to nodes that have not run.
    /// [`RunState::clear`](crate::gui::state::run_state::RunState::clear) drops the
    /// document-derived half and leaves the worker-stream half (`compiled`, `activity`,
    /// `cache_ram_bytes`), as an in-flight run still reports against the program the worker
    /// acknowledged; the worker's `Cleared` acknowledgement resets that half.
    ///
    /// The worker's disk cache repoints to the new document's store, a status-bar failure about the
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
        // written from a document of its own.
        self.cancel_job();
        self.run_state.clear();
        self.runtime.swap_document(open.path());
        // One assignment, so no window holds fresh panes over a stale graph's gesture state.
        self.session = Session::new(open);
        self.requests.owe_run();
        self.status.document_replaced();
        self.follow_library();
    }

    /// Open the file at `path` in place of the open document, on this frame, or once its job is done
    /// where an archive has files to unpack. One that does not load, or that waits for another job,
    /// leaves the open document as it is and says so.
    fn load_document(&mut self, path: PathBuf, remember: Remember) -> Transition {
        let loaded = match document::decode(&path) {
            Ok(decoded) if decoded.needs_unpack(&path) => {
                if self.refused_by_job() {
                    return Transition::Dropped;
                }
                self.status.succeeded(StatusFamily::Job);
                self.session.opening = Some(Opening {
                    remember,
                    content_revision: self.session.open.content_revision(),
                    dont_ask_again: false,
                });
                self.jobs.start_open(path, decoded);
                return Transition::Started;
            }
            Ok(decoded) => decoded.into_loaded(&path, &JobProgress::default()),
            Err(error) => Err(error),
        };
        match loaded {
            Ok(loaded) => {
                let library = self.runtime.library.cur();
                self.adopt_loaded(OpenDocument::from_loaded(path, loaded, library), remember);
                Transition::Done
            }
            Err(error) => {
                self.open_failed(&path, &error);
                Transition::Dropped
            }
        }
    }

    /// Make `loaded` the open document, and say what the load changed.
    fn adopt_loaded(&mut self, loaded: Loaded, remember: Remember) {
        let Loaded { open, report } = loaded;
        self.adopt_document(open);
        match remember {
            Remember::AsLast => self.remember_document_path(),
            Remember::AsRecent => self.note_recent(),
        }
        report.report(&mut self.status);
    }

    /// The file at `path` did not load, for `error`. It leaves the recent documents, so File stops
    /// offering it, and is no longer the last one, so no launch fails on it again.
    fn open_failed(&mut self, path: &Path, error: &DocumentLoadError) {
        self.status.error(
            StatusFamily::Document,
            format!("load failed: {}", ErrorChain::new(error)),
        );
        self.preferences.recent.forget(path);
        // The open document's own file is still where a save goes.
        if self.session.open.path() != Some(path) {
            self.preferences
                .document_path
                .take_if(|last| last.as_path() == path);
        }
    }

    /// Cmd+S: overwrite the current file in the format its extension names, else Save As. One that
    /// changed since it was opened is asked about first.
    fn save_cur(&mut self) {
        match self.session.open.path().map(Path::to_path_buf) {
            Some(path) => self.save_document(&path, Overwrite::IfUnchanged),
            None => self.save_document_as(),
        }
    }

    /// Cmd+Shift+S / "Save As…": always prompt for a destination, whose file type names the
    /// format, plain or compressed, the open project's first; a new document's is plain.
    fn save_document_as(&mut self) {
        let cur = self.session.open.path();
        let format = cur
            .and_then(DocumentFormat::of_path)
            .unwrap_or(DocumentFormat::Ron);
        if let Some(path) = self.dialogs.save_path(SavedFile::project(format), cur) {
            self.save_document(&path, Overwrite::Always);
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
        self.status.succeeded(StatusFamily::Job);
        if !sources.is_empty() {
            self.jobs.start_pack(sources, root);
        }
    }

    /// Write the document to `path` and adopt it as the save target. Save As moves the document, so
    /// the worker's disk cache repoints to the new location's store, the old one staying, and a pack
    /// into the old location's folder stops.
    fn save_document(&mut self, path: &Path, overwrite: Overwrite) {
        let from = self.session.open.path().map(Path::to_path_buf);
        match self.session.open.save_to(
            self.runtime.library.cur(),
            path,
            self.preferences.saved_paths(),
            overwrite,
        ) {
            Ok(report) => {
                self.runtime.set_document_cache(self.session.open.path());
                self.remember_document_path();
                self.status.succeeded(StatusFamily::Document);
                let moved = from.as_deref() != self.session.open.path();
                let stopped = (moved && self.jobs.cancel(JobKind::Pack)).then(|| {
                    "the pack stopped, as the document moved: pack its resources again".to_owned()
                });
                let lines = [report.missing_line("saved"), stopped];
                if lines.iter().any(Option::is_some) {
                    let lines: Vec<String> = lines.into_iter().flatten().collect();
                    self.status.warn(StatusFamily::Document, lines.join("; "));
                }
            }
            Err(DocumentSaveError::ChangedOnDisk { path }) => {
                self.session.dialog = Some(DocumentDialog::Conflict(ConflictPrompt {
                    path,
                    then: None,
                }));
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
        self.preferences.document_path = self.session.open.path().map(Path::to_path_buf);
    }

    fn note_recent(&mut self) {
        if let Some(path) = self.session.open.path() {
            self.preferences.recent.note(path);
        }
    }

    /// Carry a changed choice to what depends on it and persist it, once each pass past everything
    /// that edits one. Edits come in place, so no surface reports one and none can forget to.
    /// Allocates only on a change. Refused: a clone per frame; a setter per field, against
    /// palantir's bound widgets.
    fn sync_preferences(&mut self) {
        if self.preferences.same_choices(&self.synced_preferences) {
            return;
        }
        self.runtime.set_ml_model_paths(&self.preferences.ml_models);
        self.runtime
            .set_memory_headroom(self.preferences.memory_headroom);
        self.save_preferences();
    }

    /// Persist the preferences, surfacing a failed write in the status bar. The next change tries a
    /// failed one again, and an unchanged frame writes nothing.
    fn save_preferences(&mut self) {
        let store = &self.preferences_store;
        match store.save(&self.saved_preferences, &self.preferences) {
            Ok(saved) => {
                self.saved_preferences.clone_from(&self.preferences);
                // A memory store keeps them in the session: a failed load's report stays up.
                if saved == Saved::File {
                    self.status.succeeded(StatusFamily::Preferences);
                }
            }
            Err(err) => self
                .status
                .error(StatusFamily::Preferences, ErrorChain::new(&err).to_string()),
        }
        self.synced_preferences.clone_from(&self.preferences);
    }

    fn pick_ml_model(&mut self, kind: MlModelKind) {
        if let Some(path) = self.dialogs.existing_file(&["onnx"]) {
            *kind.path_mut(&mut self.preferences.ml_models) = Some(path);
        }
    }

    /// Write `compound`'s definition and those it places into the library file that holds it, then
    /// record each as last shared at what the file now holds. A failure names itself on the status
    /// bar and writes nothing.
    fn publish(&mut self, compound: CompoundId) {
        let library = self.library_scan.library();
        let open = &self.session.open;
        let listed = match library.listing(compound, open.canonical_path()) {
            Listing::One(entry) => Ok(entry),
            Listing::Absent => Err("the library lists no definition of this compound"),
            Listing::OpenFile => Err("the library's file is this one, which a save writes"),
            Listing::Several => Err("the library lists several versions of this compound"),
            Listing::Outdated => Err("the library is being read again; publish once it has been"),
        };
        let entry = match listed {
            Ok(entry) => entry,
            Err(why) => {
                self.status.warn(StatusFamily::Publish, why.to_string());
                return;
            }
        };
        let outcome = publish::publish(
            Publish {
                shared: library,
                entry,
                document: open.document(),
            },
            self.runtime.library.cur(),
        );
        match outcome {
            Ok(Published { digests, report }) => {
                self.status.succeeded(StatusFamily::Publish);
                if let Some(line) = report.missing_line("published") {
                    self.status.warn(StatusFamily::Publish, line);
                }
                let synced = digests.into_iter().map(|(id, library)| {
                    DocumentRequest::Compound(CompoundIntent::Synced { id, library })
                });
                self.session
                    .apply_edits(synced, self.runtime.library.cur(), &mut self.requests);
                self.library_scan.rescan();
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

    /// Hand `command` to the runtime and report its outcome. A run supersedes the last one's failure,
    /// and a cache command the last cache command's; the ids were read frames ago, so a node may be gone, which the runtime
    /// answers as nothing to run.
    fn run(&mut self, command: RunCommand) {
        let document = self.session.open.document();
        let graphs = &document.graphs;
        let shown = |program_id| self.run_state.previews().holds(program_id);
        let family = match command {
            RunCommand::EvictCache(_) | RunCommand::FlushCache(_) => StatusFamily::Cache,
            RunCommand::Once
            | RunCommand::Previews
            | RunCommand::Node(_)
            | RunCommand::StartEvents
            | RunCommand::Cancel
            | RunCommand::StopEvents => StatusFamily::Run,
        };
        let outcome = match command {
            RunCommand::Once => {
                self.runtime.run_once(document, shown);
                Ok(())
            }
            RunCommand::Previews => {
                self.runtime.run_previews(document, shown);
                Ok(())
            }
            RunCommand::Node(program_id) => self.runtime.run_node(document, shown, program_id),
            RunCommand::EvictCache(addr) => self.runtime.evict_cache(graphs, addr),
            RunCommand::FlushCache(addr) => self.runtime.flush_cache(graphs, addr),
            RunCommand::StartEvents => {
                self.runtime.start_event_loop(document, shown);
                Ok(())
            }
            RunCommand::Cancel => {
                self.runtime.cancel_run();
                return;
            }
            RunCommand::StopEvents => {
                self.runtime.stop_event_loop();
                return;
            }
        };
        match outcome {
            Ok(()) => self.status.succeeded(family),
            Err(error) => self
                .status
                .error(family, ErrorChain::new(&error).to_string()),
        }
    }

    /// Run the previews' cones once a document opened or an edit changed what a run reads, in On
    /// Change. The refresh an earlier edit started stops first, so the last edit's is the one that
    /// finishes; a run the person asked for goes on, and the refresh waits behind it. The worker
    /// tells the two apart, as the editor hears of a run only after it started. In Manual the run
    /// stays owed, so turning Run on Change on shows what changed meanwhile.
    fn spend_run(&mut self) {
        if self.preferences.run_mode != RunMode::OnChange || !self.requests.take_run() {
            return;
        }
        self.runtime.cancel_refresh();
        self.run(RunCommand::Previews);
    }

    /// Take in what the host and the worker queued, for this pass's record to read.
    fn sweep(&mut self, ui: &Ui) {
        self.track_window_state(ui);

        // Everything derived from the run and the document is swept here, once a frame. These
        // caches outlive the scene on purpose (a closed tab must resolve its port centers the frame
        // it comes back), so only the document knows an entry is dead; a node id is never reused. A
        // new cache gets a line here, not a third call site.
        //
        // A node deleted later in the frame is swept next frame; nothing reads a dead entry
        // meanwhile, as geometry is reached through a `NodeCtx` that resolves only live nodes.
        self.run_state.sync(
            RunFeed {
                runtime: &mut self.runtime,
                status: &mut self.status,
            },
            ui,
            self.session.open.document(),
        );
        self.session.reconcile_caches();
        self.land_job();
        self.library_scan
            .follow(self.preferences.library_folder.as_deref());
        if self.library_scan.poll() {
            self.report_library_scan();
            self.follow_library();
        }
    }

    /// Name each library file the last scan could not load, and each bundled file it could not
    /// unpack: logged, and counted on the status bar, which a scan with none clears.
    fn report_library_scan(&mut self) {
        let problems = self.library_scan.library().problems();
        for problem in problems {
            tracing::warn!(target: "darkroom::library", "{}", ErrorChain::new(problem));
        }
        match shared_library::problems_line(problems) {
            None => self.status.succeeded(StatusFamily::LibraryScan),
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
        self.status.succeeded(StatusFamily::Follow);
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
                let synced = &open.document().sides[&id].synced;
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

    /// Hand the image that landed this frame to the capture that asked for it.
    fn deliver_capture(&mut self, ui: &Ui) {
        let Some(landed) = self.capture.as_ref().and_then(|capture| capture.landed(ui)) else {
            return;
        };
        let capture = self
            .capture
            .take()
            .expect("the capture its image landed for");
        match capture.deliver(landed, &ui.clipboard()) {
            Ok(()) => self.status.succeeded(StatusFamily::View),
            Err(error) => self
                .status
                .error(StatusFamily::View, ErrorChain::new(&error).to_string()),
        }
    }
}

/// This session's recovery copy in `folder`, and the ones crashed sessions left there. A folder that
/// cannot be used leaves the session without one, which the log says.
fn open_recovery(folder: Option<&Path>) -> (Option<Recovery>, Vec<LeftBehind>) {
    match folder.map(Recovery::open).transpose() {
        Ok(Some(OpenedRecovery { recovery, left })) => (Some(recovery), left),
        Ok(None) => (None, Vec::new()),
        Err(error) => {
            tracing::warn!(
                target: "darkroom::recovery",
                error = %ErrorChain::new(&error),
                "unsaved work has no recovery copy in this session"
            );
            (None, Vec::new())
        }
    }
}

fn fs_path(path: PathBuf) -> Result<ConstValue, NonUnicodePath> {
    unicode(path).map(ConstValue::FsPath)
}

/// Several picked paths as an `FsPaths` input value — refused whole when any
/// one of them is not Unicode, since a partial list is not what was picked.
fn fs_paths(paths: Vec<PathBuf>) -> Result<ConstValue, NonUnicodePath> {
    paths
        .into_iter()
        .map(unicode)
        .collect::<Result<_, _>>()
        .map(ConstValue::FsPaths)
}

fn unicode(path: PathBuf) -> Result<String, NonUnicodePath> {
    path.into_os_string()
        .into_string()
        .map_err(|path| NonUnicodePath(PathBuf::from(path)))
}

impl palantir::App for App {
    fn record(&mut self, _win: palantir::WindowToken, ui: &mut Ui) {
        let pass = ui.record_pass();
        // The warmup's record reads what the sweeps set up too. The first frame's next pass sweeps
        // again, which costs a lookup per entry.
        if pass != RecordPass::Second {
            self.sweep(ui);
            self.run_commands();
        }
        if pass == RecordPass::First {
            self.deliver_capture(ui);
            self.answer_close_request(ui);
        }
        let ctx = AppCtx::new(
            self.themes.shown(ui),
            self.runtime.library.cur(),
            &self.run_state,
            self.library_scan.library(),
            self.preferences.run_mode,
            self.jobs.status(),
        );
        self.session.open_pass(
            ui,
            &mut Stage {
                ctx,
                out: &mut self.requests,
            },
        );

        self.run_commands();

        // Ahead of the session, so a menu open when the dialog comes up closes before it
        // records, with no second pass. A close request raises one above, a file handed over between
        // frames.
        let asked = self.asks();
        if asked {
            self.record_dialog(ui);
            self.run_commands();
        }
        // While nodes are computing, wake ten times a second so the running node's elapsed-so-far
        // timer ticks; a long node emits no progress events.
        if self.run_state.activity().is_executing() {
            ui.request_repaint_after(Duration::from_millis(100));
        }

        // The frame's read-only world, composed once; everything below derives its context from it.
        let ctx = AppCtx::new(
            self.themes.shown(ui),
            self.runtime.library.cur(),
            &self.run_state,
            self.library_scan.library(),
            self.preferences.run_mode,
            self.jobs.status(),
        );
        self.session.record(
            ui,
            &mut Stage {
                ctx,
                out: &mut self.requests,
            },
            WindowParts {
                preferences: &mut self.preferences,
                status: StatusInputs {
                    message: self.status.cur(),
                    process_memory: self.memory_sampler.sample(ui.now()),
                },
            },
        );
        self.run_commands();
        // The Preferences tab edits the size in place; palantir takes a new one from the next
        // frame, and only a new one, as each re-rasterizes every glyph.
        let interface = self.preferences.interface_size.user_scale();
        if ui.user_scale() != interface {
            ui.set_user_scale(interface);
        }
        // The scheme pick too, which palantir adopts at the next frame's start, darkroom's own
        // widgets with it, as they read the scheme `Ui` shows.
        let scheme = self.preferences.color_scheme;
        if ui.preferences().scheme != scheme {
            ui.set_preferences(UiPreferences {
                scheme,
                ..ui.preferences()
            });
        }
        // A dialog the commands above raised records here, and a menu that recorded before it
        // costs a second pass.
        if !asked {
            self.record_dialog(ui);
            self.run_commands();
        }
        // Palantir runs frames until the image lands, and `deliver_capture` hands it over.
        if let Some(capture) = &mut self.capture {
            capture.ask(ui);
        }
        // The app's one relayout request, past both tiers and the dialog: everything that can
        // strand `CanvasGeometry`'s cross-frame caches has owed by here.
        self.requests.spend_relayout(ui);
        // Every edit of the frame has owed by here too, so one run answers them all.
        self.spend_run();

        self.sync_preferences();
        if self.quitting.is_raised() {
            ui.close_window(MAIN_WINDOW);
        } else if let Some(recovery) = &mut self.recovery
            && let Some(due) =
                recovery.tick(&self.session.open, self.runtime.library.cur(), ui.now())
        {
            ui.request_repaint_after(due);
        }
    }

    /// A preview converts on its thread and a job runs on its own, each of which wakes the window
    /// when its result lands.
    fn is_busy(&self) -> bool {
        self.run_state.previews().in_flight()
            || self.jobs.status().is_some()
            || self.library_scan.is_scanning()
    }
}

/// What the driver reads of the app between frames, and the dialogs it answers.
impl App {
    pub(crate) const fn open_document(&self) -> &OpenDocument {
        &self.session.open
    }

    pub(crate) const fn status(&self) -> &StatusLog {
        &self.status
    }

    pub(crate) const fn run_state(&self) -> &RunState {
        &self.run_state
    }

    pub(crate) const fn runs_asked(&self) -> u64 {
        self.runtime.runs_asked()
    }

    /// Whether each run asked for so far has ended, was cancelled or had nothing to run.
    pub(crate) const fn runs_are_over(&self) -> bool {
        self.run_state.runs_over() == self.runtime.runs_asked()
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
                self.open_failed(path, &error);
                Err(DrivenOpenError::NotOpened {
                    path: path.to_path_buf(),
                    status: self.status.cur().map(|message| message.line.to_string()),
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

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::Arc;

    use palantir::Ui;
    use scenarium::CompiledGraph;

    use crate::core::document::Document;
    use crate::core::io::preferences::run_mode::RunMode;
    use crate::gui::app::{App, LaunchInputs};
    use crate::gui::state::run_state::RunState;

    impl App {
        pub(crate) const fn run_mode(&self) -> RunMode {
            self.preferences.run_mode
        }

        /// The open document, to edit between frames.
        pub(crate) fn document_mut(&mut self) -> &mut Document {
            self.session.open.document_mut()
        }

        /// The run's state, for a test that publishes a value as a run does.
        pub(crate) const fn run_state_mut(&mut self) -> &mut RunState {
            &mut self.run_state
        }

        /// Ask for a run of the sinks of `compiled`, a program of a test's own funcs.
        pub(crate) fn run_program(&mut self, compiled: Arc<CompiledGraph>) {
            self.runtime.run_program(compiled);
        }

        /// An app launched with [`LaunchInputs::offscreen`], for a test that drives it frame by
        /// frame.
        pub(crate) fn offscreen(ui: &mut Ui) -> Self {
            Self::new(ui, LaunchInputs::offscreen())
        }
    }
}

#[cfg(test)]
mod tests;
