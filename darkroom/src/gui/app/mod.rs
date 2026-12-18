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
use crate::core::edit::replace_plan::ReplacePlan;
use crate::core::io::document;
use crate::core::io::document::document_format::DocumentFormat;
use crate::core::io::document::resources;
use crate::core::io::document::saved_paths::SavedPaths;
use crate::core::io::export;
use crate::core::io::preferences::preferences_store::{
    OpenFailure, OpenedPreferences, PreferencesStore, Saved,
};
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::io::preferences::{Preferences, WindowState};
use crate::core::open_document::{Launched, Loaded, OpenDocument};
use crate::core::runtime_host::RuntimeHost;
use crate::core::shared_library;
use crate::core::shared_library::scanner::LibraryScanner;
use crate::core::status_log::{StatusFamily, StatusLog};
use crate::core::wake::Wake;
use crate::gui::MAIN_WINDOW;
use crate::gui::app::discard_dialog::{Answered, DiscardChoice, DiscardGuard, PendingTransition};
use crate::gui::app::error::DrivenOpenError;
use crate::gui::app::error::NonUnicodePath;
use crate::gui::app::export_dialog::{ExportChoice, ExportDialog};
use crate::gui::app::quit_flag::QuitFlag;
use crate::gui::app::replace_dialog::{ReplaceChoice, ReplaceDialog};
use crate::gui::app::session::Session;
use crate::gui::app::view_capture::{CaptureTarget, ViewCapture};
use crate::gui::dialogs::{Dialogs, SavedFile};
use crate::gui::frame::app_command::{
    AppCommand, EditCommand, FileCommand, MlModelKind, PathPick, RunCommand, ViewCommand,
};
use crate::gui::frame::app_ctx::AppCtx;
use crate::gui::frame::requests::Requests;
use crate::gui::frame::stage::Stage;
use crate::gui::frame::window_parts::{StatusInputs, WindowParts};
use crate::gui::path_type::PathType;
use crate::gui::state::memory_sampler::MemorySampler;
use crate::gui::state::run_state::{RunFeed, RunState};
use crate::gui::theme::themes::Themes;

mod discard_dialog;
pub(crate) mod error;
mod export_dialog;
pub(crate) mod quit_flag;
mod replace_dialog;
pub(crate) mod screenshot_ask;
pub(crate) mod session;
pub(crate) mod view_capture;

/// The editor shell: it owns the open document and the runtime services
/// evaluating it, and lends the document to the [`Session`] that authors each
/// frame. `App` also owns preferences, dialogs, theme, and exit policy.
/// `record` runs for each pass: the first drains external queues and runs `Session::input`, the
/// others run `Session::settle`, and each runs `Session::record`.
#[derive(Debug)]
pub(crate) struct App {
    /// The document being edited and the UI showing it — replaced as a unit
    /// when a different file is opened, since neither outlives the other.
    session: Session,
    /// The func library, the evaluation worker, and the status log they
    /// report into — everything the document is executed against.
    runtime: RuntimeHost,
    /// The last completed run's per-node state, keyed by the document's `NodeId`s: execution
    /// status, log lines, and the values preview cards and viewers read. Owned here because `App`
    /// is its only writer, as the worker is drained; lent to the frame through [`AppCtx`]. Off the
    /// serialized state.
    run_state: RunState,
    /// The library folder's shared compounds, scanned off the frame; lent to the frame through
    /// [`AppCtx`].
    library_scan: LibraryScanner,
    /// The user-facing outcome log behind the status bar's sticky slot.
    ///
    /// On `App` rather than inside the runtime because most of what reports here is not the
    /// runtime's: file load/save outcomes, load repairs, preferences failures and the startup
    /// document restore; only run outcomes come from the worker side.
    status: StatusLog,
    /// The theme in each scheme; a frame reads the one `Ui` shows.
    themes: Themes,
    /// A quit asked, which closes the window as the pass ends.
    quitting: QuitFlag,
    /// Persisted session state: the last document, the window, the viewer
    /// and model choices. A form edits it in place, and [`Self::sync_preferences`] finds the
    /// change, so the next launch reopens where the user left off.
    preferences: Preferences,
    /// The copy last handed to the store, which [`Self::sync_preferences`] compares with.
    saved_preferences: Preferences,
    /// Where [`Self::preferences`] persist: [`PreferencesStore::Memory`] when the file existed
    /// but could not be read or set aside, so the file stays as it is.
    preferences_store: PreferencesStore,
    /// Where path picks are answered: native dialogs, or a driver script.
    dialogs: Dialogs,
    /// The unsaved-changes prompt, and the transition it holds while it is up.
    discard: DiscardGuard,
    /// The export waiting on its dialog, while the dialog is up.
    export: Option<ExportDialog>,
    /// The replace waiting on its dialog, while the dialog is up.
    replace: Option<ReplaceDialog>,
    /// The image of the window a View command waits on; a second command replaces the first.
    capture: Option<ViewCapture>,
    /// Throttled sampler behind the status bar's `MEM` clause. On `App` rather than `Session`
    /// because it measures the process. Sampled where consumed, not in a sweep:
    /// [`MemorySampler::sample`] refreshes at most once per interval, so a second record pass
    /// repeats the first one's reading.
    memory_sampler: MemorySampler,
    /// The frame's request queue, lent to [`Session::input`] and [`Session::record`] and drained of
    /// its app tier here once the pass is over. On `App` because both levels drain it: the
    /// editor takes what the document owns, and what is left is ours. Carries no state between
    /// frames; a field only so the allocation is reused.
    requests: Requests,
}

/// What a driver's open does with unsaved edits, in place of the prompt a person answers.
/// `darkroom/AGENTS.md`, "The editor harness", "A project opens in place".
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
    /// Where path picks are answered.
    pub(crate) dialogs: Dialogs,
}

impl App {
    /// Build the app before the first frame: open the startup document — the `launch` document when
    /// the command line named one, else the preferred one — assemble runtime services, and push the
    /// resolved palantir theme onto `Ui`. Document restore failures degrade to an empty document
    /// and are retained in the shared status log rather than blocking launch.
    ///
    /// Handed to [`palantir::WinitHost::run`], which calls it once the
    /// `Ui` + host handle exist (before the first frame); the driver calls it over its own host.
    pub(crate) fn new(ui: &mut Ui, launch: LaunchInputs) -> Self {
        let LaunchInputs {
            preferences:
                OpenedPreferences {
                    preferences,
                    store: preferences_store,
                    failure,
                },
            document,
            dialogs,
        } = launch;
        let waker = ui.waker();
        let wake: Wake = Arc::new(move || waker.wake());
        // `preferences` is loaded in `run` before the window exists, so its saved geometry sizes
        // the window.
        let mut status = StatusLog::default();
        match failure {
            None => {}
            Some(OpenFailure::SetAside { failure, backup }) => status.warn(
                StatusFamily::Preferences,
                format!(
                    "{}; kept it as '{}' and started on the defaults",
                    ErrorChain::new(&failure),
                    backup.display()
                ),
            ),
            Some(OpenFailure::Kept { failure, set_aside }) => status.error(
                StatusFamily::Preferences,
                format!(
                    "{}; {}; this session's settings are not saved",
                    ErrorChain::new(&failure),
                    ErrorChain::new(&set_aside)
                ),
            ),
            Some(OpenFailure::Unreadable(failure)) => status.error(
                StatusFamily::Preferences,
                format!(
                    "{}; this session's settings are not saved",
                    ErrorChain::new(&failure)
                ),
            ),
        }
        let run_state = RunState::new(Arc::clone(&wake));
        let library_scan = LibraryScanner::new(Arc::clone(&wake));
        let mut runtime =
            RuntimeHost::new(wake, &preferences.ml_models, preferences.memory_headroom);
        let remembered = preferences
            .document_path
            .as_deref()
            .filter(|_| preferences.load_last_document);
        let Launched {
            open,
            forgot_remembered,
        } = OpenDocument::open_at_launch(document, remembered, &mut status, runtime.library.cur());
        runtime.set_document_cache(open.path());
        let mut app = Self {
            session: Session::new(open),
            runtime,
            run_state,
            library_scan,
            status,
            themes: Themes::new(),
            quitting: QuitFlag::default(),
            saved_preferences: preferences.clone(),
            preferences,
            preferences_store,
            dialogs,
            discard: DiscardGuard::default(),
            export: None,
            replace: None,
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
        // A document the launch opened is the newest of the recent ones, the command line's
        // included.
        if let Some(path) = app.session.open.path() {
            app.preferences.recent.note(path);
        }
        // A remembered document that failed to load is forgotten, and that is
        // persisted, so the next launch does not fail on it again.
        if forgot_remembered {
            if let Some(path) = app.preferences.document_path.take() {
                app.preferences.recent.forget(&path);
            }
            app.sync_preferences();
        }
        app
    }

    /// Run a command the frame raised, once the pass that raised it is over:
    /// every one needs `&mut App`, a blocking dialog, or both.
    ///
    /// Only an edit can strand the canvas's cached geometry, and it owes that on the requests: the
    /// rest touch state no canvas measures against.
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
            AppCommand::Run(run) => self.run(run),
            AppCommand::PickMlModel(kind) => self.pick_ml_model(kind),
            AppCommand::Publish { compound } => self.publish(compound),
            AppCommand::Export { compound } => {
                self.export = Some(ExportDialog::new(
                    self.session.open.document(),
                    compound,
                    self.runtime.library.cur(),
                ));
            }
            AppCommand::ProposeReplace {
                graph,
                node_id,
                with,
            } => {
                self.replace = ReplacePlan::propose(
                    self.session.open.document(),
                    graph,
                    self.runtime.library.cur(),
                    node_id,
                    *with,
                )
                .map(ReplaceDialog::new);
            }
            AppCommand::PickLibraryFolder => {
                if let Some(folder) = self.dialogs.dir() {
                    self.preferences.library_folder = Some(folder);
                }
            }
            AppCommand::Edit(EditCommand::PickInputPath(pick)) => {
                self.pick_input_path(pick);
            }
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

    /// Mirror the window's live geometry into the preferences, in memory only, so a save on quit
    /// writes it. Refreshed only while the window is floating: a maximized one keeps its last
    /// floating geometry, so un-maximizing on the next launch lands at the right size.
    fn track_window_state(&mut self, ui: &Ui) {
        let geom = ui.window_geometry();
        match &mut self.preferences.window {
            Some(w) => {
                w.maximized = geom.placement.maximized;
                if !geom.placement.maximized {
                    w.size = geom.inner_size;
                    w.physical_pos = geom.placement.physical_pos;
                }
            }
            None => {
                self.preferences.window = Some(WindowState {
                    size: geom.inner_size,
                    maximized: geom.placement.maximized,
                    physical_pos: geom.placement.physical_pos,
                });
            }
        }
    }

    /// Persist preferences (with the geometry [`Self::track_window_state`] mirrored) and close the
    /// window as this pass ends, which ends the host. Every explicit quit routes through here; the
    /// titlebar-X close saves in [`Self::handle_close_request`] instead.
    fn quit(&mut self) {
        self.save_preferences();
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
            self.discard.hold(transition);
        } else {
            self.perform(transition);
        }
    }

    /// Run a transition the guard cleared. `OpenPicked` picks its file here, after the prompt.
    fn perform(&mut self, transition: PendingTransition) {
        match transition {
            PendingTransition::Quit => self.quit(),
            PendingTransition::New => self.new_document(),
            PendingTransition::OpenPicked => self.load_picked_document(),
            // A failed load reports itself on the status line.
            PendingTransition::OpenAt(path) => {
                let _ = self.load_document(&path);
            }
        }
    }

    /// Open `path`, prompting first if the open document has unsaved edits. The entry point for a
    /// document the desktop hands over through [`crate::platform::route_opened_documents`].
    pub(crate) fn open_document_at(&mut self, path: PathBuf) {
        self.guard_discard(PendingTransition::OpenAt(path));
    }

    /// The titlebar X. The window stays open only while the prompt is up
    /// ([`DiscardGuard::record`] calls `keep_open`); with nothing to protect, the close proceeds.
    fn handle_close_request(&mut self, ui: &Ui) {
        if !ui.close_requested() {
            return;
        }

        self.save_preferences();
        if self.needs_discard_confirmation() {
            self.discard.hold(PendingTransition::Quit);
        }
    }

    /// Apply the prompt's answer: run the save it asked for, then let
    /// [`DiscardOutcome::resolve`](crate::gui::app::discard_dialog::DiscardOutcome::resolve)
    /// decide, against the dirty flag the save left, whether the transition goes through and
    /// whether the guard stays on.
    fn apply_discard_outcome(&mut self, answered: Answered) {
        let Answered {
            transition,
            outcome,
        } = answered;
        if outcome.choice == DiscardChoice::Save {
            self.save_cur();
        }
        let resolution = outcome.resolve(self.session.open.is_dirty());
        if resolution.silence_prompt {
            self.preferences.confirm_unsaved_changes = false;
        }
        if resolution.proceed {
            self.perform(transition);
        }
    }

    fn record_discard_prompt(&mut self, ui: &mut Ui) {
        let file_name = self
            .session
            .open
            .path()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str());
        let theme = self.themes.shown(ui);
        if let Some(answered) = self.discard.record(ui, theme, file_name) {
            self.apply_discard_outcome(answered);
        }
    }

    /// The export dialog while it is up, and the export it asked for: the file picked, then the
    /// library document written, bundling what the person ticked.
    fn record_export_dialog(&mut self, ui: &mut Ui) {
        let Some(dialog) = &mut self.export else {
            return;
        };
        match dialog.record(ui, self.themes.shown(ui)) {
            ExportChoice::Stay => return,
            ExportChoice::Cancel => {}
            ExportChoice::Export => {
                let bundled = dialog.bundled();
                let compound = dialog.compound();
                let kind = if bundled.is_empty() {
                    SavedFile::project(DocumentFormat::Ron)
                } else {
                    SavedFile::ARCHIVE
                };
                if let Some(path) = self.dialogs.save_path(kind, None) {
                    let library = self.runtime.library.cur();
                    let document =
                        export::exported(self.session.open.document(), compound, library, &bundled);
                    match document::save_bundling(&document, library, &path, &bundled) {
                        Ok(()) => self.status.succeeded(StatusFamily::Document),
                        Err(error) => self
                            .status
                            .error(StatusFamily::Document, ErrorChain::new(&error).to_string()),
                    }
                }
            }
        }
        self.export = None;
    }

    /// The Replace dialog while it is up, and the replace it confirmed.
    fn record_replace_dialog(&mut self, ui: &mut Ui) {
        let Some(dialog) = &self.replace else {
            return;
        };
        let choice = dialog.record(ui, self.themes.shown(ui));
        if choice == ReplaceChoice::Stay {
            return;
        }
        let dialog = self.replace.take().expect("the dialog is up");
        if choice == ReplaceChoice::Replace {
            let plan = dialog.into_plan();
            self.session.apply_edit(
                plan.graph,
                plan.intent(),
                self.runtime.library.cur(),
                &mut self.requests,
            );
        }
    }

    /// Open a file dialog for a node's path const input and, if the
    /// user makes a selection, apply the chosen paths as a `SetInput` edit. Runs after
    /// authoring, so it goes through [`Session::apply_edit`] rather than
    /// the frame's intent drain.
    fn pick_input_path(&mut self, pick: PathPick) {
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
        self.session.apply_edit(
            pick.graph,
            GraphIntent::SetInput {
                input: pick.port,
                to: Some(Binding::Const(value)),
            },
            self.runtime.library.cur(),
            &mut self.requests,
        );
    }

    /// Prompt for a project file and load it: the [`PendingTransition::OpenPicked`] body.
    fn load_picked_document(&mut self) {
        if let Some(path) = self.dialogs.project_open_path(self.session.open.path()) {
            let _ = self.load_document(&path);
        }
    }

    /// Replace the document with an empty one, on the workspace a new document starts on.
    fn new_document(&mut self) {
        self.adopt_document(OpenDocument::new_document());
    }

    /// Swap in `open` and reset every piece of state derived from the
    /// document it replaces.
    ///
    /// A fresh [`Session`] covers what it owns in one move: empty undo history (Cmd-Z would
    /// otherwise replay intents that no longer match the live tree) and dropped gesture state.
    ///
    /// The run projections are `App`'s, so they are cleared here: node ids are persisted, so
    /// reopening a document would otherwise reattach the previous session's statuses, timings,
    /// logs and preview images to nodes that have not run.
    /// [`RunState::clear`](crate::gui::state::run_state::RunState::clear) drops exactly the
    /// document-derived half and leaves the worker-stream half (`compiled`, `activity`,
    /// `cache_ram`) standing, as an in-flight run still reports against the program the worker
    /// acknowledged; the worker's `Cleared` acknowledgement resets that half, as the program and
    /// its runtime cache go with the document.
    ///
    /// The worker's disk cache repoints to the new document's store. A document failure on the
    /// status bar was about the replaced document, so every adoption clears it. The new document
    /// owes a run, which On Change spends on its previews.
    fn adopt_document(&mut self, open: OpenDocument) {
        self.run_state.clear();
        self.runtime.clear_program();
        // One assignment, so no window holds fresh panes over a stale graph's gesture state.
        self.session = Session::new(open);
        self.requests.owe_run();
        self.runtime.set_document_cache(self.session.open.path());
        self.remember_document_path();
        self.status.succeeded(StatusFamily::Document);
    }

    /// Load `path` into a fresh editor, and say whether it loaded. A missing or corrupt file
    /// leaves the open document intact and surfaces its reason in the status bar.
    fn load_document(&mut self, path: &Path) -> bool {
        let Some(Loaded { open, report }) = OpenDocument::load_or_report(
            path.to_path_buf(),
            self.runtime.library.cur(),
            &mut self.status,
        ) else {
            // A document that does not open leaves the list, so File stops offering it.
            self.preferences.recent.forget(path);
            return false;
        };
        self.adopt_document(open);
        report.report(&mut self.status);
        true
    }

    /// Cmd+S: overwrite the current file, in the format its extension names, if
    /// there is one, else fall back to Save As (first save of a fresh document).
    fn save_cur(&mut self) {
        match self.session.open.path().map(Path::to_path_buf) {
            Some(path) => self.save_document(&path),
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
            self.save_document(&path);
        }
    }

    /// Copy each file the document reads into its resources folder, beside its file, and point
    /// the paths there as one edit. An untitled document has no folder until it is saved.
    fn pack_resources(&mut self) {
        let Some(path) = self.session.open.path().map(Path::to_path_buf) else {
            self.status.warn(
                StatusFamily::Document,
                "save the document first: its resources go beside its file".to_owned(),
            );
            return;
        };
        let library = self.runtime.library.cur();
        let packed = match resources::pack::pack(
            self.session.open.document(),
            library,
            &resources::folder(&path),
        ) {
            Ok(packed) => packed,
            Err(error) => {
                self.status
                    .error(StatusFamily::Document, ErrorChain::new(&error).to_string());
                return;
            }
        };
        let edits = packed.into_iter().map(|input| DocumentRequest::Graph {
            graph: input.graph,
            intent: GraphIntent::SetInput {
                input: input.port,
                to: Some(Binding::Const(input.value)),
            },
        });
        self.session.apply_edits(edits, library, &mut self.requests);
        self.status.succeeded(StatusFamily::Document);
    }

    /// Write the document to `path` and adopt it as the save target. Save-As
    /// moves the document, so the worker's disk cache repoints to the new
    /// location's store — the old one stays where it is.
    fn save_document(&mut self, path: &Path) {
        match self.session.open.save_to(
            self.runtime.library.cur(),
            path,
            self.preferences.saved_paths(),
        ) {
            Ok(()) => {
                self.runtime.set_document_cache(self.session.open.path());
                self.remember_document_path();
                self.status.succeeded(StatusFamily::Document);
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
        let path = self.session.open.path();
        if let Some(path) = path {
            self.preferences.recent.note(path);
        }
        self.preferences.document_path = path.map(Path::to_path_buf);
    }

    /// Carry a changed choice to what depends on it and persist it, once each pass past everything
    /// that edits one. Edits come in place, so no surface reports one and none can forget to, as a
    /// lost save shows no error. Allocates only on a change. Refused: a clone per frame, which
    /// allocates each frame; a setter per field, against palantir's bound widgets.
    fn sync_preferences(&mut self) {
        if self.preferences.same_choices(&self.saved_preferences) {
            return;
        }
        self.runtime.set_ml_model_paths(&self.preferences.ml_models);
        self.runtime
            .set_memory_headroom(self.preferences.memory_headroom);
        self.save_preferences();
    }

    /// Persist the preferences, surfacing a failed write in the status bar: the one save path, so
    /// a broken preferences file cannot fail silently. A failed write counts as saved too: the
    /// next change tries again, and an unchanged frame writes nothing.
    fn save_preferences(&mut self) {
        match self.preferences_store.save(&self.preferences) {
            Ok(Saved::File) => self.status.succeeded(StatusFamily::Preferences),
            // Kept in the session: a failed load's report stays up.
            Ok(Saved::Memory) => {}
            Err(err) => self
                .status
                .error(StatusFamily::Preferences, ErrorChain::new(&err).to_string()),
        }
        self.saved_preferences.clone_from(&self.preferences);
    }

    fn pick_ml_model(&mut self, kind: MlModelKind) {
        if let Some(path) = self.dialogs.existing_file(&["onnx"]) {
            *kind.path_mut(&mut self.preferences.ml_models) = Some(path);
        }
    }

    /// Write `compound`'s definition and those it places into the library file that holds it,
    /// marked shared, the file reconciled and written whole; then record the digest as the one
    /// the copy last shared. A failure names itself on the status bar and writes nothing.
    fn publish(&mut self, compound: CompoundId) {
        let library = self.library_scan.library();
        let Some(entry) = library.entry(compound) else {
            self.status.warn(
                StatusFamily::Library,
                "the library lists no one definition under this compound".to_string(),
            );
            return;
        };
        let path = library.path(entry).to_path_buf();
        let document = self.session.open.document();
        let digest = document.graphs.digest(compound);
        let funcs = self.runtime.library.cur();
        let file = shared_library::published(
            library.document(entry),
            library.manifest(entry),
            document,
            compound,
            funcs,
        );
        match document::save(&file, funcs, &path, SavedPaths::Relative) {
            Ok(()) => {
                self.status.succeeded(StatusFamily::Library);
                self.requests.push_compound(CompoundIntent::Synced {
                    id: compound,
                    digest,
                });
            }
            Err(error) => self
                .status
                .error(StatusFamily::Library, ErrorChain::new(&error).to_string()),
        }
    }

    /// Hand `command` to the runtime and report its outcome. A command that
    /// compiles supersedes the last run's failure; the ids were read frames
    /// ago, so a node may be gone by now, which the runtime answers as nothing
    /// to run.
    fn run(&mut self, command: RunCommand) {
        let graphs = self.session.graphs();
        let outcome = match command {
            RunCommand::Once => {
                self.runtime.run_once(graphs);
                Ok(())
            }
            RunCommand::Previews => {
                self.runtime.run_previews(self.session.open.document());
                Ok(())
            }
            RunCommand::Node(program_id) => self.runtime.run_node(graphs, program_id),
            // An eviction projects its outcome onto exactly the nodes it reaches.
            RunCommand::EvictCache(addr) => self
                .runtime
                .evict_cache(graphs, addr)
                .map(|evicted| self.run_state.clear_cache_projections(&evicted)),
            // A flush only gains the value a copy on disk, so no projection moves.
            RunCommand::FlushCache(addr) => self.runtime.flush_cache(graphs, addr),
            RunCommand::StartEvents => {
                self.runtime.start_event_loop(graphs);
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
            Ok(()) => self.status.succeeded(StatusFamily::Run),
            Err(error) => self
                .status
                .error(StatusFamily::Run, ErrorChain::new(&error).to_string()),
        }
    }

    /// Run the previews' cones once a document opened or an edit changed what a run reads, in On
    /// Change: the run in flight stops first, so the last edit's run is the one that finishes. The
    /// cancel goes out whether or not the editor has heard a run start: one the worker took and
    /// has not reported stops, and with none the worker clears it when it takes the new run.
    fn spend_run(&mut self) {
        if !self.requests.take_run() || self.preferences.run_mode != RunMode::OnChange {
            return;
        }
        self.run(RunCommand::Cancel);
        self.run(RunCommand::Previews);
    }

    /// When a run starts unasked.
    #[cfg(test)]
    pub(crate) const fn run_mode(&self) -> RunMode {
        self.preferences.run_mode
    }

    /// Take in what the host and the worker queued, for this pass's record to read.
    fn sweep(&mut self, ui: &Ui) {
        self.track_window_state(ui);

        // Everything derived from the run and the document is swept here, once a frame, and
        // nowhere else. These caches outlive the scene on purpose (a closed tab must resolve its
        // port centers the frame it comes back), so only the document knows an entry is dead; a
        // node id is never reused. Two owners, so two calls: the run projection, and everything
        // the window caches through the session. A new cache gets a line here, not a third call
        // site.
        //
        // A node deleted later in the frame's record is swept next frame; nothing reads a dead
        // entry meanwhile, as geometry is reached through a `NodeCtx` that resolves only live
        // nodes, so the lag costs memory alone.
        self.run_state.sync(
            RunFeed {
                runtime: &self.runtime,
                status: &mut self.status,
            },
            ui,
            self.session.open.document(),
        );
        self.session.reconcile_caches();
        self.library_scan
            .follow(self.preferences.library_folder.as_deref());
        if self.library_scan.poll() {
            self.report_library_scan();
            self.follow_library();
        }
    }

    /// Name each library file the last scan could not load: logged, and counted on the status
    /// bar, which a scan that loads them all clears.
    fn report_library_scan(&mut self) {
        let failures = self.library_scan.library().failures();
        for failure in failures {
            tracing::warn!(
                target: "darkroom::library",
                path = %failure.path.display(),
                error = %ErrorChain::new(&failure.error),
                "a library file did not load"
            );
        }
        match failures {
            [] => self.status.succeeded(StatusFamily::Library),
            [only] => self.status.warn(
                StatusFamily::Library,
                format!("the library file {} did not load", only.path.display()),
            ),
            many => self.status.warn(
                StatusFamily::Library,
                format!("{} library files did not load", many.len()),
            ),
        }
    }

    /// Update each compound that follows the library from the scan just landed, where the
    /// library's copy moved and this one is as it last synced, as one undo entry, and say so.
    fn follow_library(&mut self) {
        let updates: Vec<DocumentRequest> = self
            .library_scan
            .library()
            .follower_updates(self.session.open.document())
            .into_iter()
            .map(|update| DocumentRequest::Compound(CompoundIntent::Update(Box::new(update))))
            .collect();
        if updates.is_empty() {
            return;
        }
        let count = updates.len();
        self.session
            .apply_edits(updates, self.runtime.library.cur(), &mut self.requests);
        self.status.warn(
            StatusFamily::Library,
            format!("updated {count} followed compound(s) from the library"),
        );
    }

    /// What this frame's input means, and what the host handed over with it.
    fn read_input(&mut self, ui: &mut Ui) {
        self.deliver_capture(ui);
        self.handle_close_request(ui);

        let ctx = AppCtx::new(
            self.themes.shown(ui),
            self.runtime.library.cur(),
            &self.run_state,
            self.library_scan.library(),
            self.preferences.run_mode,
        );
        self.session.input(
            ui,
            &mut Stage {
                ctx,
                out: &mut self.requests,
            },
        );
        while let Some(command) = self.requests.pop_app() {
            self.run_command(command);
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

/// One picked path as an `FsPath` input value.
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
        }
        if pass == RecordPass::First {
            self.read_input(ui);
        } else {
            let ctx = AppCtx::new(
                self.themes.shown(ui),
                self.runtime.library.cur(),
                &self.run_state,
                self.library_scan.library(),
                self.preferences.run_mode,
            );
            self.session.settle(
                ui,
                &mut Stage {
                    ctx,
                    out: &mut self.requests,
                },
            );
        }

        // Ahead of the session, so a menu open when the prompt comes up closes before it records,
        // with no second pass. A close request raises it in `read_input`, a file handed over between
        // frames.
        let prompted = self.discard.is_up();
        if prompted {
            self.record_discard_prompt(ui);
        }
        // While nodes are computing, wake ten times a second so the running node's live
        // elapsed-so-far timer ticks — a single long node emits no progress events between its
        // start and finish.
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
        // Every command the frame raised, in order, so a chord and a click on one frame both land.
        // Popped one at a time so the queue is not borrowed while a command runs, which lets
        // `App::run_command` take all of `self`.
        while let Some(command) = self.requests.pop_app() {
            self.run_command(command);
        }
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
        // Palantir runs frames until the image lands, and `read_input` hands it over.
        if let Some(capture) = &mut self.capture {
            capture.ask(ui);
        }
        // The app's one relayout request, past both tiers: everything that can strand
        // `CanvasGeometry`'s cross-frame caches has owed by here.
        self.requests.spend_relayout(ui);
        // Every edit of the frame has owed by here too, so one run answers them all.
        self.spend_run();

        // A prompt the commands above raised records here, and a menu that recorded before it
        // costs a second pass.
        if !prompted {
            self.record_discard_prompt(ui);
        }
        self.record_export_dialog(ui);
        self.record_replace_dialog(ui);
        self.sync_preferences();
        if self.quitting.is_raised() {
            ui.close_window(MAIN_WINDOW);
        }
    }

    /// A preview converts on its thread, which wakes the window when the result lands.
    fn is_busy(&self) -> bool {
        self.run_state.previews().in_flight()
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

    /// The library this session resolves the document's funcs against.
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
        // Read from the load, not the open path: a failed load of the open document's own file
        // leaves that path open.
        if self.load_document(path) {
            Ok(())
        } else {
            Err(DrivenOpenError::NotOpened {
                path: path.to_path_buf(),
                status: self.status.cur().map(|message| message.line.to_string()),
            })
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
pub(crate) mod internals {
    use palantir::Ui;

    use crate::core::io::preferences::preferences_store::PreferencesStore;
    use crate::gui::app::{App, LaunchInputs};
    use crate::gui::dialogs::{DialogFallback, Dialogs};
    use crate::gui::state::run_state::RunState;

    impl App {
        /// The run's state, for a test that asks what a viewer would: its full texture.
        pub(crate) const fn run_state_mut(&mut self) -> &mut RunState {
            &mut self.run_state
        }

        /// An app on a new document, its preferences in memory and its dialogs refused, for a
        /// test that drives it frame by frame.
        pub(crate) fn offscreen(ui: &mut Ui) -> Self {
            Self::new(
                ui,
                LaunchInputs {
                    preferences: PreferencesStore::Memory.open(),
                    document: None,
                    dialogs: Dialogs::new(DialogFallback::Refuse),
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem;

    use scenarium::GraphId;

    use super::*;

    /// A Unicode pick becomes the value as it is. One unit that is not Unicode
    /// refuses the whole pick and names that path, instead of replacing the
    /// unit and pointing the node at a file that does not exist.
    #[test]
    fn a_pick_that_is_not_unicode_is_refused_whole() {
        use common::internals::non_unicode_name;

        let good = PathBuf::from("/data/a.fit");
        let mut bad_name = non_unicode_name(0);
        bad_name.push("b.fit");
        let bad = Path::new("/data").join(bad_name);

        assert!(matches!(
            fs_path(good.clone()),
            Ok(ConstValue::FsPath(path)) if path == "/data/a.fit"
        ));
        assert!(matches!(
            fs_paths(vec![good.clone()]),
            Ok(ConstValue::FsPaths(paths)) if paths == ["/data/a.fit"]
        ));
        assert!(matches!(fs_path(bad.clone()), Err(NonUnicodePath(path)) if path == bad));
        assert!(matches!(
            fs_paths(vec![good, bad.clone()]),
            Err(NonUnicodePath(path)) if path == bad
        ));
    }

    /// A handed-in document waits on the prompt while the open one has unsaved edits, and the
    /// answer decides: Don't Save opens it, a Save whose dialog is cancelled leaves the edits and
    /// the document open, as Cancel does. Each answer takes the prompt down.
    #[test]
    fn a_handed_in_document_waits_on_the_prompt_and_its_answer() {
        use common::TempDir;
        use glam::UVec2;
        use palantir::Harness;

        use crate::core::io::document::saved_paths::SavedPaths;
        use crate::gui::app::discard_dialog::DiscardOutcome;

        let dir = TempDir::new("darkroom-discard-prompt");
        let handed = dir.join("handed.darkroom");
        OpenDocument::default()
            .save_to(&Library::default(), &handed, SavedPaths::Relative)
            .unwrap();
        for (choice, opened) in [
            (DiscardChoice::Discard, true),
            (DiscardChoice::Save, false),
            (DiscardChoice::Cancel, false),
        ] {
            let mut ui = Harness::new(UVec2::new(800, 600));
            let mut app = App::offscreen(ui.ui_mut());
            app.session.open.set_dirty(true);
            app.open_document_at(handed.clone());
            assert!(app.discard.is_up(), "{choice:?}: the prompt holds the open");
            assert_eq!(app.session.open.path(), None);

            let answered = app
                .discard
                .answer(DiscardOutcome {
                    choice,
                    dont_ask_again: false,
                })
                .unwrap();
            app.apply_discard_outcome(answered);
            assert!(!app.discard.is_up(), "{choice:?}: the answer takes it down");
            assert_eq!(
                (app.session.open.path(), app.session.open.is_dirty()),
                if opened {
                    (Some(handed.as_path()), false)
                } else {
                    (None, true)
                },
                "{choice:?}"
            );
        }
    }

    /// A launch owes one run for the document it opened, as a later open does, which On Change
    /// spends on its previews.
    #[test]
    fn a_launch_owes_a_run_for_its_document() {
        use common::TempDir;
        use glam::UVec2;
        use palantir::Harness;

        use crate::core::io::preferences::preferences_store::PreferencesStore;
        use crate::gui::dialogs::{DialogFallback, Dialogs};
        use crate::internals::fixture;

        let dir = TempDir::new("darkroom-launch-run");
        let path = fixture::previews_beside_a_save(dir.path());
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::new(
            ui.ui_mut(),
            LaunchInputs {
                preferences: PreferencesStore::Memory.open(),
                document: Some(path.clone()),
                dialogs: Dialogs::new(DialogFallback::Refuse),
            },
        );
        assert_eq!(app.session.open.path(), Some(path.as_path()));
        assert!(app.requests.take_run(), "the launch owes a run");
        assert!(!app.requests.take_run(), "one run");
    }

    /// A view capture asks frames until its image lands, and the app reads as busy only while a
    /// preview converts, which wakes the window; File ▸ Quit raises the quit flag at once, as a
    /// clone of it reads, and closes the window as its pass ends.
    #[test]
    fn a_capture_asks_frames_and_a_quit_closes_the_window() {
        use glam::UVec2;
        use palantir::{App as _, Harness, WindowCommand};

        use crate::gui::frame::app_command::ViewCommand;

        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::offscreen(ui.ui_mut());
        assert!(!ui.frame_app(&mut app).repaint_requested, "nothing waits");
        assert!(!app.is_busy());
        app.run_command(AppCommand::View(ViewCommand::CopyImage));
        assert!(
            ui.frame_app(&mut app).repaint_requested,
            "the capture waits"
        );
        assert!(
            !app.is_busy(),
            "a capture is the frames' work, not a wake's"
        );
        app.capture = None;
        assert!(!ui.frame_app(&mut app).repaint_requested);

        assert!(ui.window_commands().is_empty());
        let quit = app.quit_flag().clone();
        assert!(!quit.is_raised());
        app.run_command(AppCommand::Quit);
        assert!(quit.is_raised(), "a clone sees the quit");
        ui.frame_app(&mut app);
        assert!(matches!(
            ui.window_commands(),
            [WindowCommand::Close(window)] if *window == MAIN_WINDOW
        ));
    }

    /// A driver's open loads the file and reports a load that fails, also of the open document's
    /// own file, which stays open; with unsaved edits it refuses, and a new document too, unless
    /// told to discard them.
    #[test]
    fn a_driven_open_reports_its_load_and_keeps_unsaved_edits() {
        use common::{TempDir, fs};
        use glam::UVec2;
        use palantir::Harness;

        use crate::core::io::document::saved_paths::SavedPaths;

        let dir = TempDir::new("darkroom-driven-open");
        let document = dir.join("scene.darkroom");
        OpenDocument::default()
            .save_to(&Library::default(), &document, SavedPaths::Relative)
            .unwrap();
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::offscreen(ui.ui_mut());
        app.open_driven(&document, UnsavedEdits::Refuse).unwrap();
        assert_eq!(app.session.open.path(), Some(document.as_path()));

        fs::write(&document, b"not a document").unwrap();
        match app.open_driven(&document, UnsavedEdits::Refuse) {
            Err(DrivenOpenError::NotOpened { path, status }) => {
                assert_eq!(path, document);
                assert!(status.is_some_and(|line| line.starts_with("load failed: ")));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            app.session.open.path(),
            Some(document.as_path()),
            "still open"
        );

        app.session.open.set_dirty(true);
        let unsaved = DrivenOpenError::Unsaved {
            document: Some(document.clone()),
        };
        assert_eq!(
            app.open_driven(&document, UnsavedEdits::Refuse),
            Err(unsaved.clone())
        );
        assert_eq!(app.new_driven(UnsavedEdits::Refuse), Err(unsaved));
        assert!(app.session.open.is_dirty(), "the edits stay");
        app.new_driven(UnsavedEdits::Discard).unwrap();
        assert_eq!(app.session.open.path(), None, "a discard goes through");
        assert!(!app.session.open.is_dirty());
    }

    /// An app on the driver's host: a scripted Open dialog opens the answered document; with a
    /// file store the open is remembered in that file, and with the memory store nothing is
    /// written. A file store whose file does not parse sets it aside and remembers the open in a
    /// new file; one whose file cannot be read runs as the memory store, so the file stays as it
    /// is. The status line says which at launch, until a save of the preferences succeeds.
    #[test]
    fn a_scripted_open_loads_the_answer_and_the_store_decides_what_persists() {
        use common::{TempDir, fs};
        use glam::UVec2;
        use palantir::Harness;

        use crate::core::io::document::saved_paths::SavedPaths;
        use crate::gui::dialogs::DialogAnswer;
        use crate::gui::dialogs::DialogFallback;

        /// What the preferences file holds at launch.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum File {
            Valid,
            Unparsable,
            Unreadable,
        }

        let dir = TempDir::new("darkroom-scripted-open");
        let document = dir.join("scene.darkroom");
        OpenDocument::default()
            .save_to(&Library::default(), &document, SavedPaths::Relative)
            .unwrap();
        let preferences_file = dir.join("darkroom.preferences.ron");

        // A file store over a valid file, a memory store, a file store over a file that does not
        // parse, and one over a file that cannot be read, a directory.
        let backup = dir.join("darkroom.preferences.invalid.ron");
        for (store, file) in [
            (
                PreferencesStore::File(preferences_file.clone()),
                File::Valid,
            ),
            (PreferencesStore::Memory, File::Valid),
            (
                PreferencesStore::File(preferences_file.clone()),
                File::Unparsable,
            ),
            (
                PreferencesStore::File(preferences_file.clone()),
                File::Unreadable,
            ),
        ] {
            fs::remove_file(&preferences_file).ok();
            match file {
                File::Valid => {}
                File::Unparsable => fs::write(&preferences_file, b"not ron").unwrap(),
                File::Unreadable => fs::create_dir(&preferences_file).unwrap(),
            }
            let mut ui = Harness::new(UVec2::new(800, 600));
            let mut dialogs = Dialogs::new(DialogFallback::Refuse);
            dialogs.queue(DialogAnswer::Path(document.clone()));
            let mut app = App::new(
                ui.ui_mut(),
                LaunchInputs {
                    preferences: store.clone().open(),
                    document: None,
                    dialogs,
                },
            );
            let status = app.status.cur().map(|message| message.line.to_owned());
            let says = |words: &str| {
                assert!(
                    status.as_deref().is_some_and(|line| line.contains(words)),
                    "{file:?}: the status line says {words:?} at launch: {status:?}"
                );
            };
            assert_eq!(app.session.open.path(), None, "{file:?}: launched empty");
            app.run_command(AppCommand::File(FileCommand::Open));
            assert_eq!(
                app.session.open.path(),
                Some(document.as_path()),
                "{file:?}"
            );
            ui.ui_mut().request_repaint();
            ui.frame_app(&mut app);
            match (&store, file) {
                (PreferencesStore::File(_), File::Valid) => assert_eq!(
                    store.open().preferences.document_path,
                    Some(document.clone()),
                    "the file store remembers the open"
                ),
                (PreferencesStore::File(_), File::Unparsable) => {
                    assert_eq!(app.preferences_store, store);
                    says(&format!("kept it as '{}'", backup.display()));
                    assert_eq!(
                        app.status.cur(),
                        None,
                        "the save that remembers the open clears it"
                    );
                    assert_eq!(fs::read(&backup).unwrap(), b"not ron", "set aside whole");
                    assert_eq!(
                        store.clone().open().preferences.document_path,
                        Some(document.clone()),
                        "the new file remembers the open"
                    );
                }
                (PreferencesStore::File(_), File::Unreadable) => {
                    assert_eq!(app.preferences_store, PreferencesStore::Memory);
                    says("settings are not saved");
                    assert!(fs::is_dir(&preferences_file), "the file stays as it was");
                    fs::remove_dir(&preferences_file).unwrap();
                }
                (PreferencesStore::Memory, _) => assert!(
                    !fs::exists(&preferences_file),
                    "the memory store writes nothing"
                ),
            }
        }
    }

    /// The app, counting the record passes it runs. With `undo_after_pass`, it undoes once after
    /// its next pass, where a menu's Undo lands, and asks a second pass as that click does.
    #[derive(Debug)]
    struct CountedPasses {
        app: App,
        passes: u32,
        undo_after_pass: bool,
    }

    impl palantir::App for CountedPasses {
        fn record(&mut self, window: palantir::WindowToken, ui: &mut Ui) {
            self.passes += 1;
            palantir::App::record(&mut self.app, window, ui);
            if mem::take(&mut self.undo_after_pass) {
                let _edit = self.app.session.open.undo();
                ui.request_relayout();
            }
        }
    }

    /// The wires of `app`'s document whose two ports both have a place on the canvas.
    fn wires_anchored(app: &App) -> usize {
        use crate::gui::port_ref::PortRef;

        let geometry = app.session.geometry();
        app.session
            .open
            .document()
            .graphs
            .main()
            .wiring()
            .bindings()
            .filter_map(|(input, binding)| match binding {
                Binding::Wire(output) => Some((input, *output)),
                Binding::Const(_) => None,
            })
            .filter(|&(input, output)| {
                geometry.ports.center(PortRef::from(input)).is_some()
                    && geometry.ports.center(PortRef::from(output)).is_some()
            })
            .count()
    }

    /// A window's first frame opens with the warmup, as no frame is on screen to read, so it and the
    /// pass past it take the document from no rects to every wire anchored, in two records.
    #[test]
    fn a_cold_window_anchors_every_wire_in_its_first_frame() {
        use glam::UVec2;
        use palantir::OffscreenHost;
        use palantir::internals::headless_test_gpu;

        let gpu = headless_test_gpu();
        let target = gpu.target("darkroom.test.cold", UVec2::new(1600, 1000));
        let mut host = OffscreenHost::builder(gpu.handles()).build();
        let mut counted = CountedPasses {
            app: App::offscreen(host.ui_mut()),
            passes: 0,
            undo_after_pass: false,
        };
        counted
            .app
            .open_document_at(PathBuf::from("sample/sample.darkroom"));
        host.frame(target.as_target(), &mut counted);
        assert_eq!(counted.passes, 2, "the warmup and the pass past it");
        assert_eq!(wires_anchored(&counted.app), 13);
    }

    /// The input stage acts on a frame's input once, over the frame's two passes: a click on a node's
    /// body, which selects, on bare canvas, which clears it, and a right click, which opens the
    /// node's menu. So does a drag's latch and stop, a node's, which moves it once, and a rubber
    /// band's.
    #[test]
    fn the_input_stage_acts_once_over_a_frames_two_passes() {
        use glam::{UVec2, Vec2};
        use palantir::{Harness, Locator, PointerButton};

        use crate::core::document::viewport::Viewport;
        use crate::gui::pane::graph_ui::{canvas, wid};

        const NODE: &str = "Auto Stretch";

        let mut ui = Harness::new(UVec2::new(1600, 1000));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.ui_mut()),
            passes: 0,
            undo_after_pass: false,
        };
        counted
            .app
            .open_document_at(PathBuf::from("sample/sample.darkroom"));
        let document = counted.app.session.open.document_mut();
        let node = document
            .graphs
            .main()
            .iter()
            .find(|node| node.name.as_deref() == Some(NODE))
            .expect("the sample holds the node")
            .node_id;
        let moved_from = document.main_view.node_placements[&node].pos;
        // The camera at zoom 1 with the node in view, whatever the sample was saved at, so a drag
        // moves the node by the pixels it travels.
        document.main_view.viewport = Viewport {
            pan: Vec2::splat(200.0) - moved_from,
            zoom: 1.0,
        };
        ui.ui_mut().request_repaint();
        for _ in 0..4 {
            ui.frame_app(&mut counted);
        }
        let selected =
            |counted: &CountedPasses| counted.app.session.open.document().main_view.selected.len();
        let body = wid::body(GraphId::Main, node);
        // The click's release frame, past the press frame the harness runs before it.
        let click = |ui: &mut Harness, counted: &mut CountedPasses, at: Locator, button| {
            ui.advance_past_double_click();
            ui.press(at, button);
            ui.frame_app(counted);
            ui.release(button);
            counted.passes = 0;
            ui.frame_app(counted);
            counted.passes
        };

        assert_eq!(
            click(&mut ui, &mut counted, body.into(), PointerButton::Left),
            2,
            "a click on a body"
        );
        assert_eq!(selected(&counted), 1, "the click selected");

        let bare = ui.point_in(canvas::outer_wid(GraphId::Main), Vec2::new(4.0, 4.0));
        assert_eq!(
            click(&mut ui, &mut counted, bare.into(), PointerButton::Left),
            2,
            "a click on bare canvas"
        );
        assert_eq!(selected(&counted), 0, "the click cleared it");

        assert_eq!(
            click(&mut ui, &mut counted, body.into(), PointerButton::Right),
            2,
            "a right click on a body"
        );
        assert_eq!(selected(&counted), 1, "the right click selected");
        assert_eq!(ui.widgets(Some("Replace with")).len(), 1, "the menu shows");
        ui.key(palantir::Key::Escape);
        ui.frame_app(&mut counted);
        ui.frame_app(&mut counted);

        // The passes of a left drag from `from`'s latch frame and its stop frame.
        let drag = |ui: &mut Harness, counted: &mut CountedPasses, from: Vec2| {
            ui.advance_past_double_click();
            ui.press(from, PointerButton::Left);
            ui.frame_app(counted);
            ui.drag_to(from + Vec2::new(30.0, 20.0));
            counted.passes = 0;
            ui.frame_app(counted);
            let latch = counted.passes;
            ui.release(PointerButton::Left);
            counted.passes = 0;
            ui.frame_app(counted);
            [latch, counted.passes]
        };
        let footer = ui
            .rect(wid::footer(GraphId::Main, node))
            .expect("the node shows")
            .center();
        assert_eq!(drag(&mut ui, &mut counted, footer), [2, 2], "a node's drag");
        assert_eq!(
            counted
                .app
                .session
                .open
                .document()
                .main_view
                .node_placements[&node]
                .pos,
            moved_from + Vec2::new(30.0, 20.0),
            "the node followed"
        );
        let band = ui.point_in(canvas::outer_wid(GraphId::Main), Vec2::new(4.0, 4.0));
        assert_eq!(drag(&mut ui, &mut counted, band), [2, 2], "a band's drag");

        let title = ui
            .widgets(Some("File"))
            .into_iter()
            .find(|widget| widget.text == "File")
            .expect("the menu bar shows")
            .id;
        assert_eq!(
            click(&mut ui, &mut counted, title.into(), PointerButton::Left),
            2,
            "a click on a menu title"
        );
    }

    /// A change saves once, however it came: a form's edit in place, then nothing while no choice
    /// moves, a resize included, and an edit back saves again. A deleted file shows each write. A
    /// failed write does not retry until the next change.
    #[test]
    fn a_change_saves_once_a_resize_nothing_and_an_edit_back_again() {
        use common::{TempDir, fs};
        use glam::UVec2;
        use palantir::Harness;

        use crate::core::document::tab_ref::TabRef;
        use crate::gui::dialogs::DialogFallback;

        let dir = TempDir::new("darkroom-preferences-saves");
        let file = dir.join("darkroom.preferences.ron");
        let store = PreferencesStore::File(file.clone());
        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::new(
            ui.ui_mut(),
            LaunchInputs {
                preferences: store.clone().open(),
                document: None,
                dialogs: Dialogs::new(DialogFallback::Refuse),
            },
        );
        let frame = |ui: &mut Harness, app: &mut App| {
            ui.ui_mut().request_repaint();
            ui.frame_app(app);
        };
        frame(&mut ui, &mut app);
        assert!(!fs::exists(&file), "a launch writes nothing");

        // The Preferences tab's own checkbox, through a real click.
        app.session
            .open
            .document_mut()
            .layout
            .apply(palantir::DockOperation::OpenTab {
                tab: TabRef::Preferences,
            });
        frame(&mut ui, &mut app);
        frame(&mut ui, &mut app);
        let label = "Ask to save unsaved changes";
        let checkbox = |ui: &Harness| {
            ui.widgets(Some(label))
                .first()
                .expect("the tab shows the checkbox")
                .id
        };
        let id = checkbox(&ui);
        ui.click(id);
        frame(&mut ui, &mut app);
        assert!(
            !app.preferences.confirm_unsaved_changes,
            "the click edited it"
        );
        assert!(
            !store.clone().open().preferences.confirm_unsaved_changes,
            "the edit reached the file"
        );

        fs::remove_file(&file).unwrap();
        frame(&mut ui, &mut app);
        assert!(!fs::exists(&file), "no change, no write");

        let before = app.preferences.window;
        ui.resize(UVec2::new(900, 700));
        frame(&mut ui, &mut app);
        assert_ne!(app.preferences.window, before, "the geometry followed");
        assert!(!fs::exists(&file), "a resize writes nothing");

        app.preferences.confirm_unsaved_changes = true;
        frame(&mut ui, &mut app);
        assert!(
            store.open().preferences.confirm_unsaved_changes,
            "the edit back reached the file"
        );

        // A model path also reaches the library that a new node takes its default from.
        let model = dir.join("denoise.onnx");
        app.preferences.ml_models.denoise = Some(model.clone());
        frame(&mut ui, &mut app);
        let denoise = app.runtime.library.cur().by_name("ML Denoise").unwrap();
        assert_eq!(
            denoise.inputs()[1].default_value,
            Some(ConstValue::FsPath(model.to_str().unwrap().to_string())),
        );

        // A failed write reports itself and waits for the next change, not the next frame: a
        // folder in the file's place refuses it, and is gone before the frame that would retry.
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        app.preferences.relative_paths = !app.preferences.relative_paths;
        frame(&mut ui, &mut app);
        assert!(app.status.cur().is_some(), "the failure reports itself");
        fs::remove_dir(&file).unwrap();
        frame(&mut ui, &mut app);
        assert!(!fs::exists(&file), "no retry with no change");
        app.preferences.relative_paths = !app.preferences.relative_paths;
        frame(&mut ui, &mut app);
        assert!(fs::exists(&file), "the next change writes");
        assert!(app.status.cur().is_none(), "and clears the failure");
    }

    /// A framing row takes the one route a framing has, a command the record raises, and lands in
    /// the second pass of its click: Zoom to 100% from zoom 2 ends at zoom 1, in that frame.
    #[test]
    fn a_framing_row_lands_in_its_clicks_second_pass() {
        use glam::UVec2;
        use palantir::{Harness, PointerButton};

        use crate::gui::command::Command;
        use crate::gui::pane::graph_ui::pane_header;

        let mut ui = Harness::new(UVec2::new(1600, 1000));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.ui_mut()),
            passes: 0,
            undo_after_pass: false,
        };
        counted
            .app
            .open_document_at(PathBuf::from("sample/sample.darkroom"));
        ui.ui_mut().request_repaint();
        for _ in 0..4 {
            ui.frame_app(&mut counted);
        }
        counted
            .app
            .session
            .open
            .document_mut()
            .main_view
            .viewport
            .zoom = 2.0;
        ui.ui_mut().request_repaint();
        ui.frame_app(&mut counted);

        ui.click(pane_header::zoom_control_wid(GraphId::Main));
        ui.frame_app(&mut counted);
        ui.frame_app(&mut counted);
        let label = Command::ZoomToActual.spec().label;
        let row = ui
            .widgets(Some(label))
            .into_iter()
            .find(|widget| widget.text.starts_with(label))
            .expect("the zoom control lists the row")
            .id;
        ui.press(row, PointerButton::Left);
        ui.frame_app(&mut counted);
        ui.release(PointerButton::Left);
        counted.passes = 0;
        ui.frame_app(&mut counted);
        assert_eq!(counted.passes, 2, "the click's two passes");
        let view = &counted.app.session.open.document().main_view;
        assert_eq!(view.viewport.zoom, 1.0, "the framing landed");
    }

    /// A prompt raised between frames records ahead of the menu bar, so the frame that shows it
    /// closes an open menu in its one record pass. Save holds the focus after it, whether a click
    /// or the keyboard opened the menu, which leaves the focus on a row of its own.
    #[test]
    fn a_prompt_over_an_open_menu_takes_one_pass_and_the_focus() {
        use glam::UVec2;
        use palantir::{Harness, Key};

        for by_keyboard in [false, true] {
            let mut ui = Harness::new(UVec2::new(800, 600));
            let mut counted = CountedPasses {
                app: App::offscreen(ui.ui_mut()),
                passes: 0,
                undo_after_pass: false,
            };
            counted.app.session.open.set_dirty(true);
            ui.frame_app(&mut counted);
            ui.frame_app(&mut counted);
            let widget = |ui: &Harness, text: &str| {
                ui.widgets(Some(text))
                    .into_iter()
                    .find(|widget| widget.text == text)
                    .unwrap_or_else(|| panic!("no widget reads {text:?}"))
                    .id
            };
            let file = widget(&ui, "File");
            if by_keyboard {
                // Tab reaches the first title and shows the ring, so the menu takes focus.
                ui.key(Key::Tab);
                ui.frame_app(&mut counted);
                assert_eq!(ui.ui().focus(), Some(file));
                ui.key(Key::Enter);
            } else {
                ui.click(file);
            }
            ui.frame_app(&mut counted);
            ui.frame_app(&mut counted);
            assert_eq!(ui.widgets(Some("Save As")).len(), 1, "the menu is open");
            assert_eq!(
                ui.ui().focus().is_some_and(|focus| focus != file),
                by_keyboard,
                "by keyboard {by_keyboard}: the keyboard's menu takes the focus"
            );

            counted
                .app
                .open_document_at(PathBuf::from("/tmp/handed.darkroom"));
            ui.ui_mut().request_repaint();
            counted.passes = 0;
            ui.frame_app(&mut counted);
            assert_eq!(counted.passes, 1, "by keyboard {by_keyboard}");
            assert_eq!(ui.widgets(Some("Save As")).len(), 0, "the menu closed");
            assert_eq!(
                ui.ui().focus(),
                Some(widget(&ui, "Save")),
                "by keyboard {by_keyboard}: Return presses Save"
            );
        }
    }

    /// An edit that lands after pass A, as a menu's Undo does, first records its node in pass B,
    /// which has no rects for it. That frame shows neither the node nor its wires, the other 5 of
    /// the sample's 7, and asks the next frame by itself, with no input and no change under the
    /// pointer. That frame shows the node and all 7 in one pass. An Undo from the keyboard lands
    /// before pass A, so its own frame shows them all.
    #[test]
    fn a_node_and_its_wires_appear_together_after_an_undo() {
        use glam::UVec2;
        use palantir::Harness;

        use scenarium::GraphId;

        use crate::gui::command::Command;
        use crate::gui::pane::graph_ui::wid;

        const NODE: &str = "Auto Stretch";

        let mut ui = Harness::new(UVec2::new(1600, 1000));
        let mut counted = CountedPasses {
            app: App::offscreen(ui.ui_mut()),
            passes: 0,
            undo_after_pass: false,
        };
        counted
            .app
            .open_document_at(PathBuf::from("sample/sample.darkroom"));
        ui.ui_mut().request_repaint();
        for _ in 0..4 {
            ui.frame_app(&mut counted);
        }
        assert_eq!(wires_anchored(&counted.app), 13);
        // The node's body, which a hidden node does not list. By its id, as the sample's zoom draws
        // its nodes at the title level, whose hidden words a widget's text still names; a delete
        // and its undo keep the id.
        let node_id = counted
            .app
            .session
            .open
            .document()
            .graphs
            .main()
            .iter()
            .find(|node| node.name.as_deref() == Some(NODE))
            .expect("the sample holds the node")
            .node_id;
        let title = |ui: &Harness| {
            ui.widgets(None)
                .into_iter()
                .find(|widget| widget.id == wid::body(GraphId::Main, node_id))
        };

        let delete = |ui: &mut Harness, counted: &mut CountedPasses| {
            let node = title(ui).expect("the node shows").id;
            // A second click in the span would open the title's rename editor, which takes the key.
            ui.advance_past_double_click();
            ui.click(node);
            ui.frame_app(counted);
            ui.key(Command::Delete.chord_keys());
            for _ in 0..2 {
                ui.frame_app(counted);
            }
            assert!(title(ui).is_none(), "deleted");
            let document = counted.app.session.open.document();
            assert!(
                document
                    .graphs
                    .main()
                    .iter()
                    .all(|node| node.name.as_deref() != Some(NODE))
            );
        };

        delete(&mut ui, &mut counted);
        counted.undo_after_pass = true;
        ui.ui_mut().request_repaint();
        counted.passes = 0;
        let report = ui.frame_app(&mut counted);
        assert_eq!(counted.passes, 2);
        assert!(title(&ui).is_none(), "laid out unseen");
        assert_eq!(wires_anchored(&counted.app), 11, "the other wires");
        assert!(report.repaint_requested, "the edit asks the next frame");
        counted.passes = 0;
        let report = ui.frame_app(&mut counted);
        assert_eq!(counted.passes, 1);
        assert!(title(&ui).is_some(), "the node shows");
        assert_eq!(wires_anchored(&counted.app), 13, "with all its wires");
        assert!(!report.repaint_requested, "settled");

        delete(&mut ui, &mut counted);
        ui.key(Command::Undo.chord_keys());
        ui.frame_app(&mut counted);
        assert!(title(&ui).is_some(), "the chord's own frame shows it");
        assert_eq!(wires_anchored(&counted.app), 13);

        // An edit no frame raised owes its pass too, as a command run between frames does.
        delete(&mut ui, &mut counted);
        counted.app.run_command(AppCommand::Undo);
        ui.ui_mut().request_repaint();
        counted.passes = 0;
        ui.frame_app(&mut counted);
        assert_eq!(counted.passes, 2, "the record and the relayout it owed");
        assert!(title(&ui).is_some(), "the command's frame shows it");
        assert_eq!(wires_anchored(&counted.app), 13);
    }

    /// File ▸ Pack Resources copies the file a Load Image node reads into the document's
    /// resources folder and points its path there, as one undo entry; an untitled document has
    /// no folder, so the command only says so.
    #[test]
    fn pack_resources_points_the_paths_at_the_copies_as_one_edit() {
        use common::{TempDir, fs};
        use glam::UVec2;
        use palantir::Harness;
        use scenarium::{ConstValue, InputPort, Node, PortId};

        use crate::core::document::Document;
        use crate::core::document::graph_view::NodePlacement;
        use crate::core::io::document::saved_paths::SavedPaths;
        use crate::gui::dialogs::DialogFallback;

        let mut ui = Harness::new(UVec2::new(800, 600));
        let mut app = App::new(
            ui.ui_mut(),
            LaunchInputs {
                preferences: PreferencesStore::Memory.open(),
                document: None,
                dialogs: Dialogs::new(DialogFallback::Refuse),
            },
        );
        app.run_command(AppCommand::File(FileCommand::PackResources));
        assert!(
            app.status
                .cur()
                .is_some_and(|message| message.line.contains("save the document first")),
            "{:?}",
            app.status.cur()
        );

        let dir = TempDir::new("darkroom-pack-resources");
        let picture = dir.join("pic.tiff");
        fs::write(&picture, b"tiff bytes").unwrap();
        let library = app.runtime.library.cur();
        let load = library.by_name("Load Image").unwrap();
        let mut scene = Document::default();
        let node_id = scene.graphs.main_mut().add(Node::from(load));
        scene
            .main_view
            .node_placements
            .insert(node_id, NodePlacement::default());
        let port = InputPort::new(node_id, PortId::new(1));
        let path = picture.to_str().unwrap().to_owned();
        scene
            .graphs
            .main_mut()
            .set_input_binding(port, Binding::Const(ConstValue::FsPath(path.clone())));
        let mut open = OpenDocument::over(scene);
        let document = dir.join("scene.darkroom");
        open.save_to(library, &document, SavedPaths::Relative)
            .unwrap();
        app.open_driven(&document, UnsavedEdits::Refuse).unwrap();

        app.run_command(AppCommand::File(FileCommand::PackResources));
        let copy = dir
            .join("scene.darkroom-resources")
            .join(blake3::hash(b"tiff bytes").to_hex().as_str())
            .join("pic.tiff");
        let bound = |app: &App| {
            app.session
                .open
                .document()
                .graphs
                .main()
                .wiring()
                .binding(port)
                .unwrap()
                .clone()
        };
        assert_eq!(
            bound(&app),
            Binding::Const(ConstValue::FsPath(copy.to_str().unwrap().to_owned()))
        );
        assert_eq!(fs::read(&copy).unwrap(), b"tiff bytes");
        app.run_command(AppCommand::Undo);
        assert_eq!(bound(&app), Binding::Const(ConstValue::FsPath(path)));
    }
}
