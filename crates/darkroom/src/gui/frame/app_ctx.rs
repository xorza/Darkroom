//! The root of the UI's context chain.

use scenarium::Library;

use crate::core::io::document::file_jobs::JobStatus;
use crate::core::io::preferences::run_mode::RunMode;
use crate::core::shared_library::SharedLibrary;
use crate::core::worker_record::WorkerRecord;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::theme::Theme;

/// The frame's read-only world, threaded down the UI tree: the theme, the func library and the
/// last run's projections. `Copy` (shared refs only), so a subtree takes one parameter.
///
/// The root of the context chain: every level below derives its context from the one above, as
/// [`GraphCtx`](crate::gui::graph_ctx::GraphCtx) pairs this with the document being edited.
///
/// **No document here**, deliberately: a document reference at this level would pin what the
/// frame's drains have to mutate. It enters the chain one level down, per phase.
///
/// Only shared state belongs here. The mutable sinks a frame writes through — `Ui`, the request
/// queue, the preferences — stay explicit parameters.
#[derive(Copy, Clone, Debug)]
pub(crate) struct AppCtx<'a> {
    theme: &'a Theme,
    library: &'a Library,
    worker_record: &'a WorkerRecord,
    /// The pictures of the values its nodes published.
    previews: &'a PreviewStore,
    /// The library folder's shared compounds, as the last scan read them.
    shared: &'a SharedLibrary,
    /// A copy of the preference, so a command reads it with no borrow of the preferences the
    /// record edits.
    run_mode: RunMode,
    /// The job that runs off the frame.
    job: Option<JobStatus>,
}

impl<'a> AppCtx<'a> {
    pub(crate) const fn new(
        theme: &'a Theme,
        library: &'a Library,
        worker_record: &'a WorkerRecord,
        previews: &'a PreviewStore,
        shared: &'a SharedLibrary,
        run_mode: RunMode,
        job: Option<JobStatus>,
    ) -> Self {
        Self {
            theme,
            library,
            worker_record,
            previews,
            shared,
            run_mode,
            job,
        }
    }

    pub(crate) const fn job(self) -> Option<JobStatus> {
        self.job
    }

    pub(crate) const fn run_mode(self) -> RunMode {
        self.run_mode
    }

    pub(crate) const fn theme(self) -> &'a Theme {
        self.theme
    }

    pub(crate) const fn library(self) -> &'a Library {
        self.library
    }

    pub(crate) const fn worker_record(self) -> &'a WorkerRecord {
        self.worker_record
    }

    pub(crate) const fn previews(self) -> &'a PreviewStore {
        self.previews
    }

    pub(crate) const fn shared(self) -> &'a SharedLibrary {
        self.shared
    }
}
