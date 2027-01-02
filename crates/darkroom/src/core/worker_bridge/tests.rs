use std::future;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use scenarium::internals::calls::Calls;
use scenarium::internals::test_graph::TestGraph;
use scenarium::{
    Binding, CacheFlushUnsupported, CompiledGraph, Compiler, ConstValue, CustomTypeId, EventLambda,
    EventPort, Graph, GraphSet, InputPort, NodeId, PortId, ProgramId, RunKind, RunSummary,
    WorkerActivity, WorkerError, WorkerMessage, WorkerReport, system_library,
    worker_events_library,
};

use crate::core::wake;
use crate::core::worker_bridge::test_internals::HeldRun;
use crate::core::worker_bridge::{Arrival, WorkerBridge};
use crate::core::worker_outbox::WorkerOutbox;
use crate::core::worker_outbox::test_internals::{PATIENCE, reports_until};

/// A bridge, the outbox it posts into, and the wakes it sends.
struct Rig {
    outbox: Arc<WorkerOutbox>,
    woken: Receiver<()>,
    bridge: WorkerBridge,
}

impl Rig {
    fn new() -> Self {
        let (wake, woken) = wake::test_internals::channel();
        let bridge = WorkerBridge::new(wake, PATIENCE);
        Self {
            outbox: Arc::clone(&bridge.outbox),
            bridge,
            woken,
        }
    }

    /// Install `compiled` and send `run`, numbered `fence`.
    fn run(&mut self, compiled: &Arc<CompiledGraph>, run: WorkerMessage, fence: u64) {
        self.bridge.post([
            WorkerMessage::Update {
                compiled: Arc::clone(compiled),
            },
            run,
            WorkerMessage::Fence(fence),
        ]);
    }

    fn reports_until(&mut self, last: impl Fn(&WorkerReport) -> bool) -> Vec<WorkerReport> {
        reports_until(&self.woken, |into| self.bridge.drain(into), last)
    }
}

fn compile(graph: &TestGraph) -> Arc<CompiledGraph> {
    Arc::new(Compiler::default().compile(&graph.graphs, &graph.library, &[]))
}

/// A quit ends the event loop and waits for the worker's last words, the idle and its end, before
/// the runtime goes away.
#[test]
fn a_drop_waits_for_the_worker_to_end() {
    let mut library = system_library();
    library.merge(worker_events_library());
    let library = library.build();
    let mut graph = Graph::default();
    let frame = graph.add(library.by_name("Frame Event").unwrap().into());
    let print = graph.add(library.by_name("Print").unwrap().into());
    // At 0 Hz the event never fires, so nothing is reported past the loop's start.
    graph.set_input_binding(
        InputPort::new(frame, PortId::new(1)),
        Binding::from(ConstValue::Float(0.0)),
    );
    graph.set_input_binding(
        InputPort::new(print, PortId::new(1)),
        Binding::from(ConstValue::String("tick".to_string())),
    );
    graph.subscribe(EventPort::new(frame, PortId::new(2)), print);
    let compiled = Arc::new(Compiler::default().compile(&GraphSet::from(graph), &library, &[]));
    let mut rig = Rig::new();
    rig.run(&compiled, WorkerMessage::StartEventLoop, 1);
    let started = rig.reports_until(|report| matches!(report, WorkerReport::Fence(1)));
    assert!(
        started.iter().any(|report| matches!(
            report,
            WorkerReport::Completed(summary)
                if summary.activity == WorkerActivity { run: None, event_loop: true }
        )),
        "{started:?}"
    );

    let Rig {
        outbox,
        woken,
        bridge,
    } = rig;
    drop(bridge);
    let left = reports_until(
        &woken,
        |into| outbox.drain(into),
        |report| matches!(report, WorkerReport::Ended),
    );
    assert!(
        matches!(
            left.as_slice(),
            [
                WorkerReport::Activity(WorkerActivity {
                    run: None,
                    event_loop: false
                }),
                WorkerReport::Ended
            ]
        ),
        "{left:?}"
    );
}

/// A run asked for beside a live event loop rebuilds the loop once: the source initializes for the
/// start and for the run.
#[test]
fn a_run_beside_a_live_loop_initializes_its_sources_once() {
    let sourced = Calls::default();
    let mut graph = TestGraph::new();
    graph.add("source", |node| {
        let sourced = sourced.clone();
        node.event("tick", EventLambda::new(|_| Box::pin(future::pending())))
            .observes(move |_| sourced.bump())
    });
    graph.add("subscriber", |node| node.sink().observes(|_| {}));
    graph.subscribe("source", 0, "subscriber");
    let compiled = compile(&graph);
    let mut rig = Rig::new();
    for (fence, ask) in [
        (1, WorkerMessage::StartEventLoop),
        (2, WorkerMessage::RunSinks),
    ] {
        rig.run(&compiled, ask, fence);
        rig.reports_until(|report| matches!(report, WorkerReport::Fence(over) if *over == fence));
        assert_eq!(sourced.count(), usize::try_from(fence).unwrap());
    }
}

/// A post fails once the worker task is gone, and then no report can ever arrive.
#[test]
#[should_panic(expected = "the worker ended while the host still ran")]
fn a_post_to_a_dead_worker_panics_instead_of_reading_as_queued() {
    let mut rig = Rig::new();
    let compiled = Arc::new(CompiledGraph::default());
    rig.run(&compiled, WorkerMessage::RunSinks, 1);

    // Stop the worker the way shutdown does, then keep issuing commands.
    let Rig { bridge, .. } = &mut rig;
    bridge
        .runtime
        .as_ref()
        .expect("the bridge lives")
        .block_on(bridge.worker.exit(PATIENCE))
        .expect("worker task joins cleanly");

    bridge.post([WorkerMessage::StopEventLoop]);
}

/// Cancel Run stops the run in flight and what follows it: `held` waits until it is cancelled, and
/// `after`, which reads it, does not run. An edit's cancel of a refresh does neither to a run asked
/// for: `held` is let go and `after` runs.
#[test]
fn a_cancel_stops_the_run_in_flight_and_what_follows_it() {
    for by_edit in [false, true] {
        let mut held = HeldRun::new();
        let mut rig = Rig::new();
        rig.run(&held.compiled, WorkerMessage::RunSinks, 1);
        held.wait_entered();
        if by_edit {
            rig.bridge.cancel_refresh();
            held.release();
        } else {
            rig.bridge.cancel_run();
        }

        let reports = rig.reports_until(|report| matches!(report, WorkerReport::Completed(_)));
        let cancelled = reports
            .iter()
            .any(|report| matches!(report, WorkerReport::Completed(summary) if summary.cancelled));
        assert_eq!(cancelled, !by_edit);
        assert_eq!(held.after.count(), usize::from(by_edit));
    }
}

/// A worker error records its status line and a cancelled run its node count; a run that ends and
/// the other reports record nothing.
#[test]
fn an_arriving_report_records_its_error_and_its_cancel() {
    let node_id = NodeId::from_u128(2);
    let type_id = CustomTypeId::from_u128(1);
    let arrivals = [
        WorkerReport::Error(WorkerError::Flush {
            failures: Vec::new(),
            unsupported: vec![CacheFlushUnsupported {
                program_id: ProgramId::from(node_id),
                type_id,
            }],
        }),
        WorkerReport::Completed(Box::new(RunSummary {
            cancelled: true,
            executed_node_count: 3,
            ..RunSummary::default()
        })),
        WorkerReport::Completed(Box::default()),
        WorkerReport::Activity(WorkerActivity {
            run: Some(RunKind::Asked),
            event_loop: false,
        }),
        WorkerReport::Cleared(1),
    ]
    .map(|report| Arrival::of(&report));
    assert_eq!(
        arrivals,
        [
            Some(Arrival::Error(format!(
                "cache flush wrote nothing for 1 node(s): {}",
                CacheFlushUnsupported {
                    program_id: ProgramId::from(node_id),
                    type_id,
                }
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

/// A worker that panicked takes the editor down with its own panic, at the first drain after it,
/// as no run ends any more, or at the drop where none comes.
#[test]
fn the_host_resumes_the_worker_panic() {
    let mut graph = TestGraph::new();
    graph.add("boom", |node| {
        node.sink().lambda(scenarium::async_lambda!(|_| {
            panic!("node lambda failed")
        }))
    });
    let compiled = compile(&graph);
    let resumed = |ends: &mut dyn FnMut()| {
        let payload = panic::catch_unwind(AssertUnwindSafe(ends)).expect_err("it panics");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"node lambda failed"));
    };

    let mut drained = Rig::new();
    drained.run(&compiled, WorkerMessage::RunSinks, 1);
    resumed(&mut || {
        drained.reports_until(|_| false);
    });

    let mut dropped = Rig::new();
    dropped.run(&compiled, WorkerMessage::RunSinks, 1);
    reports_until(
        &dropped.woken,
        |into| dropped.outbox.drain(into),
        |report| matches!(report, WorkerReport::Ended),
    );
    let mut bridge = Some(dropped.bridge);
    resumed(&mut || drop(bridge.take()));
}

/// A node that does not return holds the quit for its patience and no longer: the drop comes back
/// while the blocking body still waits. The body then ends, so no thread outlives the test.
#[test]
fn a_quit_leaves_a_node_that_does_not_return() {
    use std::sync::Mutex;
    use std::sync::mpsc;

    use common::{MutexExt, task};

    let (entered, has_entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (returned, has_returned) = mpsc::channel();
    let released = Arc::new(Mutex::new(released));
    let mut bridge = WorkerBridge::new(wake::internals::noop(), Duration::from_millis(50));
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
    let compiled = Compiler::default().compile(&graph.graphs, &graph.library, &[]);
    bridge.post([
        WorkerMessage::Update {
            compiled: Arc::new(compiled),
        },
        WorkerMessage::RunSinks,
    ]);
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
