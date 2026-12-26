//! Running on a worker holding no graph is an ordinary state, not a failure: the worker skips
//! execution silently, and says at most that its event loop is on.

use super::*;

/// Every way of asking a graphless worker to do something, sink seeds, an event seed naming a node
/// it never held, starting the event loop, and these combined in one batch, runs nothing. The loop
/// started stays on.
#[tokio::test]
async fn every_seed_is_a_silent_noop() {
    let stale_event = || WorkerMessage::FireEvents {
        events: vec![ProgramEvent {
            program_id: ProgramId::from(NodeId::unique()),
            event_idx: 0,
        }],
    };
    for (batch, event_loop) in [
        (vec![TestWorker::sinks()], false),
        (vec![stale_event()], false),
        (vec![WorkerMessage::StartEventLoop], true),
        (
            vec![TestWorker::sinks(), WorkerMessage::StartEventLoop],
            true,
        ),
    ] {
        let mut w = TestWorker::over(TestGraph::new());

        w.settle(batch).await;
        let on = WorkerActivity {
            run: None,
            event_loop: true,
        };
        match (w.drain().as_slice(), event_loop) {
            ([], false) => {}
            ([WorkerReport::Activity(activity)], true) => assert_eq!(*activity, on),
            (reports, _) => panic!("{reports:?}"),
        }
    }
}
