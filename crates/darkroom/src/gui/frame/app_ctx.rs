//! The root of the UI's context chain.

use scenarium::Library;

use crate::core::document_file::file_jobs::JobStatus;
use crate::core::preferences::Preferences;
use crate::core::shared_library::SharedLibrary;
use crate::core::worker_record::WorkerRecord;
use crate::gui::state::preview_store::PreviewStore;
use crate::gui::theme::Theme;

/// The frame's read-only world, threaded down the UI tree: the theme, the func library, the
/// preferences and the last run's projections. `Copy`, so a subtree takes one parameter.
///
/// The root of the context chain: every level below derives its context from the one above, as
/// [`GraphCtx`](crate::gui::graph_ctx::GraphCtx) pairs this with the document being edited.
///
/// **No document here**, deliberately: a document reference at this level would pin what the
/// frame's drains have to mutate. It enters the chain one level down, per phase.
///
/// Only shared state belongs here. The mutable sinks a frame writes through, the `Ui`, the request
/// queue, the status log, stay explicit parameters.
#[derive(Copy, Clone, Debug)]
pub(crate) struct AppCtx<'a> {
    pub(crate) theme: &'a Theme,
    pub(crate) library: &'a Library,
    pub(crate) worker_record: &'a WorkerRecord,
    /// The pictures of the values its nodes published.
    pub(crate) previews: &'a PreviewStore,
    /// The library folder's shared compounds, as the last scan read them.
    pub(crate) shared: &'a SharedLibrary,
    pub(crate) preferences: &'a Preferences,
    /// The job that runs off the frame.
    pub(crate) job: Option<JobStatus>,
}
