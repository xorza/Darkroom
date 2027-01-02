use super::*;
use crate::worker::activity::RunKind;

/// A run's progress reaches the host as it happens: the install first, then
/// the switch to a run, then the node's start and its success, and only
/// then the completion.
#[tokio::test]
async fn node_patches_stream_before_completion() {
    let mut w = TestWorker::printing("hi");
    let compiled = w.graph.program();
    let print = w.id("Print");
    w.send_many([
        WorkerMessage::Update {
            compiled: Arc::clone(&compiled),
        },
        TestWorker::sinks(),
    ]);

    let mut started = 0;
    let mut node_finished = 0;
    let mut installed = false;
    let mut exec_started = false;
    loop {
        match w.report().await {
            WorkerReport::Installed {
                compiled: program,
                cache_ram_bytes,
            } => {
                assert!(!installed, "one update installed more than once");
                assert!(Arc::ptr_eq(&program, &compiled));
                assert_eq!(
                    cache_ram_bytes, 0,
                    "the first install of a fresh worker reconciles onto an empty cache"
                );
                installed = true;
            }
            WorkerReport::Activity(WorkerActivity { run: Some(_), .. }) => {
                assert!(installed, "execution started before installation");
                assert!(!exec_started, "execution started more than once");
                exec_started = true;
            }
            WorkerReport::Progress { program_id, phase } => {
                assert!(exec_started, "node progress arrived before execution");
                assert_eq!(program_id, print, "progress names the node");
                match phase {
                    RunPhase::Started { .. } => started += 1,
                    RunPhase::Working(step) => panic!("the node reports no step: {step:?}"),
                    RunPhase::Succeeded { .. } => node_finished += 1,
                    RunPhase::Failed { .. } => panic!("the node failed"),
                }
            }
            WorkerReport::Completed(summary) => {
                assert!(installed, "completion arrived before installation");
                assert_eq!(summary.activity, WorkerActivity::default());
                assert_eq!(started, 1, "one start before completion");
                assert_eq!(node_finished, 1, "one success before completion");
                break;
            }
            WorkerReport::Activity(activity) => panic!("unexpected activity: {activity:?}"),
            WorkerReport::Cleared(_) => panic!("unexpected clear"),
            WorkerReport::Evicted { .. } => panic!("unexpected eviction"),
            WorkerReport::Ended => panic!("unexpected end"),
            WorkerReport::Fence(fence) => panic!("unexpected fence: {fence}"),
            WorkerReport::Published { .. } => panic!("unexpected value"),
            WorkerReport::Error(error) => panic!("unexpected worker error: {error}"),
        }
    }

    w.send(WorkerMessage::Clear(1));
    assert!(matches!(w.report().await, WorkerReport::Cleared(_)));
}

/// A value a node publishes reaches the host under the node's id, after its start and ahead of its
/// success, and each one it publishes, in order.
#[tokio::test]
async fn a_published_value_arrives_between_its_nodes_start_and_success() {
    let mut graph = TestGraph::new();
    graph.add("shows", |node| {
        node.sink().lambda(async_lambda!(|Invocation { ctx, .. }| {
            ctx.publish(ConstValue::Int(1).into());
            ctx.publish(ConstValue::Int(2).into());
            Ok(())
        }))
    });
    let mut w = TestWorker::over(graph);
    let shows = w.id("shows");
    w.settle([w.update(), TestWorker::sinks()]).await;
    let of_the_node: Vec<String> = w
        .drain()
        .into_iter()
        .filter_map(|report| match report {
            WorkerReport::Progress { program_id, phase } if program_id == shows => match phase {
                RunPhase::Started { .. } => Some("started".to_owned()),
                RunPhase::Succeeded { .. } => Some("succeeded".to_owned()),
                other => panic!("{other:?}"),
            },
            WorkerReport::Published { program_id, value } if program_id == shows => {
                Some(format!("{:?}", value.as_i64()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(of_the_node, ["started", "Some(1)", "Some(2)", "succeeded"]);
}

/// A → B with trivial sync lambdas, which give the run future no suspension point: nothing but
/// direct reporting gets their progress out mid-run. B records how many progress reports the host
/// has seen; A's start and success *and* B's own start must have reached it by the time B's lambda
/// runs.
///
/// The callback is the subject, so this wires a raw [`Worker`] rather than the harness.
#[tokio::test]
async fn live_patches_reach_the_host_before_downstream_nodes_run() {
    let patch_entries = Arc::new(AtomicU64::new(0));
    let seen_by_second = Arc::new(AtomicU64::new(u64::MAX));

    let mut graph = TestGraph::new();
    graph.add("first", |node| {
        node.output(DataType::Int).compute(|_| ConstValue::Int(1))
    });
    graph.add("second", |node| {
        let seen = Arc::clone(&seen_by_second);
        let entries = Arc::clone(&patch_entries);
        node.sink()
            .input(DataType::Int)
            .lambda(async_lambda!(move |_| {
                seen = Arc::clone(&seen),
                entries = Arc::clone(&entries)
            } => {
                seen.store(entries.load(Ordering::SeqCst), Ordering::SeqCst);
                Ok(())
            }))
    });
    graph.wire("first", "second");
    let compiled = graph.program();

    let entries = Arc::clone(&patch_entries);
    let (tx, mut rx) = mpsc::unbounded_channel::<WorkerReport>();
    let worker = Worker::new(move |report| {
        if let WorkerReport::Progress { .. } = &report {
            entries.fetch_add(1, Ordering::SeqCst);
        }
        tx.send(report).ok();
    });
    worker
        .send_many([WorkerMessage::Update { compiled }, TestWorker::sinks()])
        .unwrap();

    loop {
        let report = timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("worker timed out")
            .expect("worker channel closed");
        if let WorkerReport::Completed(_) = report {
            break;
        }
    }
    assert_eq!(
        seen_by_second.load(Ordering::SeqCst),
        3,
        "the first node's start and success, and the second's own start, must reach the host \
         before the second node's lambda runs"
    );
}

/// A node's steps reach the host between its start and its finish, under the node's own id. One
/// that a thread reports after the node ended still names that node, once the next one runs.
#[tokio::test]
async fn a_nodes_steps_are_reported_under_its_id() {
    const fn step(done: usize) -> NodeStep {
        NodeStep {
            label: "Counting",
            done,
            total: 3,
        }
    }
    let kept = Arc::new(Mutex::new(None));
    let mut graph = TestGraph::new();
    graph.add("first", |node| {
        let kept = Arc::clone(&kept);
        node.output(DataType::Int).lambda(async_lambda!(
            move |Invocation { ctx, outputs, .. }| { kept = Arc::clone(&kept) } => {
                let steps = ctx.steps();
                steps.report(step(1));
                steps.report(step(2));
                *kept.lock_unpoisoned() = Some(steps);
                outputs[0] = ConstValue::Int(1).into();
                Ok(())
            }
        ))
    });
    graph.add("second", |node| {
        let kept = Arc::clone(&kept);
        node.sink().input(DataType::Int).lambda(
            async_lambda!(move |_| { kept = Arc::clone(&kept) } => {
                kept.lock_unpoisoned().take().unwrap().report(step(3));
                Ok(())
            }),
        )
    });
    graph.wire("first", "second");
    let mut w = TestWorker::over(graph);
    w.settle([w.update(), TestWorker::sinks()]).await;
    let (first, second) = (w.id("first"), w.id("second"));
    let steps: Vec<_> = w
        .drain()
        .into_iter()
        .filter_map(|report| match report {
            WorkerReport::Progress { program_id, phase } => Some((
                program_id,
                match phase {
                    RunPhase::Working(step) => Some(step),
                    _ => None,
                },
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        steps,
        [
            (first, None),
            (first, Some(step(1))),
            (first, Some(step(2))),
            (first, None),
            (second, None),
            (first, Some(step(3))),
            (second, None),
        ]
    );
}

#[tokio::test]
async fn activity_is_reported_absolutely_and_in_order() {
    let mut w = TestWorker::frames();

    w.settle([w.update(), WorkerMessage::StartEventLoop]).await;

    let looping = |run| WorkerActivity {
        run,
        event_loop: true,
    };
    let mut activities = Vec::new();
    while activities.last() != Some(&looping(None)) {
        let activity = w.activity().await;
        if activities.last() != Some(&activity) {
            activities.push(activity);
        }
    }
    assert_eq!(
        activities,
        [looping(Some(RunKind::Unasked)), looping(None)],
        "the loop is on from its start, its sources' first run included"
    );

    w.settle([WorkerMessage::StopEventLoop]).await;
    while w.activity().await != WorkerActivity::default() {}
}

/// A run says whether a person asked for it: sinks and nodes are asked for, also beside a refresh;
/// a refresh, a loop's sources and a fired event start by themselves.
#[tokio::test]
async fn a_run_says_who_asked_for_it() {
    let mut w = TestWorker::frames();
    w.settle([w.update()]).await;
    let program_ids = vec![w.id("Print")];
    let nodes = || WorkerMessage::RunNodes {
        program_ids: program_ids.clone(),
    };
    let refresh = || WorkerMessage::RefreshNodes {
        program_ids: program_ids.clone(),
    };
    let fire = w.fire("Frame Event", 0);
    for (batch, kind, event_loop) in [
        (vec![TestWorker::sinks()], RunKind::Asked, false),
        (vec![nodes()], RunKind::Asked, false),
        (vec![refresh()], RunKind::Unasked, false),
        (vec![TestWorker::sinks(), refresh()], RunKind::Asked, false),
        (vec![fire], RunKind::Unasked, false),
        (vec![WorkerMessage::StartEventLoop], RunKind::Unasked, true),
    ] {
        w.drain();
        let label = format!("{batch:?}");
        w.settle(batch).await;
        let run = Some(kind);
        assert_eq!(
            w.activity().await,
            WorkerActivity { run, event_loop },
            "{label}"
        );
        let ended = w.drain().into_iter().find_map(|report| match report {
            WorkerReport::Completed(summary) => Some(summary.kind),
            _ => None,
        });
        assert_eq!(ended, run, "{label}");
    }
}
