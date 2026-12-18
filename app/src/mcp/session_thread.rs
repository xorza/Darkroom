//! [`SessionThread`]: the one thread the editor lives on, and the edge where a panic in it ends
//! the session, which the server ends with, rather than unwinding through the server.

use std::collections::HashMap;
use std::fmt;
use std::mem;
use std::panic::{self, AssertUnwindSafe, PanicHookInfo};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle, ThreadId};

use common::{ErrorChain, LogRing, MutexExt as _, thread as threads};
use darkroom::driver::error::DriverError;
use darkroom::driver::{Driver, OpenMode, SessionConfig};

use crate::mcp::connection::UNANSWERED_MAX;
use crate::mcp::content::{Content, ToolAnswer};
use crate::mcp::server_end::ServerEnd;

/// The last panic of each editor thread, by thread, which the panic hook writes. The hook is the
/// process's own, so its record is a global too: installed once, in front of the hook before it.
static PANICS: OnceLock<Mutex<HashMap<ThreadId, Option<String>>>> = OnceLock::new();

/// A tool's work on the session, answered with its content or the error the agent reads.
pub(crate) struct Job(Box<RunJob>);

type RunJob = dyn FnOnce(&mut Session) -> Result<Vec<Content>, ToolError> + Send;

/// The thread that owns the editor; the server hands it tasks in turn. The editor's types hold
/// `Rc`s and a GPU device, so they never leave the thread they are made on.
#[derive(Debug)]
pub(crate) struct SessionThread {
    tasks: Tasks,
    /// Joined on drop: the process does not exit while the editor's GPU device and worker are
    /// still being torn down, which crashes the driver.
    thread: Option<JoinHandle<()>>,
}

/// The way to the editor's thread. It holds a task for each request the server takes, so a post
/// waits only beside a close or a stop.
#[derive(Debug, Clone)]
pub(crate) struct Tasks(SyncSender<Posted>);

/// What the editor's thread takes.
enum Posted {
    Task(Box<dyn FnOnce(&mut Session) + Send>),
    /// The server is done with the session.
    Stop,
}

/// The editor's thread ended, and takes no task.
#[derive(Debug)]
pub(crate) struct SessionGone;

/// What the editor's thread holds between jobs: the driver until the session ends, then why it
/// ended.
#[derive(Debug)]
pub(crate) enum Session {
    /// Boxed: the driver is over 200 bytes, beside an end reason of 24.
    Live(Box<Live>),
    Ended(Ended),
}

/// A session that has not ended.
#[derive(Debug)]
pub(crate) struct Live {
    driver: Driver,
    /// Told when the session ends, so the server ends with it.
    ends: SyncSender<ServerEnd>,
}

/// Why a session ended.
#[derive(Clone, Debug)]
pub(crate) enum Ended {
    /// The editor panicked, with this message and location.
    Panic(String),
    /// An action asked the editor to quit, as File ▸ Quit or Ctrl+Q do.
    Quit,
    /// The window the session drove closed.
    Closed,
}

/// A failed call, in words that tell the agent how to correct it.
#[derive(Debug)]
pub(crate) struct ToolError(pub(crate) String);

impl Job {
    pub(crate) fn new(
        run: impl FnOnce(&mut Session) -> Result<Vec<Content>, ToolError> + Send + 'static,
    ) -> Self {
        Self(Box::new(run))
    }
}

impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Job")
    }
}

impl Tasks {
    /// Run `task` on the editor's thread, after the tasks before it.
    pub(crate) fn post(
        &self,
        task: impl FnOnce(&mut Session) + Send + 'static,
    ) -> Result<(), SessionGone> {
        self.0
            .send(Posted::Task(Box::new(task)))
            .map_err(|_| SessionGone)
    }
}

impl SessionThread {
    /// Start the editor's thread on the session `make` makes there, whose end `ends` is told, or
    /// the error that kept the session from starting. It blocks until the session starts.
    pub(crate) fn start(
        make: impl FnOnce() -> Result<Driver, DriverError> + Send + 'static,
        ends: SyncSender<ServerEnd>,
    ) -> Result<Self, DriverError> {
        let (posts, tasks) = mpsc::sync_channel(UNANSWERED_MAX);
        let (started, startup) = mpsc::sync_channel(1);
        let thread = threads::spawn("darkroom-mcp-session", move || {
            let _panics = PanicRecord::register();
            let driver = match make() {
                Ok(driver) => driver,
                Err(error) => {
                    started.send(Err(error)).ok();
                    return;
                }
            };
            started.send(Ok(())).ok();
            run(&tasks, Session::Live(Box::new(Live { driver, ends })));
        });
        let session = Self {
            tasks: Tasks(posts),
            thread: Some(thread),
        };
        // A thread that ends before it answers panicked, which the hook printed.
        startup
            .recv()
            .expect("the editor's thread panicked as the session started")?;
        Ok(session)
    }

    pub(crate) const fn tasks(&self) -> &Tasks {
        &self.tasks
    }

    /// End the session because its window closed, and wait until its driver, with the session
    /// directory, is gone: the process ends with the window, and would leave the directory
    /// behind. A session that already ended has nothing to end.
    pub(crate) fn close(&self) {
        self.run_and_wait(|session| session.end(Ended::Closed));
    }

    /// Wait until the tasks posted so far have run.
    pub(crate) fn settle(&self) {
        self.run_and_wait(|_| {});
    }

    fn run_and_wait(&self, task: impl FnOnce(&mut Session) + Send + 'static) {
        let (done, wait) = mpsc::sync_channel(1);
        let posted = self.tasks.post(move |session| {
            task(session);
            done.send(()).ok();
        });
        if posted.is_ok() {
            wait.recv().ok();
        }
    }
}

impl Drop for SessionThread {
    fn drop(&mut self) {
        // A thread that ended takes no stop.
        self.tasks.0.send(Posted::Stop).ok();
        if let Some(thread) = self.thread.take() {
            // A panic on the way out already reached the hook and stderr.
            thread.join().ok();
        }
    }
}

/// An offscreen driver of `config` on `document`, or on a new document for none, whose logs `log`
/// keeps.
pub(crate) fn launch(
    config: SessionConfig,
    log: LogRing,
    document: Option<&Path>,
) -> Result<Driver, DriverError> {
    let mut driver = Driver::new(config, log)?;
    if let Some(document) = document {
        driver.open(document, OpenMode::InPlace)?;
    }
    Ok(driver)
}

/// Run tasks until the server stops the session.
fn run(tasks: &Receiver<Posted>, mut session: Session) {
    while let Ok(Posted::Task(task)) = tasks.recv() {
        task(&mut session);
    }
}

impl Session {
    /// Run `job` inside the panic edge: a panic is the call's answer and the session's end.
    pub(crate) fn run(&mut self, job: Job) -> ToolAnswer {
        match panic::catch_unwind(AssertUnwindSafe(|| job.0(self))) {
            Ok(Ok(content)) => ToolAnswer {
                content,
                is_error: false,
            },
            Ok(Err(ToolError(message))) => ToolAnswer::error(message),
            Err(_) => {
                let panic = take_panic();
                let answer = ToolAnswer::error(format!(
                    "the editor panicked: {panic}. The session is closed and the server ends with \
                     it; report the panic."
                ));
                self.end(Ended::Panic(panic));
                answer
            }
        }
    }

    /// The session's driver, or the error that says how the session ended.
    pub(crate) fn driver(&mut self) -> Result<&mut Driver, ToolError> {
        match self {
            Self::Live(live) => Ok(&mut live.driver),
            Self::Ended(Ended::Panic(panic)) => Err(ToolError(format!(
                "the session ended when the editor panicked: {panic}; the server is ending"
            ))),
            Self::Ended(Ended::Quit) => Err(ToolError(
                "the session ended when an action quit the editor; the server is ending"
                    .to_string(),
            )),
            Self::Ended(Ended::Closed) => Err(ToolError(
                "the session ended when its window closed; the server is ending".to_string(),
            )),
        }
    }

    /// Open `project` where `mode` says, or a new document for none, in place of the open one.
    /// A project that does not open leaves the open one as it was.
    pub(crate) fn open(
        &mut self,
        project: Option<&Path>,
        mode: OpenMode,
    ) -> Result<&mut Driver, ToolError> {
        let driver = self.driver()?;
        match project {
            Some(project) => driver.open(project, mode)?,
            None => driver.new_document()?,
        }
        Ok(driver)
    }

    /// End the session an action quit, as a window closes when its editor quits.
    pub(crate) fn quit(&mut self) {
        self.end(Ended::Quit);
    }

    /// End a live session for `why`, and tell the server once its driver is dropped. A drop that
    /// panics ends it by that panic, unless a panic ended it already: that state is broken, and
    /// the first panic is the cause. A session already ended keeps the reason it ended for.
    fn end(&mut self, why: Ended) {
        let Live { driver, ends } = match mem::replace(self, Self::Ended(why.clone())) {
            Self::Live(live) => *live,
            ended @ Self::Ended(_) => {
                *self = ended;
                return;
            }
        };
        let dropped = panic::catch_unwind(AssertUnwindSafe(move || drop(driver)));
        let why = match why {
            Ended::Quit | Ended::Closed if dropped.is_err() => Ended::Panic(take_panic()),
            why => why,
        };
        *self = Self::Ended(why.clone());
        // The server already gone: no one waits for the end.
        ends.send(ServerEnd::Session(why)).ok();
    }
}

/// The panic record's entry for the thread that registered it, removed when that thread ends.
#[derive(Debug)]
struct PanicRecord(ThreadId);

impl PanicRecord {
    /// Record this thread's panics from now on, installing the hook on the first call.
    fn register() -> Self {
        let id = thread::current().id();
        let panics = PANICS.get_or_init(|| {
            let previous = panic::take_hook();
            panic::set_hook(Box::new(move |info| {
                record(info);
                previous(info);
            }));
            Mutex::default()
        });
        panics.lock_unpoisoned().insert(id, None);
        Self(id)
    }
}

impl Drop for PanicRecord {
    fn drop(&mut self) {
        if let Some(panics) = PANICS.get() {
            panics.lock_unpoisoned().remove(&self.0);
        }
    }
}

/// The panic the hook recorded on this thread, a registered one, since the last take.
fn take_panic() -> String {
    PANICS
        .get()
        .and_then(|panics| {
            panics
                .lock_unpoisoned()
                .get_mut(&thread::current().id())
                .and_then(Option::take)
        })
        .unwrap_or_else(|| "a panic the hook did not see".to_string())
}

/// Keep the message and location of a panic on a registered thread: the payload `catch_unwind`
/// returns has no location.
fn record(info: &PanicHookInfo<'_>) {
    let Some(panics) = PANICS.get() else {
        return;
    };
    if let Some(slot) = panics.lock_unpoisoned().get_mut(&thread::current().id()) {
        let message = info.payload_as_str().unwrap_or("a panic with no message");
        let location = info
            .location()
            .map_or_else(String::new, |location| format!(" at {location}"));
        *slot = Some(format!("{message}{location}"));
    }
}

impl fmt::Debug for Posted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Task(_) => "Task",
            Self::Stop => "Stop",
        })
    }
}

impl From<DriverError> for ToolError {
    fn from(error: DriverError) -> Self {
        Self(ErrorChain::new(&error).to_string())
    }
}
