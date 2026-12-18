//! The editor as an MCP server over stdio, for an agent to open projects in, click through and
//! look at. `darkroom/AGENTS.md`, "The editor harness", holds the decisions.

mod connection;
mod content;
mod params;
mod protocol;
mod server_end;
mod session_thread;
mod tool;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, mpsc};

use common::{ErrorChain, LogRing, thread as threads};
use darkroom::RunConfig;
use darkroom::driver::{DisplayKind, Driver, SessionConfig};
use glam::UVec2;
use palantir::SystemScale;

use crate::mcp::connection::Connection;
use crate::mcp::server_end::{ServerEnd, ServerEnds};
use crate::mcp::session_thread::{Ended, SessionThread};

/// Serve the editor in an offscreen window of `size` physical pixels at `scale`, on `document`
/// or a new one, until the client leaves or the editor ends, its logs kept in `log`. The process
/// is the session: `darkroom/AGENTS.md`, "The editor harness", "The process is the session".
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
    let ends = ServerEnds::new();
    let started = SessionThread::start(
        move || session_thread::launch(config, log, document.as_deref()),
        ends.sender.clone(),
    );
    let session = match started {
        Ok(started) => started,
        Err(error) => {
            tracing::error!("darkroom: {}", ErrorChain::new(&error));
            return ExitCode::FAILURE;
        }
    };
    match Connection::stdio().serve(&session, ends) {
        ServerEnd::ClientLeft | ServerEnd::Session(Ended::Quit | Ended::Closed) => {
            ExitCode::SUCCESS
        }
        ServerEnd::Session(Ended::Panic(_)) => ExitCode::FAILURE,
    }
}

/// Run the editor's window `config` describes on this, the main thread, and serve it from another
/// until the window closes, its logs kept in `log`. The server ends when the client leaves or the
/// session ends; the window stays for the person at it, whose edits a quit from the server would
/// discard.
pub(crate) fn serve_window(config: RunConfig, log: LogRing) -> ExitCode {
    let (sessions, session) = mpsc::sync_channel(1);
    let run = darkroom::run_driven(config, move |link| {
        // Detached: the server reads stdin, which nothing interrupts, so the process ends with
        // the window whatever the server is doing. The session comes back here to end first.
        threads::spawn("darkroom-mcp", move || {
            let ends = ServerEnds::new();
            let started =
                SessionThread::start(move || Driver::window(link, log), ends.sender.clone());
            let session = match started {
                Ok(session) => Arc::new(session),
                Err(error) => {
                    let error = ErrorChain::new(&error);
                    tracing::error!("darkroom: the MCP session did not start: {error}");
                    return;
                }
            };
            sessions.send(Arc::clone(&session)).ok();
            match Connection::stdio().serve(&session, ends) {
                ServerEnd::ClientLeft => {
                    tracing::info!("darkroom: the MCP client left; the window stays");
                }
                ServerEnd::Session(ended) => {
                    tracing::info!("darkroom: the MCP session ended: {ended:?}");
                }
            }
        });
    });
    // The window is gone. A session that started ends before the process, so its directory goes
    // with it; one that did not start dropped the sender.
    if let Ok(session) = session.recv() {
        session.close();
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
