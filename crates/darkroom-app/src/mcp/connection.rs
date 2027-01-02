//! [`Connection`]: the server over a pair of byte streams, with a thread for each.
//!
//! One thread reads and answers all but a call; the editor's thread runs the calls in turn; one
//! thread writes; and the serving thread waits for the client or the session to end. Nothing waits
//! for two things at once, so no async runtime is needed. Refused: tokio's stdin, a blocking read
//! on a thread of its own that cannot be cancelled and can hang the runtime's shutdown
//! ([`Stdin`](https://docs.rs/tokio/latest/tokio/io/struct.Stdin.html)).
//!
//! What it holds is bounded by [`UNANSWERED_MAX`]. The reader waits past it, so the client's pipe
//! holds the rest and no send waits for a client that stops reading. Refused: an error past the
//! bound, which loses a request a moment's wait would serve.
//!
//! Its end is bounded by [`LAST_ANSWERS_WAIT`]: the answers made by then are written, and a client
//! that stopped reading does not hold the process.

use std::collections::HashMap;
use std::convert::Infallible;
use std::io::{self, BufRead, BufReader, BufWriter, Read as _, Stdin, Stdout, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use common::{CondvarExt as _, MutexExt as _, thread as threads};

use crate::mcp::protocol::{
    Body, Message, Protocol, ProtocolError, Refused, Request, RequestId, Response, Step,
};
use crate::mcp::server_end::{LeftOnDrop, ServeUntil, ServerEnd, ServerEnds};
use crate::mcp::session_thread::Tasks;

/// The requests the server holds without an answer; a client waits for most answers before it
/// asks again.
pub(crate) const UNANSWERED_MAX: usize = 16;

/// The longest line read, far over any tool's input; a longer one is skipped to its end, so the
/// line after it reads whole.
const LINE_BYTES_MAX: usize = 1 << 20;

/// How long the server's end waits for its last answers to be written, far over what a client that
/// reads takes.
pub(crate) const LAST_ANSWERS_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub(crate) struct Connection<I, O> {
    pub(crate) input: I,
    pub(crate) output: O,
    /// [`LAST_ANSWERS_WAIT`], shorter in tests.
    pub(crate) last_answers_wait: Duration,
}

impl Connection<BufReader<Stdin>, BufWriter<Stdout>> {
    #[expect(
        clippy::bufreader_stdin,
        reason = "the lock it asks for is not `Send`, and the reader's thread takes the input"
    )]
    pub(crate) fn stdio() -> Self {
        Self {
            input: BufReader::new(io::stdin()),
            output: BufWriter::new(io::stdout()),
            last_answers_wait: LAST_ANSWERS_WAIT,
        }
    }
}

impl<I: BufRead + Send + 'static, O: Write + Send + 'static> Connection<I, O> {
    /// Serve the session `tasks` reaches, whose end `ends` is told of, for as long as `until` says,
    /// and say what ended it. A call that runs as the client leaves is told to stop and the ones
    /// that wait are dropped; when the session ends they get the error that says why.
    ///
    /// The thread that reads is left to the process, as nothing interrupts a read of stdin, and so
    /// is the one that writes past [`LAST_ANSWERS_WAIT`].
    pub(crate) fn serve(self, tasks: &Tasks, ends: ServerEnds, until: ServeUntil) -> ServerEnd {
        let Self {
            input,
            output,
            last_answers_wait,
        } = self;
        let ServerEnds { sender, receiver } = ends;
        // One past the answers, for the end.
        let (queue, answers) = mpsc::sync_channel(UNANSWERED_MAX + 1);
        let unanswered = Arc::new(Unanswered::new(queue));
        // Nothing is sent: the writer's end disconnects it.
        let (writing, written) = mpsc::sync_channel::<Infallible>(0);
        let writer = threads::spawn("mcp-writer", {
            let left = LeftOnDrop(sender.clone());
            move || {
                let _held = (left, writing);
                if let Err(error) = write(&answers, output) {
                    tracing::debug!("darkroom: the MCP client stopped reading: {error}");
                }
            }
        });
        threads::spawn("mcp-reader", {
            let unanswered = Arc::clone(&unanswered);
            let tasks = tasks.clone();
            let left = LeftOnDrop(sender);
            move || {
                let _left = left;
                if let Err(error) = read(input, &unanswered, &tasks) {
                    tracing::warn!("darkroom: the MCP client's input ended: {error}");
                }
            }
        });
        let end = receiver
            .iter()
            .find(|end| until.ends_at(end))
            .expect("the reader tells that the client left");
        if !matches!(end, ServerEnd::ClientLeft) {
            // The calls that wait answer why it ended; a thread that is gone holds none.
            tasks.settle().ok();
        }
        unanswered.close();
        match written.recv_timeout(last_answers_wait) {
            Ok(never) => match never {},
            Err(RecvTimeoutError::Disconnected) => writer
                .join()
                .expect("the writer returns its failure, and panics on none"),
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!("darkroom: the MCP client reads no answer; the last ones are lost");
            }
        }
        end
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    Wanted,
    Cancelled,
}

/// One of the [`UNANSWERED_MAX`] places, given back once its answer is written or dropped.
#[derive(Debug)]
struct Permit(Arc<Unanswered>);

#[derive(Debug)]
struct Pending {
    id: RequestId,
    permit: Permit,
}

#[derive(Debug)]
enum Outgoing {
    Answer { response: Response, permit: Permit },
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    Yes,
    /// A request of its id is not yet answered, or was cancelled and is not yet done.
    InFlight,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Whole,
    TooLong,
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

    fn permit(self: &Arc<Self>) -> Permit {
        let mut free = self
            .freed
            .wait_while_unpoisoned(self.free.lock_unpoisoned(), |free| *free == 0);
        *free -= 1;
        Permit(Arc::clone(self))
    }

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
    /// dropped for one cancelled while it runs. `work` is told what says whether its answer is
    /// given up, by a cancel or by the server's end.
    fn answer(self, work: impl FnOnce(&dyn Fn() -> bool) -> Body) {
        let Self { id, permit } = self;
        let given_up = || !permit.0.is_wanted(&id);
        let body = (!given_up()).then(|| work(&given_up));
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
            Step::Answer(body) => pending.answer(|_| body),
            Step::Call { generation, call } => {
                let posted = tasks.post(move |session| {
                    pending.answer(|given_up| Body::Tool {
                        generation,
                        answer: session.run(|driver| call.run(driver, given_up)),
                    });
                });
                if posted.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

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

    /// A line as long as the bound reads whole; a longer one is skipped to its end, so the next
    /// line is whole. The last line needs no end.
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
    /// came first and its answer is dropped when it came mid-run. Each gives its place back. An id
    /// is taken once until its request is done, and none is taken once the server ended.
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
        before.answer(|_| panic!("a cancelled request does not run"));
        during.answer(|given_up| {
            assert!(!given_up());
            unanswered.cancel(&RequestId::Number(3));
            assert!(given_up());
            assert_eq!(unanswered.take(&RequestId::Number(3)), Taken::InFlight);
            body()
        });
        assert_eq!(free(), UNANSWERED_MAX - 1, "the dropped answers' places");
        answered.answer(|_| body());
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

        pending(4).answer(|given_up| {
            assert!(!given_up());
            unanswered.close();
            assert!(given_up(), "no one waits once the server ended");
            body()
        });
        assert_eq!(unanswered.take(&RequestId::Number(5)), Taken::Ended);
        assert!(matches!(answers.try_recv(), Ok(Outgoing::End)));
    }
}
