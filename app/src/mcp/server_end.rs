//! [`ServerEnd`]: what ends the server, and the queue it is told through.

use std::sync::mpsc::{self, Receiver, SyncSender};

use crate::mcp::session_thread::Ended;

/// What ended the server.
#[derive(Clone, Debug)]
pub(crate) enum ServerEnd {
    /// The client closed its end of stdin or stdout.
    ClientLeft,
    /// The session ended.
    Session(Ended),
}

/// The ends the server's threads tell of, of which the first counts.
#[derive(Debug)]
pub(crate) struct ServerEnds {
    pub(crate) sender: SyncSender<ServerEnd>,
    pub(crate) receiver: Receiver<ServerEnd>,
}

/// Tells that the client left once the thread that holds it ends, by a panic too, so the server
/// never waits on for a thread that is gone.
#[derive(Debug)]
pub(crate) struct LeftOnDrop(pub(crate) SyncSender<ServerEnd>);

impl Drop for LeftOnDrop {
    fn drop(&mut self) {
        // The server already gone: no one waits for the end.
        self.0.send(ServerEnd::ClientLeft).ok();
    }
}

impl ServerEnds {
    /// Room for an end from each of the three threads that tell one: the reader, the writer and
    /// the editor's. None waits to tell it.
    const TELLERS: usize = 3;

    pub(crate) fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel(Self::TELLERS);
        Self { sender, receiver }
    }
}
