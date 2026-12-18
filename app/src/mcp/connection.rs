//! [`Connection`]: the server over a pair of byte streams, with a thread for each.
//!
//! One thread reads and answers everything but a call; the editor's thread runs the calls in turn;
//! one thread writes; and the thread that serves waits for the client or the session to end.
//! Nothing here waits for two things at once, so no async runtime is needed. Refused: tokio's
//! stdin, a blocking read on a thread of its own that cannot be cancelled and can hang the
//! runtime's shutdown ([`Stdin`](https://docs.rs/tokio/latest/tokio/io/struct.Stdin.html)).
//!
//! The one bound is [`UNANSWERED_MAX`], the requests not yet answered. The reader waits past it, so
//! the client's pipe holds the rest; no queue holds more, so no send waits for a client that stops
//! reading, and neither the editor nor its window does. Refused: an error past the bound, which
//! loses a request a moment's wait would serve.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, BufWriter, Read as _, Stdin, Stdout, Write};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex};

use common::{CondvarExt as _, MutexExt as _, thread as threads};

use crate::mcp::protocol::{
    Body, Message, Protocol, ProtocolError, Refused, Request, RequestId, Response, Step,
};
use crate::mcp::server_end::{LeftOnDrop, ServerEnd, ServerEnds};
use crate::mcp::session_thread::{SessionThread, Tasks};

/// The requests the server holds without an answer. A client waits for most answers before it asks
/// again; the few calls an agent makes at once stay under it.
pub(crate) const UNANSWERED_MAX: usize = 16;

/// The longest line read, far over any tool's input; a longer one is skipped to its end, so the
/// line after it reads whole.
const LINE_BYTES_MAX: usize = 1 << 20;

/// Where the client's lines come from and the answers go.
#[derive(Debug)]
pub(crate) struct Connection<I, O> {
    pub(crate) input: I,
    pub(crate) output: O,
}

impl Connection<BufReader<Stdin>, BufWriter<Stdout>> {
    pub(crate) fn stdio() -> Self {
        Self {
            input: BufReader::new(io::stdin()),
            output: BufWriter::new(io::stdout()),
        }
    }
}

impl<I: BufRead + Send + 'static, O: Write + Send + 'static> Connection<I, O> {
    /// Serve `session`, whose end `ends` is told of, until the client leaves or the session ends,
    /// and say which. A call that runs as the client leaves finishes, and the ones that wait are
    /// dropped; when the session ends they get the error that says why.
    ///
    /// The thread that reads is left to the process: nothing interrupts a read of stdin.
    pub(crate) fn serve(self, session: &SessionThread, ends: ServerEnds) -> ServerEnd {
        let Self { input, output } = self;
        let ServerEnds { sender, receiver } = ends;
        // One past the answers, for the end.
        let (queue, answers) = mpsc::sync_channel(UNANSWERED_MAX + 1);
        let unanswered = Arc::new(Unanswered::new(queue));
        let writer = threads::spawn("darkroom-mcp-writer", {
            let left = LeftOnDrop(sender.clone());
            move || {
                let _left = left;
                if let Err(error) = write(&answers, output) {
                    tracing::debug!("darkroom: the MCP client stopped reading: {error}");
                }
            }
        });
        threads::spawn("darkroom-mcp-reader", {
            let unanswered = Arc::clone(&unanswered);
            let tasks = session.tasks().clone();
            let left = LeftOnDrop(sender);
            move || {
                let _left = left;
                if let Err(error) = read(input, &unanswered, &tasks) {
                    tracing::warn!("darkroom: the MCP client's input ended: {error}");
                }
            }
        });
        let end = receiver
            .recv()
            .expect("the reader tells that the client left");
        if let ServerEnd::Session(_) = end {
            session.settle();
        }
        unanswered.close();
        writer
            .join()
            .expect("the writer returns its failure, and panics on none");
        end
    }
}

/// The requests not yet answered, and the way to the writer.
#[derive(Debug)]
struct Unanswered {
    /// The requests taken in, a cancelled one until its call is done, so a request that reuses its
    /// id never gets its answer. `None` once the server ended: no request is taken or answered
    /// after that.
    waits: Mutex<Option<HashMap<RequestId, Wait>>>,
    /// The requests that may still come in; the reader waits on `freed` for one.
    free: Mutex<usize>,
    freed: Condvar,
    queue: SyncSender<Outgoing>,
}

/// Whether the client still waits for a request's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    Wanted,
    Cancelled,
}

/// One of the [`UNANSWERED_MAX`] places, given back once its answer is written or dropped.
#[derive(Debug)]
struct Permit(Arc<Unanswered>);

/// A request taken in, to be answered unless it is cancelled first.
#[derive(Debug)]
struct Pending {
    id: RequestId,
    permit: Permit,
}

/// What the writer takes.
#[derive(Debug)]
enum Outgoing {
    Answer {
        response: Response,
        /// Given back once the line is written.
        permit: Permit,
    },
    /// The last line is written: the server ends.
    End,
}

/// Whether a request is taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    Yes,
    /// A request of its id is not yet answered, or was cancelled and is not yet done.
    InFlight,
    /// The server ended.
    Ended,
}

/// What [`read_line`] read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    /// A whole line, or the last one, which may have no end.
    Whole,
    /// A line longer than [`LINE_BYTES_MAX`], skipped.
    TooLong,
    /// The input ended.
    End,
}

impl Unanswered {
    fn new(queue: SyncSender<Outgoing>) -> Self {
        Self {
            waits: Mutex::new(Some(HashMap::with_capacity(UNANSWERED_MAX))),
            free: Mutex::new(UNANSWERED_MAX),
            freed: Condvar::new(),
            queue,
        }
    }

    /// A place for one more request, once one is free.
    fn permit(self: &Arc<Self>) -> Permit {
        let mut free = self
            .freed
            .wait_while_unpoisoned(self.free.lock_unpoisoned(), |free| *free == 0);
        *free -= 1;
        Permit(Arc::clone(self))
    }

    /// Count the request of `id` as not yet answered.
    fn take(&self, id: &RequestId) -> Taken {
        match &mut *self.waits.lock_unpoisoned() {
            None => Taken::Ended,
            Some(waits) if waits.contains_key(id) => Taken::InFlight,
            Some(waits) => {
                waits.insert(id.clone(), Wait::Wanted);
                Taken::Yes
            }
        }
    }

    /// The client no longer waits for the request of `id`: a call that has not started does not
    /// run, and one that runs is not answered. One already answered has nothing to cancel.
    fn cancel(&self, id: &RequestId) {
        if let Some(waits) = &mut *self.waits.lock_unpoisoned()
            && let Some(wait) = waits.get_mut(id)
        {
            *wait = Wait::Cancelled;
        }
    }

    fn is_wanted(&self, id: &RequestId) -> bool {
        self.waits
            .lock_unpoisoned()
            .as_ref()
            .is_some_and(|waits| waits.get(id) == Some(&Wait::Wanted))
    }

    /// The request of `id` is done: free its id, and say whether its answer is wanted.
    fn release(&self, id: &RequestId) -> bool {
        self.waits
            .lock_unpoisoned()
            .as_mut()
            .is_some_and(|waits| waits.remove(id) == Some(Wait::Wanted))
    }

    /// Drop every request not yet answered, take no more, and end the writer after the answers it
    /// has.
    fn close(&self) {
        *self.waits.lock_unpoisoned() = None;
        // A writer that failed is gone already.
        self.queue.send(Outgoing::End).ok();
    }
}

impl Permit {
    /// Hand `response` to the writer, which a writer that ended drops.
    fn send(self, response: Response) {
        let queue = self.0.queue.clone();
        queue
            .send(Outgoing::Answer {
                response,
                permit: self,
            })
            .ok();
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        *self.0.free.lock_unpoisoned() += 1;
        self.0.freed.notify_one();
    }
}

impl Pending {
    /// Answer with what `work` makes, which does not run for a request cancelled before it, and is
    /// dropped for one cancelled while it runs.
    fn answer(self, work: impl FnOnce() -> Body) {
        let Self { id, permit } = self;
        let body = permit.0.is_wanted(&id).then(work);
        if permit.0.release(&id)
            && let Some(body) = body
        {
            permit.send(Response { id: Some(id), body });
        }
    }
}

/// Read requests from `input` until it or the server ends, answer each that is no call, and hand
/// the calls to the editor's thread through `tasks`.
fn read(mut input: impl BufRead, unanswered: &Arc<Unanswered>, tasks: &Tasks) -> io::Result<()> {
    let mut protocol = Protocol::default();
    let mut line = Vec::new();
    loop {
        let message = match read_line(&mut input, &mut line)? {
            Line::End => return Ok(()),
            Line::TooLong => Err(Refused {
                id: None,
                error: ProtocolError::LineTooLong {
                    max: LINE_BYTES_MAX,
                },
            }),
            Line::Whole if line.trim_ascii().is_empty() => continue,
            Line::Whole => Message::parse(&line),
        };
        let Request { id, method, params } = match message {
            Ok(Message::Request(request)) => request,
            Ok(Message::Cancelled(id)) => {
                unanswered.cancel(&id);
                continue;
            }
            Ok(Message::Other) => continue,
            Err(Refused { id, error }) => {
                let body = Body::Error(error);
                unanswered.permit().send(Response { id, body });
                continue;
            }
        };
        let permit = unanswered.permit();
        match unanswered.take(&id) {
            Taken::Yes => {}
            Taken::InFlight => {
                permit.send(Response {
                    id: Some(id),
                    body: Body::Error(ProtocolError::IdInFlight),
                });
                continue;
            }
            Taken::Ended => return Ok(()),
        }
        let pending = Pending { id, permit };
        match protocol.step(&method, params) {
            Step::Answer(body) => pending.answer(|| body),
            Step::Call { generation, job } => {
                let posted = tasks.post(move |session| {
                    pending.answer(|| Body::Tool {
                        generation,
                        answer: session.run(job),
                    });
                });
                if posted.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

/// Read the next line of `input` into `line`.
fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Line> {
    // One byte past the longest line, which its end takes when it fits.
    const READ_BYTES: u64 = LINE_BYTES_MAX as u64 + 1;
    let mut skipped = false;
    loop {
        line.clear();
        let len = input.by_ref().take(READ_BYTES).read_until(b'\n', line)?;
        let ended = line.last() == Some(&b'\n') || len <= LINE_BYTES_MAX;
        if !ended {
            skipped = true;
            continue;
        }
        return Ok(if skipped {
            Line::TooLong
        } else if len == 0 {
            Line::End
        } else {
            Line::Whole
        });
    }
}

/// Write each answer of `answers` to `output` as one line, until the server ends.
fn write(answers: &Receiver<Outgoing>, mut output: impl Write) -> io::Result<()> {
    while let Ok(Outgoing::Answer { response, permit }) = answers.recv() {
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
        drop(permit);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver};

    use common::MutexExt as _;
    use serde_json::json;

    use crate::mcp::connection::{
        LINE_BYTES_MAX, Line, Outgoing, Pending, Taken, UNANSWERED_MAX, Unanswered, read_line,
    };
    use crate::mcp::protocol::{Body, RequestId};

    fn unanswered() -> (Arc<Unanswered>, Receiver<Outgoing>) {
        let (queue, answers) = mpsc::sync_channel(UNANSWERED_MAX + 1);
        (Arc::new(Unanswered::new(queue)), answers)
    }

    /// A line as long as the bound reads whole, and one a byte longer, or of two reads, is skipped
    /// to its end, so the line after it is whole. The last line needs no end.
    #[test]
    fn a_line_over_the_bound_is_skipped_to_its_end() {
        let mut bytes = Vec::new();
        for len in [
            LINE_BYTES_MAX,
            LINE_BYTES_MAX + 1,
            2 * LINE_BYTES_MAX + 1,
            0,
        ] {
            bytes.resize(bytes.len() + len, b'x');
            bytes.push(b'\n');
        }
        bytes.extend(b"last");
        let mut input = Cursor::new(bytes);
        let mut line = Vec::new();
        let mut next = || {
            let read = read_line(&mut input, &mut line).unwrap();
            (read, if read == Line::Whole { line.len() } else { 0 })
        };
        assert_eq!(next(), (Line::Whole, LINE_BYTES_MAX + 1));
        assert_eq!(next(), (Line::TooLong, 0));
        assert_eq!(next(), (Line::TooLong, 0));
        assert_eq!(next(), (Line::Whole, 1), "an empty line");
        assert_eq!(next(), (Line::Whole, 4), "the last line has no end");
        assert_eq!(next(), (Line::End, 0));
    }

    /// A request is answered once, a cancelled one never: its work does not run when the cancel
    /// came first, and its answer is dropped when the cancel came as it ran. Each gives its place
    /// back. An id is taken once until its request is done, a cancelled one's too, and no request is
    /// taken once the server ended.
    #[test]
    fn a_cancelled_request_is_not_answered() {
        let (unanswered, answers) = unanswered();
        let free = || *unanswered.free.lock_unpoisoned();
        let pending = |id: i64| {
            let id = RequestId::Number(id);
            let permit = unanswered.permit();
            assert_eq!(unanswered.take(&id), Taken::Yes);
            Pending { id, permit }
        };
        let body = || Body::Result(json!({}));
        let answered = pending(1);
        let cancelled = [2, 3].map(pending);
        assert_eq!(unanswered.take(&RequestId::Number(1)), Taken::InFlight);
        assert_eq!(free(), UNANSWERED_MAX - 3);
        let [before, during] = cancelled;
        unanswered.cancel(&RequestId::Number(2));
        assert_eq!(unanswered.take(&RequestId::Number(2)), Taken::InFlight);
        before.answer(|| panic!("a cancelled request does not run"));
        during.answer(|| {
            unanswered.cancel(&RequestId::Number(3));
            assert_eq!(unanswered.take(&RequestId::Number(3)), Taken::InFlight);
            body()
        });
        assert_eq!(free(), UNANSWERED_MAX - 1, "the dropped answers' places");
        answered.answer(body);
        assert_eq!(free(), UNANSWERED_MAX - 1, "the answer is not written yet");
        let Ok(Outgoing::Answer { response, permit }) = answers.try_recv() else {
            panic!("the first request is answered");
        };
        assert_eq!(response.id, Some(RequestId::Number(1)));
        drop(permit);
        assert_eq!(free(), UNANSWERED_MAX);
        assert!(answers.try_recv().is_err(), "the cancelled ones are not");
        for id in [1, 2, 3] {
            assert_eq!(unanswered.take(&RequestId::Number(id)), Taken::Yes);
        }

        unanswered.close();
        assert_eq!(unanswered.take(&RequestId::Number(4)), Taken::Ended);
        assert!(matches!(answers.try_recv(), Ok(Outgoing::End)));
    }
}
