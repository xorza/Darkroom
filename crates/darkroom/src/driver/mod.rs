//! The editor driver: the whole editor, played and read as a person at its window would. It opens
//! a project, plays input, waits for it to settle, and reads back what it shows, offscreen on the
//! driver's thread or in the desktop window on the main thread. `crates/darkroom/AGENTS.md`, "The
//! editor harness", holds the decisions.

pub mod action;
mod backend;
pub mod error;
pub mod locator;
mod offscreen;
pub mod shot;
pub mod shot_files;
pub mod state;
mod window_backend;
pub mod window_link;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{io, mem};

use common::{ErrorChain, LogRing, TempDir, env, fs};
use glam::UVec2;
use palantir::SystemScale;
use serde::Serialize;

use crate::core::io::document as io_document;
use crate::driver::action::Action;
use crate::driver::backend::Backend;
use crate::driver::error::{ActFailure, DriverError};
use crate::driver::offscreen::Offscreen;
use crate::driver::shot::{Region, Shot};
use crate::driver::shot_files::ShotFiles;
use crate::driver::state::{Detail, State, UiList};
use crate::driver::window_backend::WindowBackend;
use crate::driver::window_link::WindowLink;
use std::num::NonZeroU32;

/// Frames an action may run before it counts as unsettled: ten seconds of UI time.
const SETTLE_FRAMES: NonZeroU32 = NonZeroU32::new(600).unwrap();
/// Real time an action may wait for the app's background work, a preview's conversion, to land.
const BACKGROUND_WAIT: Duration = Duration::from_secs(30);
/// The longest a wait for a run goes without asking whether its caller still waits.
const GIVE_UP_POLL: Duration = Duration::from_millis(100);
/// The largest project folder a session copies into its directory, which sits in RAM on a tmpfs
/// `/tmp`: far over a project's own files, and reached early in a home or a downloads folder.
pub const COPY_LIMIT: CopyLimit = CopyLimit {
    bytes: 256 * 1024 * 1024,
    entries: 20_000,
};

/// What a folder a session copies may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyLimit {
    pub bytes: u64,
    /// Files and folders.
    pub entries: usize,
}

/// Which display an offscreen driver renders through, chosen when it is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayKind {
    /// A headless GPU device and an offscreen texture: pixels, and screenshots of them. Tests
    /// take `TestGpu`.
    Gpu,
    /// palantir's deviceless frontend: input, layout and hit tests, no pixels. Test code.
    #[cfg(feature = "internals")]
    Cpu,
    /// [`DisplayKind::Gpu`] on the device palantir's `headless_test_gpu` lends tests that run at
    /// once; it panics where no adapter is. Test code: a device created on one Vulkan instance
    /// while another enumerated its adapters crashed in the Vulkan loader on lavapipe (CI run
    /// 40528808017).
    #[cfg(feature = "internals")]
    TestGpu,
    /// [`DisplayKind::TestGpu`] on a device of its own, palantir's `isolated_headless_test_gpu`,
    /// for a test that loses it: the shared device is every test's. Test code.
    #[cfg(feature = "internals")]
    IsolatedTestGpu,
}

/// Where [`Driver::open`] opens a project. `crates/darkroom/AGENTS.md`, "The editor harness", "A
/// project opens in place".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// The file where it is, as a person's Open does: saves and its cache reach the original.
    InPlace,
    /// A copy of its folder in the session directory, so nothing the session does reaches the
    /// original. Refused for a folder over [`COPY_LIMIT`], one holding a link to a folder, and a
    /// document whose relative paths climb out of it.
    Copy,
}

/// How an offscreen driver's window is made.
#[derive(Clone, Copy, Debug)]
pub struct SessionConfig {
    pub display: DisplayKind,
    /// Physical pixels.
    pub size: UVec2,
    /// Physical pixels per logical pixel.
    pub scale: SystemScale,
}

/// The editor a driver plays, and the session directory its copies and shots live in.
#[derive(Debug)]
pub struct Driver {
    backend: Backend,
    /// The session's own directory, which is RAM on a tmpfs `/tmp`.
    session: TempDir,
    log: LogRing,
    /// The runs asked for that no wait is owed for: a wait saw them over, or the document they were
    /// for is gone.
    runs_waited: u64,
    /// Project copies made, which numbers the next one's folder.
    copies: u32,
    /// The folders of copies the editor may still read; one, unless an open got no answer.
    copied: Vec<PathBuf>,
    shots: ShotFiles,
}

/// What an action changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActReport {
    pub frames: u32,
    pub selection: Vec<String>,
    pub dirty: bool,
    pub focus: Option<String>,
    /// The queued dialog answers no dialog took, dropped as the actions ended.
    pub unused_answers: usize,
}

/// A copy of a project in the session directory.
#[derive(Debug)]
struct Copied {
    folder: PathBuf,
    document: PathBuf,
}

impl Driver {
    /// A driver of an offscreen editor on an empty document, whose logs `log` keeps once
    /// [`crate::init_tracing`] feeds it, or [`DriverError::NoAdapter`] for [`DisplayKind::Gpu`]
    /// with no usable adapter.
    pub fn new(config: SessionConfig, log: LogRing) -> Result<Self, DriverError> {
        let offscreen = Offscreen::new(config)?;
        Self::over(Backend::Offscreen(Box::new(offscreen)), log)
    }

    /// A driver of the editor in the desktop window `link` reaches, whose logs `log` keeps. A
    /// window that starts hidden runs no frame yet, which each call says until it shows.
    pub fn window(link: WindowLink, log: LogRing) -> Result<Self, DriverError> {
        Self::over(Backend::Window(WindowBackend::new(link)), log)
    }

    fn over(backend: Backend, log: LogRing) -> Result<Self, DriverError> {
        let temp = env::temp_dir();
        let session =
            TempDir::create_in(&temp, "driver").map_err(|source| io_error(&temp, source))?;
        let shots = ShotFiles::new(session.join("shots"));
        let mut driver = Self {
            backend,
            session,
            log,
            // The run of a document the launch opened is one to wait for.
            runs_waited: 0,
            copies: 0,
            copied: Vec::new(),
            shots,
        };
        match driver.backend.settle("the launch") {
            Ok(_) | Err(DriverError::WindowHidden) => Ok(driver),
            Err(error) => Err(error),
        }
    }

    /// The directory this session's copies and files live in, removed when the driver drops.
    pub fn session_dir(&self) -> &Path {
        self.session.path()
    }

    /// Open the project at `document`, where `mode` says. A project that does not open leaves
    /// the editor as it was, as a person's Open does.
    pub fn open(&mut self, document: &Path, mode: OpenMode) -> Result<(), DriverError> {
        // Absolute, as a native dialog answers: memory holds every path absolute.
        let document =
            io_document::absolute_path(document).map_err(|source| io_error(document, source))?;
        match mode {
            OpenMode::InPlace => self.reopen(Some(&document), None, "the open"),
            OpenMode::Copy => {
                // An editor that answers nothing, as behind a native dialog, gets no copy made.
                self.backend.read(|_, _| ())?;
                let Copied { folder, document } = self.copy_project(&document)?;
                self.reopen(Some(&document), Some(folder), "the open")
            }
        }
    }

    pub fn new_document(&mut self) -> Result<(), DriverError> {
        self.reopen(None, None, "the new document")
    }

    /// Open `document`, or a new one for none, in place of the open one, which is in `copied` when
    /// it is a copy. A copy's folder goes only on a definite answer of the editor: the old one once
    /// the new document is open, the new one once its open is refused. An open that got no answer
    /// may still have happened, so both stay. The open's run starts on the settle's first frame,
    /// past the count the open answers with, so a [`Self::wait_run`] waits for it.
    fn reopen(
        &mut self,
        document: Option<&Path>,
        copied: Option<PathBuf>,
        step: &str,
    ) -> Result<(), DriverError> {
        match self.backend.open(document.map(Path::to_path_buf)) {
            Ok(runs_asked) => {
                self.runs_waited = runs_asked;
                self.copied.extend(copied);
                for folder in mem::take(&mut self.copied) {
                    // An open in place may name the document of the open copy.
                    if document.is_some_and(|path| holds(&folder, path)) {
                        self.copied.push(folder);
                    } else {
                        remove_copy(&folder);
                    }
                }
            }
            Err(error) => {
                if let Some(folder) = copied {
                    if matches!(
                        error,
                        DriverError::NotOpened { .. } | DriverError::Unsaved { .. }
                    ) {
                        remove_copy(&folder);
                    } else {
                        self.copied.push(folder);
                    }
                }
                return Err(error);
            }
        }
        self.backend.settle(step)?;
        Ok(())
    }

    /// Play `actions` in order, settling after each; the first that fails stops the rest, and so
    /// does `given_up` answering, before one, that the caller no longer waits. A run any of them
    /// starts is one [`Self::wait_run`] waits for, and a dialog answer no dialog took goes as they
    /// end.
    pub fn act(
        &mut self,
        actions: &[Action],
        given_up: &dyn Fn() -> bool,
    ) -> Result<ActReport, ActFailure> {
        let failed = |ran| move |error| ActFailure { ran, error };
        self.backend.running().map_err(failed(0))?;
        let played = actions
            .iter()
            .enumerate()
            .try_fold(0, |frames, (ran, action)| {
                if given_up() {
                    return Err(failed(ran)(DriverError::GivenUp));
                }
                self.play(action)
                    .map(|played| frames + played)
                    .map_err(failed(ran))
            });
        let unused = if actions
            .iter()
            .any(|action| matches!(action, Action::Answer(_)))
        {
            self.backend.drop_unanswered()
        } else {
            Ok(0)
        };
        // After a failed action the drop's own failure says nothing more: a native dialog opens
        // only once no answer is queued, a closed window has no dialogs, and one that hangs drops
        // them as it goes on.
        let frames = played?;
        let unused_answers = unused.map_err(failed(actions.len()))?;
        // Not `Self::state`, which takes the log lines a later `state` call is owed.
        let state = self
            .backend
            .read(|app, ui| State::of(app, ui, Detail::Concise, None))
            .map_err(failed(actions.len()))?;
        Ok(ActReport {
            frames,
            selection: state.active().selection.clone(),
            dirty: state.dirty,
            focus: state.focus,
            unused_answers,
        })
    }

    /// The editor as its last frame shows it, keeping the nodes whose name contains `nodes`.
    pub fn state(&mut self, detail: Detail, nodes: Option<&str>) -> Result<State, DriverError> {
        let nodes = nodes.map(str::to_owned);
        let mut state = self
            .backend
            .read(move |app, ui| State::of(app, ui, detail, nodes.as_deref()))?;
        // Past the read, as one that fails leaves the log for the next.
        state.log = self.log.drain();
        Ok(state)
    }

    /// The visible interactive widgets whose text contains `filter`, at most `limit`.
    pub fn ui(&mut self, filter: Option<&str>, limit: usize) -> Result<UiList, DriverError> {
        Ok(UiList::of(&self.backend.widgets(filter)?, limit))
    }

    /// A picture of `region` as a later frame paints it, scaled so that its longer side is at
    /// most `max_side` pixels, and written to `shots/<n>-<region>.png` in the session directory,
    /// which keeps the last [`SHOTS_KEPT`](shot_files::SHOTS_KEPT).
    pub fn shot(&mut self, region: &Region, max_side: NonZeroU32) -> Result<Shot, DriverError> {
        let capture = self.backend.shot(region, max_side);
        // Settles even when the shot fails, so the next call starts from a settled frame.
        self.backend.settle(&format!("the shot of {region:?}"))?;
        capture?.save(region, &mut self.shots)
    }

    /// Wait until each run asked for since the last open is over and the editor settles, its previews
    /// landed: at once for runs that ended already, and [`DriverError::NoRun`] with none asked for
    /// since the last wait that saw them over. It ends within about a tenth of a second of `timeout`,
    /// or of `given_up` answering that the caller no longer waits, whatever the editor works on
    /// meanwhile.
    pub fn wait_run(
        &mut self,
        timeout: Duration,
        given_up: &dyn Fn() -> bool,
    ) -> Result<(), DriverError> {
        self.backend.running()?;
        let start = Instant::now();
        let mut seen_over = false;
        loop {
            let slice = || timeout.saturating_sub(start.elapsed()).min(GIVE_UP_POLL);
            let settled = self.backend.settle_within("the run", slice())?;
            if settled {
                let (runs_asked, over) = self
                    .backend
                    .read(|app, _| (app.runs_asked(), app.runs_are_over()))?;
                if runs_asked == self.runs_waited {
                    return Err(DriverError::NoRun);
                }
                if over && seen_over {
                    self.runs_waited = runs_asked;
                    return Ok(());
                }
                seen_over = over;
            }
            if given_up() {
                return Err(DriverError::GivenUp);
            }
            // The frame that took the end in took the last previews in too, which convert after
            // it: a window ran it on its own, past the settle, so one more follows the end.
            if settled && seen_over {
                continue;
            }
            let left = slice();
            if left.is_zero() {
                return Err(DriverError::RunTimeout {
                    seconds: timeout.as_secs_f32(),
                });
            }
            if settled {
                // The worker posts on real time and wakes the app when it does.
                self.backend.wait_wake(left);
            }
        }
    }

    /// Play one action and settle, as palantir plays it: every locator resolves before any input
    /// goes in, and nothing between a press or modifier and its release can fail, so an error
    /// never leaves one held for the next action.
    fn play(&mut self, action: &Action) -> Result<u32, DriverError> {
        let step = format!("{action:?}");
        match action {
            Action::Play(action) => self.backend.play(action),
            Action::LoseDevice => {
                self.backend.lose_device()?;
                self.backend.settle(&step)
            }
            Action::Answer(answer) => {
                let answer = answer.clone();
                self.backend
                    .with_app(move |app, _| app.dialogs_mut().queue(answer))?;
                self.backend.settle(&step)
            }
        }
    }

    /// Copy the folder of `document` into a folder of its own in the session directory, refusing
    /// one over [`COPY_LIMIT`]. A copy that fails leaves nothing behind.
    fn copy_project(&mut self, document: &Path) -> Result<Copied, DriverError> {
        let folder = document
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        let (Some(folder), Some(name)) = (folder, document.file_name()) else {
            return Err(DriverError::NoFolder {
                path: document.to_path_buf(),
            });
        };
        // A document the load cannot read is the open's to report, as it is for one in place.
        if let Ok(paths) = io_document::paths_leaving_folder(document)
            && !paths.is_empty()
        {
            return Err(DriverError::PathsLeaveFolder {
                document: document.to_path_buf(),
                paths,
            });
        }
        let files = ProjectFiles::of(folder, COPY_LIMIT)?;
        self.copies += 1;
        let copy = self.session.join(format!("project-{}", self.copies));
        if let Err(error) = files.copy(folder, &copy) {
            remove_copy(&copy);
            return Err(error);
        }
        Ok(Copied {
            document: copy.join(name),
            folder: copy,
        })
    }
}

/// What a project folder holds, by path relative to it: the folders to make and the files to
/// copy with their bytes. A link to a file copies as the file it names. A link to nothing does not
/// copy, nor what is neither a file nor a folder, as a socket or a pipe: no document reads one.
#[derive(Debug, Default)]
struct ProjectFiles {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    bytes: u64,
}

impl ProjectFiles {
    /// Walk `root` up to the first entry past `limit`, refusing a folder that holds one, and a link
    /// to a folder, which could hold the folder itself.
    fn of(root: &Path, limit: CopyLimit) -> Result<Self, DriverError> {
        let mut found = Self::default();
        let mut pending = vec![PathBuf::new()];
        while let Some(relative) = pending.pop() {
            let dir = root.join(&relative);
            for entry in fs::read_dir(&dir).map_err(|source| io_error(&dir, source))? {
                let entry = entry.map_err(|source| io_error(&dir, source))?;
                let path = entry.path();
                let inner = relative.join(entry.file_name());
                let own = fs::entry_metadata(&entry).map_err(|source| io_error(&path, source))?;
                let metadata = if own.is_symlink() {
                    match fs::metadata(&path) {
                        Ok(target) if target.is_dir() => {
                            return Err(DriverError::LinkedFolder { path });
                        }
                        Ok(target) => target,
                        Err(source) if source.kind() == io::ErrorKind::NotFound => continue,
                        Err(source) => return Err(io_error(&path, source)),
                    }
                } else {
                    own
                };
                if metadata.is_dir() {
                    found.folders.push(inner.clone());
                    pending.push(inner);
                } else if metadata.is_file() {
                    found.bytes += metadata.len();
                    found.files.push(inner);
                }
                if found.bytes > limit.bytes
                    || found.folders.len() + found.files.len() > limit.entries
                {
                    return Err(DriverError::FolderTooLarge {
                        folder: root.to_path_buf(),
                        limit,
                    });
                }
            }
        }
        Ok(found)
    }

    /// Make the folders under `to` and copy the files from `from` into them.
    fn copy(&self, from: &Path, to: &Path) -> Result<(), DriverError> {
        fs::create_dir_all(to).map_err(|source| io_error(to, source))?;
        for folder in &self.folders {
            let target = to.join(folder);
            fs::create_dir_all(&target).map_err(|source| io_error(&target, source))?;
        }
        for file in &self.files {
            let source_path = from.join(file);
            fs::copy(&source_path, to.join(file))
                .map_err(|source| io_error(&source_path, source))?;
        }
        Ok(())
    }
}

/// Whether `path` is in `folder`, by whatever name it is reached.
fn holds(folder: &Path, path: &Path) -> bool {
    fs::resolved(path).starts_with(fs::resolved(folder))
}

/// Remove the folder of a copy no document is open from. One that stays goes with the session
/// directory.
fn remove_copy(folder: &Path) {
    if let Err(error) = fs::remove_dir_all(folder) {
        tracing::warn!(
            "darkroom: the project copy {} was not removed: {}",
            folder.display(),
            ErrorChain::new(&error)
        );
    }
}

fn io_error(path: &Path, source: io::Error) -> DriverError {
    DriverError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
pub(crate) mod internals {
    use crate::driver::action::Action;
    use crate::driver::backend::Backend;
    use crate::driver::error::ActFailure;
    use crate::driver::offscreen::Offscreen;
    use crate::driver::{ActReport, Driver};
    use crate::gui::app::App;

    impl Driver {
        /// [`Driver::act`] for a caller that waits to the end.
        pub(crate) fn play_all(&mut self, actions: &[Action]) -> Result<ActReport, ActFailure> {
            self.act(actions, &|| false)
        }

        /// The offscreen editor, for a test that reads what no report says.
        pub(crate) fn offscreen(&mut self) -> &mut Offscreen {
            match &mut self.backend {
                Backend::Offscreen(offscreen) => offscreen,
                Backend::Window(_) => unreachable!("a test drives an offscreen editor"),
            }
        }

        pub(crate) fn app(&self) -> &App {
            match &self.backend {
                Backend::Offscreen(offscreen) => offscreen.app(),
                Backend::Window(_) => unreachable!("a test drives an offscreen editor"),
            }
        }
    }
}

#[cfg(test)]
mod tests;
