use std::time::Instant;

use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task;

use crate::identity::program_id::ProgramId;

use crate::exec::compile::compiled_graph::CompiledGraph;
use crate::exec::program_event::ProgramEvent;
use crate::exec::report::run_reporter::RunPhase;
use crate::exec::report::run_reporter::RunReporter;
use crate::identity::NodeId;
use crate::worker::active_event_loop::ActiveEventLoop;
use crate::worker::batch_intent::{BatchIntent, LoopCommand};
use crate::worker::mailbox::{Mailbox, Taken};
use crate::worker::protocol::{WorkerMessage, WorkerReport};
use crate::worker::run_epoch::RunEpoch;
use crate::worker::worker_task::{
    EventLoop, EventLoopTransition, ReportSink, WorkerRunReporter, WorkerTask,
};

fn task_over(mailbox: &Arc<Mailbox>) -> WorkerTask {
    WorkerTask::new(Arc::clone(mailbox), ReportSink::new(|_| {}))
}

/// Every post since the last batch merges into the next, a wake whose posts were taken returns no
/// empty batch, and a shutdown ends the stream with a post waiting. Once the task drops, a post
/// fails.
#[tokio::test]
async fn next_batch_takes_every_post_since_the_last_batch() {
    let mailbox = Arc::new(Mailbox::default());
    let program_id = ProgramId::from(NodeId::unique());
    mailbox.post([WorkerMessage::Clear(1)]).unwrap();
    mailbox
        .post([WorkerMessage::RunNodes {
            program_ids: vec![program_id],
        }])
        .unwrap();
    let mut task = task_over(&mailbox);

    assert_eq!(task.next_batch().await, Taken::Batch);
    assert_eq!(task.intent.cleared, Some(1));
    assert_eq!(task.intent.seeds.program_ids, [program_id]);

    mailbox.post([WorkerMessage::StopEventLoop]).unwrap();
    mailbox
        .post([WorkerMessage::RunNodes {
            program_ids: vec![program_id, program_id],
        }])
        .unwrap();
    assert_eq!(task.next_batch().await, Taken::Batch);
    assert!(matches!(task.intent.loop_request, Some(LoopCommand::Stop)));
    assert_eq!(task.intent.cleared, None, "the first batch took the clear");
    assert_eq!(task.intent.seeds.program_ids, [program_id]);

    mailbox.post([WorkerMessage::Clear(1)]).unwrap();
    mailbox.shut_down();
    assert_eq!(task.next_batch().await, Taken::Shutdown);
    drop(task);
    assert!(mailbox.post([WorkerMessage::Clear(1)]).is_err());
}

/// The batches swap buffers rather than allocate them, an applied one included: the third batch
/// gets back the node list the first held.
#[tokio::test]
async fn an_applied_batch_hands_its_buffers_back() {
    let mailbox = Arc::new(Mailbox::default());
    let program_id = ProgramId::from(NodeId::unique());
    let run_nodes = || WorkerMessage::RunNodes {
        program_ids: vec![program_id],
    };
    let mut task = task_over(&mailbox);

    mailbox.post([run_nodes()]).unwrap();
    assert_eq!(task.next_batch().await, Taken::Batch);
    let first = task.intent.seeds.program_ids.as_ptr();
    task.apply_intent().await;

    mailbox.post([run_nodes()]).unwrap();
    assert_eq!(task.next_batch().await, Taken::Batch);
    task.apply_intent().await;
    mailbox.post([run_nodes()]).unwrap();
    assert_eq!(task.next_batch().await, Taken::Batch);
    assert_eq!(task.intent.seeds.program_ids.as_ptr(), first);
}

/// A start rebuilds and a stop stops, whatever the loop is; with neither, an owed loop is rebuilt
/// by any batch, a running one by an install alone, and one that is off by none.
#[test]
fn event_loop_transition_covers_commands_and_graph_replacement() {
    let compiled: Arc<CompiledGraph> = Arc::new(CompiledGraph::bare([]));
    let (mailbox, epoch) = (Arc::default(), RunEpoch::default());
    let states = || {
        [
            EventLoop::Off,
            EventLoop::Owed,
            EventLoop::Running(ActiveEventLoop::start(Vec::new(), &mailbox, &epoch)),
        ]
    };
    let (preserve, stop, rebuild) = (
        EventLoopTransition::Preserve,
        EventLoopTransition::Stop,
        EventLoopTransition::Rebuild,
    );
    for (request, install, expected) in [
        (None, false, [preserve, rebuild, preserve]),
        (None, true, [preserve, rebuild, rebuild]),
        (Some(WorkerMessage::StartEventLoop), false, [rebuild; 3]),
        (Some(WorkerMessage::StopEventLoop), false, [stop; 3]),
        (Some(WorkerMessage::StopEventLoop), true, [stop; 3]),
    ] {
        let label = format!("{request:?}, install {install}");
        let mut intent = BatchIntent {
            install: install.then(|| Arc::clone(&compiled)),
            ..BatchIntent::default()
        };
        if let Some(request) = request {
            intent.push(request);
        }
        let transitions =
            states().map(|event_loop| EventLoopTransition::for_intent(&intent, &event_loop));
        assert_eq!(transitions, expected, "{label}");
    }
}

/// A cancel that voids a fired event before its take still moves the epoch, which the event's
/// source waits on to fire again.
#[tokio::test]
async fn a_take_a_cancel_left_empty_moves_the_epoch() {
    let mailbox = Arc::new(Mailbox::default());
    let mut task = task_over(&mailbox);
    let epoch = task.epoch.subscribe();
    mailbox.fire(ProgramEvent {
        program_id: ProgramId::from(NodeId::from_u128(1)),
        event_idx: 0,
    });
    mailbox.cancel();
    tokio::select! {
        biased;
        taken = task.next_batch() => panic!("nothing is left to run: {taken:?}"),
        () = task::yield_now() => {}
    }
    assert!(epoch.has_changed().unwrap());
}

/// Each reported event reaches the host the moment it happens, by value and in order.
#[test]
fn worker_reporter_publishes_each_event_in_order() {
    let first_node = ProgramId::from(NodeId::unique());
    let second_node = ProgramId::from(NodeId::unique());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let reports = ReportSink::new(move |report| tx.send(report).unwrap());
    let mut reporter = WorkerRunReporter { reports: &reports };
    let at = Instant::now();
    reporter.progress(first_node, RunPhase::Started { at });
    reporter.progress(second_node, RunPhase::Failed { elapsed_secs: 0.25 });

    for (node, expected) in [
        (first_node, RunPhase::Started { at }),
        (second_node, RunPhase::Failed { elapsed_secs: 0.25 }),
    ] {
        let WorkerReport::Progress { program_id, phase } = rx.try_recv().unwrap() else {
            panic!("progress must produce a progress report");
        };
        assert_eq!((program_id, phase), (node, expected));
    }
    assert!(rx.try_recv().is_err());
}
