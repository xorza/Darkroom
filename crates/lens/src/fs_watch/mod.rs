//! The Watch Directory node and its per-node watch.

use std::future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{FolderWatch, FolderWatchError, WatchDepth, fs, task};
use scenarium::Invocation;
use scenarium::async_lambda;
use scenarium::{ConstValue, DataType, LibraryBuilder};
use scenarium::{
    EventDecl, EventLambda, Func, FuncId, InputDecl, IntSpan, InvokeError, OutputDecl,
};
use tokio::sync::Notify;
use tokio::time::timeout;

const WATCH_DIR_FUNC_ID: FuncId = FuncId::literal("1318c24c-2ac7-4a9a-a454-281bdbdc4ffc");

/// Per-node state shared by the func lambda, which makes the watch, and the `changed` event lambda,
/// which awaits the next change.
#[derive(Debug)]
struct WatchState {
    watch: FolderWatch,
    /// Trailing-edge quiet window: after the first change the event lambda absorbs follow-ups
    /// until the directory is silent this long, then fires once, so the burst of events one user
    /// action produces is one fire. Zero disables it.
    debounce: Duration,
    /// Pulsed by the watch at every change; the event lambda parks on `notified()`. `notify_one`
    /// keeps one permit when no waiter is parked, so a change between fires is never missed and a
    /// burst is one wake-up, and [`Unfired`] gives the permit back when a loop stops in the quiet
    /// window.
    signal: Arc<Notify>,
}

#[derive(Debug, thiserror::Error)]
enum WatchError {
    #[error("failed to inspect watch directory '{}'", path.display())]
    Inspect {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("watch path is not a directory: '{}'", path.display())]
    NotDir { path: PathBuf },
    #[error(transparent)]
    Watch(#[from] FolderWatchError),
}

impl WatchState {
    fn new(path: &Path, depth: WatchDepth, debounce: Duration) -> Result<Self, WatchError> {
        let signal = Arc::new(Notify::new());
        let pulsed = Arc::clone(&signal);
        Ok(Self {
            watch: FolderWatch::new(path, depth, move || pulsed.notify_one())?,
            debounce,
            signal,
        })
    }
}

/// A change taken from the signal and not fired yet. Dropped so, as a stopped loop drops it, it goes
/// back, and the next loop hears it, as tokio passes on the permit of a waiter dropped before it saw
/// it. Refused: a counter of answered changes beside the signal, a second record of one fact.
#[derive(Debug)]
struct Unfired<'a>(Option<&'a Notify>);

impl Unfired<'_> {
    fn fired(mut self) {
        self.0 = None;
    }
}

impl Drop for Unfired<'_> {
    fn drop(&mut self) {
        if let Some(signal) = self.0 {
            signal.notify_one();
        }
    }
}

fn check_dir(path: &Path) -> Result<(), WatchError> {
    let metadata = fs::metadata(path).map_err(|source| WatchError::Inspect {
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.is_dir() {
        return Err(WatchError::NotDir {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Passes a directory path through and fires `changed` when its contents change.
pub fn fs_watch_library() -> LibraryBuilder {
    let mut library = LibraryBuilder::default();

    library.add(
        Func::builder(WATCH_DIR_FUNC_ID, "Watch Directory", async_lambda!(move |Invocation { event_state, inputs, outputs, .. }| {
                        debug_assert_eq!(inputs.len(), 3);
                        debug_assert_eq!(outputs.len(), 1);
                        let path = inputs[0]
                            .required_fs_path()
                            .to_string();
                        let depth = if inputs[1].required_bool() {
                            WatchDepth::Tree
                        } else {
                            WatchDepth::Folder
                        };
                        let debounce = Duration::from_millis(
                            // A negative debounce is none.
                            u64::try_from(inputs[2].required_i64())
                            .unwrap_or(0),
                        );

                        if path.is_empty() {
                            // Cleared path: drop the watch, or the old directory keeps
                            // firing `Changed` while the node outputs an empty path.
                            event_state.lock().clear();
                        } else {
                            // The same directory keeps its watch, also while it is gone, so the
                            // parked event hears it come back.
                            let kept = match event_state.lock().get_mut::<WatchState>() {
                                Some(state)
                                    if state.watch.folder() == Path::new(&path)
                                        && state.watch.depth() == depth =>
                                {
                                    state.debounce = debounce;
                                    true
                                }
                                _ => false,
                            };
                            let folder = PathBuf::from(&path);
                            // Each call can block on a slow or network file system.
                            let made = task::run_blocking(move || {
                                check_dir(&folder)?;
                                (!kept)
                                    .then(|| WatchState::new(&folder, depth, debounce))
                                    .transpose()
                            })
                            .await
                            .map_err(|task::Shutdown| InvokeError::Cancelled)?;
                            let mut state = event_state.lock();
                            if !kept {
                                state.clear();
                            }
                            if let Some(made) = made.map_err(InvokeError::external)? {
                                state.set(made);
                            }
                        }

                        outputs[0] = ConstValue::FsPath(path).into();
                        Ok(())
                    }))
            .category("System")
            .description(
                "Passes a directory through unchanged and fires `Changed` when files are added, \
                 removed, renamed, or written. It ignores access-time and other metadata-only events, \
                 except on Windows, which reports an attribute change as a write.",
            )
            .input(
                1, InputDecl::required("Directory", DataType::Dir)
                    .description("Directory to watch and pass through.")
                    .const_only(),
            )
            .input(
                2, InputDecl::required("Recursive", DataType::Bool)
                    .description("Watch subdirectories too, not just the top level.")
                    .default(true)
                    .const_only(),
            )
            .input(
                3, InputDecl::required("Debounce (ms)", DataType::Int)
                    .description(
                        "Quiet window after a change before firing, collapsing a burst into one \
                         event. A folder written more often than this never falls quiet and never \
                         fires: lower it there. 0 disables debouncing.",
                    )
                    .int_span(IntSpan::at_least(0))
                    .default(1000i64)
                    .const_only(),
            )
            .output(
                1, OutputDecl::new("Directory", DataType::Dir)
                    .description("The same directory, re-emitted on each change."),
            )
            .event(
                1, EventDecl::new("Changed"),
                EventLambda::new(|state| {
                    async move {
                        let watch = state
                            .lock()
                            .get::<WatchState>()
                            .map(|w| (Arc::clone(&w.signal), w.debounce));
                        match watch {
                            Some((signal, debounce)) => {
                                signal.notified().await;
                                let change = Unfired(Some(&signal));
                                while !debounce.is_zero()
                                    && timeout(debounce, signal.notified()).await.is_ok()
                                {}
                                change.fired();
                            }
                            // No watch, as on an empty or invalid path: never fire.
                            None => future::pending::<()>().await,
                        }
                    }
                }),
            )
            .build(),
    );

    library
}

#[cfg(test)]
mod tests;
