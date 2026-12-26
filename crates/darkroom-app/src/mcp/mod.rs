//! The editor as an MCP server over stdio, for an agent to open projects in, click through and
//! look at. `crates/darkroom/AGENTS.md`, "The editor harness", holds the decisions.

mod connection;
mod content;
mod params;
mod protocol;
mod server_end;
mod session_thread;
mod tool;

use std::convert::Infallible;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;

use common::{ErrorChain, LogRing, thread as threads};
use darkroom::RunConfig;
use darkroom::driver::{DisplayKind, Driver, SessionConfig, session_dir};
use glam::UVec2;
use palantir::SystemScale;

use crate::mcp::connection::{Connection, LAST_ANSWERS_WAIT};
use crate::mcp::server_end::{ServeUntil, ServerEnd, ServerEnds};
use crate::mcp::session_thread::{Ended, SessionThread};

/// Serve the editor in an offscreen window of `size` physical pixels at `scale`, on `document`
/// or a new one, until the client leaves or the editor ends, its logs kept in `log`. See
/// `crates/darkroom/AGENTS.md`, "The process is the session".
pub(crate) fn serve_headless(
    document: Option<PathBuf>,
    size: UVec2,
    scale: SystemScale,
    log: LogRing,
) -> ExitCode {
    let config = SessionConfig {
        display: DisplayKind::Gpu,
        size,
        scale,
    };
    sweep();
    let ends = ServerEnds::new();
    let session = SessionThread::start(
        move || session_thread::launch(config, log, document.as_deref()),
        ends.sender.clone(),
    );
    match Connection::stdio().serve(session.tasks(), ends, ServeUntil::SessionOrClient) {
        ServerEnd::ClientLeft
        | ServerEnd::WindowClosed
        | ServerEnd::Session(Ended::Quit | Ended::Closed) => ExitCode::SUCCESS,
        ServerEnd::NotStarted | ServerEnd::Session(Ended::Panic(_)) => ExitCode::FAILURE,
    }
}

/// Clear what killed sessions left, on a thread of its own, as one can be 20,000 files. The process
/// does not wait for it: a removal cut off is a later start's to finish.
fn sweep() {
    threads::spawn("mcp-sweep", session_dir::sweep_left);
}

/// Run the editor's window `config` describes on this, the main thread, and serve it from another
/// until the window closes, its logs kept in `log`. The window stays when the client leaves or the
/// session ends, as a quit from the server would discard the person's edits; a session that does
/// not start or that ends tells each call why. The process ends once the last answers are written, or
/// past [`LAST_ANSWERS_WAIT`].
pub(crate) fn serve_window(config: RunConfig, log: LogRing) -> ExitCode {
    sweep();
    let (sessions, session) = mpsc::sync_channel(1);
    let ends = ServerEnds::new();
    let window = ends.sender.clone();
    // Nothing is sent: the server's end disconnects it.
    let (serving, served) = mpsc::sync_channel::<Infallible>(0);
    let run = darkroom::run_driven(config, move |link| {
        let session = SessionThread::start(move || Driver::window(link, log), ends.sender.clone());
        let tasks = session.tasks().clone();
        // The session comes back past the run, to end before the process, and outlives the client,
        // as the window can show a copy it holds.
        sessions
            .send(session)
            .expect("the main thread takes the session once the window is gone");
        // Detached: the process ends with the window whatever the server is doing.
        threads::spawn("mcp-server", move || {
            let _serving = serving;
            let end = Connection::stdio().serve(&tasks, ends, ServeUntil::ClientOrWindow);
            if matches!(end, ServerEnd::ClientLeft) {
                tracing::info!("darkroom: the MCP client left; the window stays");
            }
        });
    });
    // The window is gone. Its session ends before the process, so its directory goes with it; a
    // window that did not open made none.
    if let Ok(session) = session.recv() {
        session
            .tasks()
            .close()
            .expect("the session's thread runs until this drops it");
        // A server whose client left is gone, and hears nothing.
        window.send(ServerEnd::WindowClosed).ok();
        served.recv_timeout(LAST_ANSWERS_WAIT).ok();
    }
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("darkroom: {}", ErrorChain::new(&error));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
