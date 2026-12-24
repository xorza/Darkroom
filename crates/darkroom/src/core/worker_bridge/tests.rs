use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use scenarium::{
    Binding, Compiler, ConstValue, EventPort, ExecError, Graph, GraphSet, InputPort, NodeId,
    PortId, ProgramId, RunSummary, WorkerActivity, WorkerError, WorkerReport, system_library,
    worker_events_library,
};

use crate::core::wake;
use crate::core::wake::Wake;
use crate::core::worker_bridge::{Arrival, WorkerBridge};

/// Past what any test's worker needs to end in.
const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn drop_waits_for_worker_idle_before_runtime_shutdown() {
    let wake_count = Arc::new(AtomicUsize::new(0));
    let wake: Wake = {
        let wake_count = Arc::clone(&wake_count);
        Arc::new(move || {
            wake_count.fetch_add(1, Ordering::SeqCst);
        })
    };
    let bridge = WorkerBridge::new(wake, PATIENCE);

    let mut library = system_library();
    library.merge(worker_events_library());
    let library = library.build();
    let mut graph = Graph::default();
    let frame = graph.add(library.by_name("Frame Event").unwrap().into());
    let print = graph.add(library.by_name("Print").unwrap().into());
    graph.set_input_binding(
        InputPort::new(frame, PortId::new(1)),
        Binding::from(ConstValue::Float(0.0)),
    );
    graph.set_input_binding(
        InputPort::new(print, PortId::new(1)),
        Binding::from(ConstValue::String("tick".to_string())),
    );
    graph.subscribe(EventPort::new(frame, PortId::new(2)), print);
    let compiled = Compiler::default()
        .compile(&GraphSet::from(graph), &library)
        .into();
    bridge
        .install(compiled)
        .expect("worker accepts the program");
    bridge
        .start_event_loop()
        .expect("worker accepts the event-loop start");

    let started_by = Instant::now() + Duration::from_secs(5);
    loop {
        let mut reports = VecDeque::new();
        bridge.drain(&mut reports);
        if reports.into_iter().any(|report| {
            matches!(
                report,
                WorkerReport::Completed(summary) if summary.activity == WorkerActivity::EventLoop
            )
        }) {
            break;
        }
        assert!(
            Instant::now() < started_by,
            "worker did not start its event loop"
        );
        thread::yield_now();
    }
    // A report is posted before its wake fires, so seeing one says nothing about its wake having
    // landed. Settling the count against every report posted makes the drop delta below mean the
    // shutdown wake, not a straggler. It does settle: the FPS event is disabled at 0 Hz, so its
    // lambda parks forever and no further report is produced until shutdown.
    let delivered = bridge.reports.posts();
    let settle_by = Instant::now() + Duration::from_secs(5);
    while wake_count.load(Ordering::SeqCst) < delivered {
        assert!(
            Instant::now() < settle_by,
            "only {} of {delivered} posted reports woke the host",
            wake_count.load(Ordering::SeqCst),
        );
        thread::yield_now();
    }
    assert_eq!(
        wake_count.load(Ordering::SeqCst),
        delivered,
        "every wake belongs to a report the worker posted"
    );

    drop(bridge);

    assert_eq!(
        wake_count.load(Ordering::SeqCst),
        delivered + 1,
        "shutdown reports the worker idle, and wakes the host for it, before the runtime goes away"
    );
}

#[test]
fn commands_report_a_dead_worker_instead_of_reading_as_queued() {
    // A send only fails once the worker task is gone, and then no report can ever arrive.
    let mut bridge = WorkerBridge::new(wake::internals::noop(), PATIENCE);
    assert!(bridge.run_sinks().is_ok(), "a live worker takes commands");

    // Stop the worker the way shutdown does, then keep issuing commands.
    bridge
        .runtime
        .as_ref()
        .expect("the bridge lives")
        .block_on(bridge.worker.exit(PATIENCE))
        .expect("worker task joins cleanly");

    assert!(
        bridge.run_sinks().is_err(),
        "a run command to a dead worker must not read as accepted"
    );
    assert!(
        bridge.start_event_loop().is_err(),
        "nor an event-loop start"
    );
}

/// Cancel Run stops the run in flight and what follows it: `held` waits until it is cancelled, and
/// `after`, which reads it, does not run. An edit's cancel of a refresh does neither to a run asked
/// for: `held` is let go and `after` runs.
#[test]
fn a_cancel_stops_the_run_in_flight_and_what_follows_it() {
    use scenarium::internals::calls::Calls;
    use scenarium::internals::test_graph::TestGraph;
    use scenarium::{DataType, Invocation, InvokeError};
    use tokio::sync::{Notify, mpsc};
    use tokio::time;

    for by_edit in [false, true] {
        let release = Arc::new(Notify::new());
        let (entered, mut has_entered) = mpsc::unbounded_channel();
        let calls = Calls::default();
        let mut graph = TestGraph::new();
        graph.add("held", |node| {
            let release = Arc::clone(&release);
            node.output(DataType::Int).lambda(scenarium::async_lambda!(
                move |Invocation { ctx, outputs, .. }| {
                    entered = entered.clone(),
                    release = Arc::clone(&release)
                } => {
                    let cancel = ctx.cancel_flag();
                    entered.send(()).unwrap();
                    let let_go = release.notified();
                    tokio::pin!(let_go);
                    while time::timeout(Duration::from_millis(1), &mut let_go).await.is_err() {
                        if cancel.is_cancelled() {
                            return Err(InvokeError::Cancelled);
                        }
                    }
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
        graph.wire("held", "after");
        let bridge = WorkerBridge::new(wake::internals::noop(), PATIENCE);
        let compiled = Compiler::default().compile(&graph.graphs, &graph.library);
        bridge.install(Arc::new(compiled)).unwrap();
        bridge.run_sinks().unwrap();
        has_entered.blocking_recv().expect("the run starts");
        if by_edit {
            bridge.cancel_refresh();
            release.notify_one();
        } else {
            bridge.cancel_run();
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        let cancelled = 'ended: loop {
            assert!(Instant::now() < deadline, "the run ends");
            let mut reports = VecDeque::new();
            bridge.drain(&mut reports);
            for report in reports {
                if let WorkerReport::Completed(summary) = report {
                    break 'ended summary.cancelled;
                }
            }
            thread::yield_now();
        };
        assert_eq!(cancelled, !by_edit);
        assert_eq!(calls.count(), usize::from(by_edit));
    }
}

/// A worker error records its status line and a cancelled run its node count; a run that ends and
/// the other reports record nothing.
#[test]
fn an_arriving_report_records_its_error_and_its_cancel() {
    let node_id = NodeId::from_u128(2);
    let arrivals = [
        WorkerReport::Error(WorkerError::Exec {
            error: ExecError::NodeSeedNotFound {
                program_id: ProgramId::from(node_id),
            },
        }),
        WorkerReport::Completed(Arc::new(RunSummary {
            cancelled: true,
            executed_node_count: 3,
            ..RunSummary::default()
        })),
        WorkerReport::Completed(Arc::default()),
        WorkerReport::Activity(WorkerActivity::Executing),
        WorkerReport::Cleared,
    ]
    .map(|report| Arrival::of(&report));
    assert_eq!(
        arrivals,
        [
            Some(Arrival::Error(format!(
                "execution failed: node seed {:?} not found in the compiled program",
                ProgramId::from(node_id)
            ))),
            Some(Arrival::Cancelled {
                executed_node_count: 3
            }),
            None,
            None,
            None,
        ]
    );
}

/// A worker that panicked takes the editor down with its own panic: dropping the bridge resumes
/// it. The wake's sender closes once the worker task and its callback are gone, which proves the
/// panic ended the task without a wait.
#[test]
fn dropping_the_bridge_resumes_the_worker_panic() {
    use std::panic::{self, AssertUnwindSafe};

    use scenarium::internals::test_graph::TestGraph;
    use tokio::sync::oneshot;
    use tokio::time::timeout;

    let (alive, ended) = oneshot::channel::<()>();
    let wake: Wake = Arc::new(move || {
        let _alive = &alive;
    });
    let bridge = WorkerBridge::new(wake, PATIENCE);
    let mut graph = TestGraph::new();
    graph.add("boom", |node| {
        node.sink().lambda(scenarium::async_lambda!(|_| {
            panic!("node lambda failed")
        }))
    });
    let compiled = Compiler::default().compile(&graph.graphs, &graph.library);
    bridge.install(Arc::new(compiled)).unwrap();
    bridge.run_sinks().unwrap();
    bridge
        .runtime
        .as_ref()
        .expect("the bridge lives")
        .block_on(async { timeout(Duration::from_secs(5), ended).await })
        .expect("the worker task did not end")
        .expect_err("the wake's sender closes unused");

    let payload = panic::catch_unwind(AssertUnwindSafe(move || drop(bridge)))
        .expect_err("the drop resumes the worker's panic");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"node lambda failed"));
}

/// A node that does not return holds the quit for its patience and no longer: the drop comes back
/// while the blocking body still waits. The body then ends, so no thread outlives the test.
#[test]
fn a_quit_leaves_a_node_that_does_not_return() {
    use std::sync::Mutex;
    use std::sync::mpsc;

    use common::{MutexExt, task};
    use scenarium::internals::test_graph::TestGraph;

    let (entered, has_entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (returned, has_returned) = mpsc::channel();
    let released = Arc::new(Mutex::new(released));
    let bridge = WorkerBridge::new(wake::internals::noop(), Duration::from_millis(50));
    let mut graph = TestGraph::new();
    graph.add("stuck", |node| {
        node.sink().lambda(scenarium::async_lambda!(
            move |_| { entered = entered.clone(), returned = returned.clone(), released = Arc::clone(&released) } => {
                task::run_blocking(move || {
                    entered.send(()).unwrap();
                    released.lock_unpoisoned().recv().unwrap();
                    returned.send(()).unwrap();
                })
                .await
                .unwrap();
                Ok(())
            }
        ))
    });
    let compiled = Compiler::default().compile(&graph.graphs, &graph.library);
    bridge.install(Arc::new(compiled)).unwrap();
    bridge.run_sinks().unwrap();
    has_entered
        .recv_timeout(Duration::from_secs(5))
        .expect("the node runs");

    drop(bridge);
    assert_eq!(has_returned.try_recv(), Err(mpsc::TryRecvError::Empty));
    release.send(()).unwrap();
    has_returned
        .recv_timeout(Duration::from_secs(5))
        .expect("the body ends once released");
}
