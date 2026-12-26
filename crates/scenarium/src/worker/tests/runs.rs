use super::*;
use crate::exec::error::ExecError;
use crate::worker::activity::RunKind;

/// The frame counter advances once per firing, and every firing runs the
/// whole subscribed cone.
#[tokio::test]
async fn each_frame_event_runs_the_subscribed_cone() {
    let mut w = TestWorker::frames();
    w.settle([w.update()]).await;
    w.send(w.fire("Frame Event", 0));

    for expected in ["1", "2", "3"] {
        if expected != "1" {
            w.send(w.fire("Frame Event", 0));
        }
        let run = w.run().await;
        assert_eq!(run.executed_node_count, 3);
        assert_eq!(run.logs(), [expected]);
    }
}

#[tokio::test]
async fn events_are_deduplicated() {
    let mut w = TestWorker::frames();
    w.settle([w.update()]).await;

    let event = w.graph.event("Frame Event", 0);
    w.send(WorkerMessage::FireEvents {
        events: vec![event, event, event],
    });

    assert_eq!(w.run().await.logs(), ["1"]);
}

#[tokio::test]
async fn sink_seeds_run_the_sink() {
    let mut w = TestWorker::printing("hello");
    w.send_many([w.update(), TestWorker::sinks()]);

    let run = w.run().await;

    assert_eq!(run.executed_node_count, 1);
    assert_eq!(run.logs(), ["hello"]);
}

/// Node seeds end-to-end: the seed overrides a compiled disabled node and
/// the worker runs only its cone — the sink `Print` panics if reached.
#[tokio::test]
async fn node_seeds_override_a_disabled_node_and_run_only_its_cone() {
    let mut graph = TestGraph::sample();
    graph.never("mult");
    graph.never("Print");
    graph.cache_all(CacheMode::NEVER);
    graph.disable("sum");
    let mut w = TestWorker::over(graph);
    let sum = w.id("sum");

    w.send_many([
        w.update(),
        WorkerMessage::RunNodes {
            program_ids: vec![sum],
        },
    ]);

    let run = w.run().await;
    assert_eq!(
        run.ran(),
        ["get_a", "get_b", "sum"],
        "only the disabled sum's cone ran"
    );
    assert!(
        w.graph.graph().find(sum.node_id()).unwrap().disabled,
        "execution does not mutate the authoring graph"
    );
}

/// A compiled disabled sink must not participate in an ordinary sink run.
/// Every body panics if it executes.
#[tokio::test]
async fn a_disabled_sink_stays_out_of_sink_runs() {
    let mut graph = TestGraph::sample();
    graph.never_all();
    graph.disable("Print");
    let mut w = TestWorker::over(graph);

    w.send_many([w.update(), TestWorker::sinks()]);

    let run = w.run().await;
    assert_eq!(run.executed_node_count, 0);
    assert!(run.missing_inputs().is_empty());
}

#[tokio::test]
async fn a_cancel_with_no_active_run_does_not_reach_the_next_one() {
    let mut w = TestWorker::printing("hi");

    w.worker.cancel();
    w.send_many([w.update(), TestWorker::sinks()]);

    let run = w.run().await;
    assert!(!run.cancelled, "an idle cancel affected the next run");
    assert_eq!(run.executed_node_count, 1, "the run completed in full");
}

/// A cancel stops the run in flight and voids the run posted behind it: `gate` holds the first
/// run until the test lets it go, a second run waits in the mailbox meanwhile, and after the
/// cancel the first reports cancelled and the second never starts.
#[tokio::test]
async fn a_cancel_stops_the_run_in_flight_and_voids_the_one_posted_behind_it() {
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let calls = Calls::default();
    let mut graph = TestGraph::new();
    graph.add("gate", |node| {
        let (entered, release, calls) = (Arc::clone(&entered), Arc::clone(&release), calls.clone());
        node.sink().lambda(async_lambda!(
            move |_| { entered = Arc::clone(&entered), release = Arc::clone(&release), calls = calls.clone() } => {
                calls.bump();
                entered.notify_one();
                release.notified().await;
                Ok(())
            }
        ))
    });
    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), TestWorker::sinks()]);
    timeout(PATIENCE, entered.notified())
        .await
        .expect("the first run did not start");

    w.send(TestWorker::sinks());
    w.worker.cancel();
    release.notify_one();

    let run = w.run().await;
    assert!(run.cancelled);
    w.assert_no_run().await;
    assert_eq!(calls.count(), 1);
}

/// An edit's cancel takes back a refresh and leaves a run asked for: held in `gate`, the sinks' run
/// goes on to `after`, and the refresh posted meanwhile runs behind it. The same gate held by a
/// refresh is cancelled, and `after` does not run.
#[tokio::test]
async fn a_cancelled_refresh_leaves_a_run_asked_for() {
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let calls = Calls::default();
    let mut graph = TestGraph::new();
    graph.add("gate", |node| {
        let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
        node.output(DataType::Int).lambda(async_lambda!(
            move |Invocation { outputs, .. }| {
                entered = Arc::clone(&entered),
                release = Arc::clone(&release)
            } => {
                entered.notify_one();
                release.notified().await;
                outputs[0] = ConstValue::Int(1).into();
                Ok(())
            }
        ))
    });
    graph.add("after", |node| {
        let calls = calls.clone();
        node.sink()
            .input(DataType::Int)
            .observes(move |_| calls.bump())
    });
    graph.add("preview", |node| node.returns(1));
    graph.wire("gate", "after");
    let mut w = TestWorker::over(graph);
    let [after, preview] = ["after", "preview"].map(|name| w.id(name));
    let refresh = |program_id| WorkerMessage::RefreshNodes {
        program_ids: vec![program_id],
    };

    w.send_many([w.update(), TestWorker::sinks()]);
    timeout(PATIENCE, entered.notified()).await.unwrap();
    w.worker.cancel_refresh();
    w.send_many([w.update(), refresh(preview)]);
    release.notify_one();
    let run = w.run().await;
    assert!(!run.cancelled);
    assert_eq!(calls.count(), 1);
    assert_eq!(w.run().await.ran(), ["preview"]);

    w.send(refresh(after));
    timeout(PATIENCE, entered.notified()).await.unwrap();
    w.worker.cancel_refresh();
    release.notify_one();
    assert!(w.run().await.cancelled);
    assert_eq!(calls.count(), 1);
}

/// A `Sync` sent behind a run is acknowledged only after the run reported:
/// the completion is already queued when `settle` returns.
#[tokio::test]
async fn sync_fires_after_exec() {
    let mut w = TestWorker::frames();

    w.settle([w.update()]).await;
    w.settle([w.fire("Frame Event", 0)]).await;

    assert!(
        w.drain()
            .iter()
            .any(|report| matches!(report, WorkerReport::Completed(_))),
        "the run completed before the sync was acknowledged"
    );
}

/// A fence is answered once the run before it reported, by a worker with nothing to run, and for a
/// run a cancel took back, on whichever side of the take it landed.
#[tokio::test]
async fn a_fence_is_answered_once_what_was_asked_before_it_is_over() {
    let mut w = TestWorker::printing("once");
    let until_fence = async |w: &mut TestWorker| {
        let mut completed = 0;
        loop {
            match w.report().await {
                WorkerReport::Completed(_) => completed += 1,
                WorkerReport::Fence(fence) => return (completed, fence),
                _ => {}
            }
        }
    };
    w.send_many([w.update(), TestWorker::sinks(), WorkerMessage::Fence(1)]);
    assert_eq!(until_fence(&mut w).await, (1, 1));
    w.send(WorkerMessage::Fence(2));
    assert_eq!(until_fence(&mut w).await, (0, 2));
    w.send_many([TestWorker::sinks(), WorkerMessage::Fence(3)]);
    w.worker.cancel();
    assert_eq!(until_fence(&mut w).await.1, 3);
}

/// A run refused beside a loop's start leaves the loop owed: with no post behind it, the sources
/// run by themselves.
#[tokio::test]
async fn a_refused_run_leaves_the_loop_started_beside_it_owed() {
    let mut w = TestWorker::frames();
    let absent = ProgramId::from(NodeId::from_u128(0xdead));
    let looping = |run| WorkerActivity {
        run,
        event_loop: true,
    };
    w.send_many([
        w.update(),
        WorkerMessage::RunNodes {
            program_ids: vec![absent],
        },
        WorkerMessage::StartEventLoop,
    ]);
    let installed = w.report().await;
    assert!(
        matches!(installed, WorkerReport::Installed { .. }),
        "{installed:?}"
    );
    assert_eq!(w.activity().await, looping(Some(RunKind::Asked)));
    assert_eq!(w.activity().await, looping(None));
    let refused = w.report().await;
    assert!(
        matches!(
            refused,
            WorkerReport::Error(WorkerError::Exec {
                error: ExecError::NodeSeedNotFound { program_id }
            }) if program_id == absent
        ),
        "{refused:?}"
    );
    assert_eq!(w.activity().await, looping(Some(RunKind::Unasked)));
    assert_eq!(w.activity().await, looping(None), "the run completed");
}
