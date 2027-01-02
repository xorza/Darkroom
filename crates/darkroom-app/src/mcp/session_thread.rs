//! [`SessionThread`]: the one thread the editor lives on, and the edge where a panic in it ends
//! the session rather than unwinding through the server.

use std::any::Any;
use std::cell::Cell;
use std::fmt;
use std::mem;
use std::panic::{self, AssertUnwindSafe, PanicHookInfo};
use std::path::Path;
use std::sync::Once;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::JoinHandle;

use common::{ErrorChain, LogRing, thread as threads};
use darkroom::driver::error::DriverError;
use darkroom::driver::{Driver, OpenMode, SessionConfig};

use crate::mcp::connection::UNANSWERED_MAX;
use crate::mcp::content::{Content, ToolAnswer};
use crate::mcp::params::ParamError;
use crate::mcp::server_end::ServerEnd;

thread_local! {
    /// The message and place of this thread's last panic: the payload `catch_unwind` returns has no
    /// place.
    #[expect(clippy::disallowed_types, reason = "a panic hook takes no user data")]
    static LAST_PANIC: Cell<Option<String>> = const { Cell::new(None) };
}

const NO_MESSAGE: &str = "a panic with no message";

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

enum Posted {
    Task(Box<dyn FnOnce(&mut McpSession) + Send>),
    Stop,
}

#[derive(Debug)]
pub(crate) struct SessionGone;

/// What the editor's thread holds between jobs: the driver until the session ends, then why it
/// ended.
#[derive(Debug)]
pub(crate) enum McpSession {
    /// Boxed: the driver is over 200 bytes, beside an end reason of 24.
    Live(Box<Live>),
    Ended(Ended),
}

#[derive(Debug)]
pub(crate) struct Live {
    driver: Driver,
    /// Told when the session ends.
    ends: SyncSender<ServerEnd>,
}

/// Why a session has no driver.
#[derive(Clone, Debug)]
pub(crate) enum Ended {
    /// There never was one, for this reason.
    NotStarted(String),
    Panic(String),
    Quit,
    Closed,
}

/// A failed call, in words that tell the agent how to correct it.
#[derive(Debug)]
pub(crate) struct ToolError(pub(crate) String);

impl Tasks {
    pub(crate) fn post(
        &self,
        task: impl FnOnce(&mut McpSession) + Send + 'static,
    ) -> Result<(), SessionGone> {
        self.0
            .send(Posted::Task(Box::new(task)))
            .map_err(|_| SessionGone)
    }

    /// End the session because its window closed, and wait until its driver and session directory
    /// are gone: the process ends with the window and would leave the directory behind.
    pub(crate) fn close(&self) -> Result<(), SessionGone> {
        self.run_and_wait(|session| {
            session.end(Ended::Closed);
        })
    }

    /// Wait until the tasks posted so far are done.
    pub(crate) fn settle(&self) -> Result<(), SessionGone> {
        self.run_and_wait(|_| {})
    }

    fn run_and_wait(
        &self,
        task: impl FnOnce(&mut McpSession) + Send + 'static,
    ) -> Result<(), SessionGone> {
        let (done, wait) = mpsc::sync_channel(1);
        self.post(move |session| {
            task(session);
            done.send(()).ok();
        })?;
        wait.recv().map_err(|_| SessionGone)
    }
}

impl SessionThread {
    /// Start the editor's thread, which makes its session with `make` first and takes the tasks
    /// after it; `ends` is told the session's end, or that there never was one.
    pub(crate) fn start(
        make: impl FnOnce() -> Result<Driver, DriverError> + Send + 'static,
        ends: SyncSender<ServerEnd>,
    ) -> Self {
        let (posts, tasks) = mpsc::sync_channel(UNANSWERED_MAX);
        let thread = threads::spawn("mcp-session", move || {
            install_hook();
            run(&tasks, McpSession::start(make, ends));
        });
        Self {
            tasks: Tasks(posts),
            thread: Some(thread),
        }
    }

    pub(crate) const fn tasks(&self) -> &Tasks {
        &self.tasks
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

fn run(tasks: &Receiver<Posted>, mut session: McpSession) {
    while let Ok(Posted::Task(task)) = tasks.recv() {
        task(&mut session);
    }
}

impl McpSession {
    /// The session of the driver `make` makes, or why there is none, which `ends` is told.
    fn start(
        make: impl FnOnce() -> Result<Driver, DriverError>,
        ends: SyncSender<ServerEnd>,
    ) -> Self {
        let why = match catch(make) {
            Ok(Ok(driver)) => return Self::Live(Box::new(Live { driver, ends })),
            Ok(Err(error)) => {
                let why = Ended::NotStarted(ErrorChain::new(&error).to_string());
                tracing::error!("darkroom: {why}");
                why
            }
            Err(panic) => Ended::Panic(panic),
        };
        // The server already gone: no one waits for the end.
        ends.send(ServerEnd::Session(why.clone())).ok();
        Self::Ended(why)
    }

    /// Run `call` on the session's driver, inside the panic edge; an ended session answers why it
    /// ended. What ends the session is read here, whichever call met it: a panic, which is the
    /// call's answer too, and a quit, which the call answers in its own words.
    pub(crate) fn run(
        &mut self,
        call: impl FnOnce(&mut Driver) -> Result<Vec<Content>, ToolError>,
    ) -> ToolAnswer {
        let live = match self {
            Self::Live(live) => live,
            Self::Ended(ended) => return ToolAnswer::error(ended.to_string()),
        };
        let answered = match catch(|| call(&mut live.driver)) {
            Ok(answered) => answered,
            Err(panic) => {
                let ended = self.end(Ended::Panic(panic));
                return ToolAnswer::error(format!("{ended}. Report the panic."));
            }
        };
        if live.driver.has_quit() {
            self.end(Ended::Quit);
        }
        match answered {
            Ok(content) => ToolAnswer {
                content,
                is_error: false,
            },
            Err(ToolError(message)) => ToolAnswer::error(message),
        }
    }

    /// End a live session for `why`, and tell the server once its driver is dropped; why it ended,
    /// with what the drop panicked with. One that ended already keeps its first reason.
    fn end(&mut self, why: Ended) -> Ended {
        let Live { driver, ends } = match mem::replace(self, Self::Ended(why.clone())) {
            Self::Live(live) => *live,
            Self::Ended(first) => {
                *self = Self::Ended(first.clone());
                return first;
            }
        };
        let why = match catch(move || drop(driver)) {
            Ok(()) => why,
            Err(panic) => why.after_drop_panicked(panic),
        };
        *self = Self::Ended(why.clone());
        // The server already gone: no one waits for the end.
        ends.send(ServerEnd::Session(why.clone())).ok();
        why
    }
}

/// Run `f` inside the panic edge, or say what it panicked with.
fn catch<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    // An older panic, caught elsewhere, does not answer for this one.
    LAST_PANIC.take();
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| panic_text(&*payload))
}

/// Keep the message and place of each panic of this process, ahead of the hook set before, which
/// still runs.
fn install_hook() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let prev = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            // A thread that panics as its locals are dropped has no slot left, and a panic here
            // would abort.
            LAST_PANIC
                .try_with(|last| last.set(Some(record(info))))
                .ok();
            prev(info);
        }));
    });
}

fn record(info: &PanicHookInfo<'_>) -> String {
    let message = info.payload_as_str().unwrap_or(NO_MESSAGE);
    let place = info
        .location()
        .map_or_else(String::new, |location| format!(" at {location}"));
    format!("{message}{place}")
}

/// What `payload`, just caught on this thread, says: the hook's record with its place, else its
/// own text, as a panic resumed from another thread runs no hook.
fn panic_text(payload: &(dyn Any + Send)) -> String {
    LAST_PANIC.take().unwrap_or_else(|| {
        payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| NO_MESSAGE.to_owned())
    })
}

impl Ended {
    /// This end, once the driver's drop panicked with `panic`: the worker's own panic, which the
    /// drop resumes, so after a panic of the editor's it names the cause.
    fn after_drop_panicked(self, panic: String) -> Self {
        match self {
            Self::Panic(first) if first != panic => Self::Panic(format!("{first}, after {panic}")),
            Self::NotStarted(_) | Self::Panic(_) | Self::Quit | Self::Closed => Self::Panic(panic),
        }
    }
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotStarted(why) => write!(f, "the session did not start: {why}"),
            Self::Panic(panic) => write!(f, "the session ended when the editor panicked: {panic}"),
            Self::Quit => f.write_str("the session ended when the editor quit"),
            Self::Closed => f.write_str("the session ended when its window closed"),
        }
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

impl From<ParamError> for ToolError {
    fn from(error: ParamError) -> Self {
        Self(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::panic;

    use crate::mcp::session_thread::{Ended, catch, install_hook, panic_text};

    /// A panic reads with its place, one resumed from another thread, which runs no hook, as its
    /// own text, and never as an older one; a payload that is no text says so.
    #[test]
    fn a_caught_panic_says_what_it_was() {
        install_hook();
        let line = line!() + 1;
        let here = catch(|| panic!("here")).unwrap_err();
        let place = format!("here at {}:{line}:", file!());
        assert!(here.starts_with(&place), "{here}");
        for resumed in [
            catch(|| panic::resume_unwind(Box::new("worker".to_owned()))),
            catch(|| panic::resume_unwind(Box::new("worker"))),
        ] {
            assert_eq!(resumed.unwrap_err(), "worker");
        }
        assert_eq!(panic_text(&7_u8), "a panic with no message");
        assert_eq!(catch(|| 7), Ok(7));
    }

    /// The driver's drop resumes the worker's panic: it is the end of a session that ended for
    /// another reason, and the cause beside a panic of the editor's, named once.
    #[test]
    fn a_drop_that_panics_names_the_cause() {
        for (why, text) in [
            (Ended::Quit, "node"),
            (Ended::Closed, "node"),
            (
                Ended::Panic("worker exited".to_owned()),
                "worker exited, after node",
            ),
            (Ended::Panic("node".to_owned()), "node"),
        ] {
            assert_eq!(
                why.after_drop_panicked("node".to_owned()).to_string(),
                format!("the session ended when the editor panicked: {text}")
            );
        }
    }
}
