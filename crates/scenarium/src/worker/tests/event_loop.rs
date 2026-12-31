use super::*;

/// The whole loop lifecycle end to end. The second run is the one an event *lambda* drove, as the
/// bootstrap is already accounted for, so this covers the lambda reaching the worker's execute path
/// through its mailbox.
///
/// The lambda then fires as fast as it can, and `settle` sends `StopEventLoop` and waits for its
/// `Sync`: the command is observed within a bounded time rather than starved by the event stream.
#[tokio::test]
async fn start_then_stop() {
    let mut w = TestWorker::frames();

    w.settle([w.update(), WorkerMessage::StartEventLoop]).await;

    // The bootstrap run initializes the event source and logs nothing; the
    // loop's first firing then runs the whole cone.
    assert!(w.run().await.logs().is_empty());
    let fired = w.run().await;
    assert_eq!(fired.executed_node_count, 3);
    assert_eq!(fired.logs().len(), 1);

    w.drain();
    w.settle([WorkerMessage::StopEventLoop]).await;
    w.drain();
    w.assert_no_run().await;
}

#[tokio::test]
async fn stopping_a_loop_that_is_not_running_is_a_noop() {
    let w = TestWorker::over(TestGraph::new());

    w.settle([WorkerMessage::StopEventLoop]).await;
}

/// A batch triggering both an execution and `StartEventLoop` runs execute once and publishes one
/// completion. A sink-only graph arms no event, so the loop fires nothing, removing
/// lambda-driven runs as a confounder while still exercising the rebuild transition.
#[tokio::test]
async fn sink_seeds_with_start_event_loop_complete_once() {
    let mut w = TestWorker::printing("hi");

    w.send_many([
        w.update(),
        TestWorker::sinks(),
        WorkerMessage::StartEventLoop,
    ]);

    assert_eq!(w.run().await.logs(), ["hi"]);
    w.assert_no_run().await;
}

/// Either message arriving while the loop runs stops and rebuilds it, rather than panicking or
/// leaking it: an `Update` restarts the loop over the new program, and a second `StartEventLoop` is
/// idempotent. Both leave a loop that still fires.
#[tokio::test]
async fn update_or_a_second_start_rebuilds_a_running_loop() {
    for by_update in [false, true] {
        let mut w = TestWorker::frames();

        w.settle([w.update(), WorkerMessage::StartEventLoop]).await;
        w.drain();
        w.run().await;

        let restart = if by_update {
            w.update()
        } else {
            WorkerMessage::StartEventLoop
        };
        w.settle([restart]).await;
        w.drain();
        assert_eq!(
            w.run().await.executed_node_count,
            3,
            "the loop rebuilt by_update={by_update} still runs the whole cone"
        );
    }
}

/// A firing runs only the subscriber and never re-initializes the event sources: `source_b`'s
/// lambda is not invoked again because `source_a` ticked.
#[tokio::test]
async fn a_fired_event_does_not_reinitialize_the_event_sources() {
    let (a_calls, b_calls, subscriber_calls) =
        (Calls::default(), Calls::default(), Calls::default());
    let a_notify = Arc::new(Notify::new());
    let b_notify = Arc::new(Notify::new());

    let mut graph = TestGraph::new();
    for (name, notify, counter) in [
        ("source_a", &a_notify, &a_calls),
        ("source_b", &b_notify, &b_calls),
    ] {
        let notify = Arc::clone(notify);
        let counter = counter.clone();
        graph.add(name, move |node| {
            node.event(
                "tick",
                EventLambda::new(move |_state| {
                    let notify = Arc::clone(&notify);
                    async move { notify.notified().await }
                }),
            )
            .lambda(async_lambda!(move |_| { counter = counter.clone() } => {
                counter.bump();
                Ok(())
            }))
        });
    }
    let counter = subscriber_calls.clone();
    graph.add("subscriber", move |node| {
        node.sink()
            .lambda(async_lambda!(move |_| { counter = counter.clone() } => {
                counter.bump();
                Ok(())
            }))
    });
    graph.subscribe("source_a", 0, "subscriber");
    graph.subscribe("source_b", 0, "subscriber");

    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), WorkerMessage::StartEventLoop]);

    let bootstrap = w.run().await;
    assert_eq!(bootstrap.ran(), ["source_a", "source_b"]);
    assert_eq!(subscriber_calls.count(), 0);

    a_notify.notify_one();
    let fired = w.run().await;
    assert_eq!(fired.ran(), ["subscriber"], "only the subscriber re-ran");
    assert_eq!(a_calls.count(), 1);
    assert_eq!(b_calls.count(), 1);
    assert_eq!(subscriber_calls.count(), 1);

    w.settle([WorkerMessage::StopEventLoop]).await;
}

/// An event lambda's panic ends the worker with it, as a func lambda's does, even while a
/// sibling source posts once per batch, a post ready at every wake: `exit` hands the panic back
/// for the host to resume.
#[tokio::test]
async fn an_event_lambda_panic_ends_the_worker_with_it() {
    let mut w = TestWorker::frames();
    w.graph.edit_func("Frame Event", |func| {
        func.event_lambdas[0] = EventLambda::new(|_state| async { panic!("event loop stopped") });
        func.event_lambdas[1] = EventLambda::new(|_state| async {});
    });
    w.graph.subscribe("Frame Event", 1, "Print");

    w.send_many([w.update(), WorkerMessage::StartEventLoop]);
    w.ended().await;

    assert_panicked_with(w.worker.exit(PATIENCE).await, "event loop stopped");
    assert!(w.worker.send(WorkerMessage::Clear(1)).is_err());
}

/// An install voids an event fired before it whose emitter it drops: a fire of `Frame Event`
/// merged with an install of a graph that lacks it runs nothing, where the planner
/// would have looked for an emitter the program does not hold.
#[tokio::test]
async fn a_fire_before_an_update_that_drops_its_emitter_runs_nothing() {
    let mut w = TestWorker::frames();
    w.settle([w.update()]).await;
    let fire = w.fire("Frame Event", 0);
    w.graph.remove("Frame Event");

    w.settle_without_run([fire, w.update()]).await;
    w.sync().await;
}

/// An edit does not take a fired event with it, which nothing would fire again: merged with an
/// install that keeps its emitter it runs its subscriber once, and with a stop as well, never.
#[tokio::test]
async fn an_event_fired_before_an_update_runs_over_the_new_program() {
    for (stop, runs) in [(false, 1), (true, 0)] {
        let calls = Calls::default();
        let mut graph = TestGraph::new();
        graph.add("source", |node| node.event("tick", on(&Arc::default())));
        graph.add("subscriber", |node| {
            let calls = calls.clone();
            node.sink().observes(move |_| calls.bump())
        });
        graph.subscribe("source", 0, "subscriber");
        let w = TestWorker::over(graph);
        w.settle([w.update(), WorkerMessage::StartEventLoop]).await;
        assert_eq!(calls.count(), 0);

        let stop_loop = stop.then_some(WorkerMessage::StopEventLoop);
        let edit = [w.fire("source", 0), w.update()];
        w.settle(edit.into_iter().chain(stop_loop)).await;
        w.sync().await;
        assert_eq!(calls.count(), runs, "stopped: {stop}");
    }
}

/// A batch that stops the loop voids the events fired into it: the loop that fired them is gone.
#[tokio::test]
async fn a_stop_voids_the_events_fired_beside_it() {
    let mut w = TestWorker::frames();
    w.settle([w.update()]).await;

    w.settle_without_run([w.fire("Frame Event", 0), WorkerMessage::StopEventLoop])
        .await;
}

/// An event that fires at each notify of `tick`.
fn on(tick: &Arc<Notify>) -> EventLambda {
    let tick = Arc::clone(tick);
    EventLambda::new(move |_state| {
        let tick = Arc::clone(&tick);
        async move { tick.notified().await }
    })
}

/// Ticks `tick` and reads on to the run it fires, which runs `subscriber` alone.
async fn assert_fires(w: &mut TestWorker, tick: &Notify) {
    w.drain();
    tick.notify_one();
    assert_eq!(w.run().await.ran(), ["subscriber"]);
}

/// A cancel that lands in a run that rebuilds a running loop, before the source ran again, leaves
/// the loop owed: the next batch runs the source, or a batch of nothing does when none comes, and a
/// stop ends it, idle. The source's body runs once at the start and once more at the rebuild.
#[tokio::test]
async fn a_cancel_in_a_rebuild_leaves_the_loop_owed() {
    #[derive(Debug, Clone, Copy)]
    enum Behind {
        Update,
        Nothing,
        Stop,
    }
    for (behind, source_calls) in [(Behind::Update, 2), (Behind::Nothing, 2), (Behind::Stop, 1)] {
        let [tick, gate_entered, release] = [(); 3].map(|()| Arc::new(Notify::new()));
        let [calls, others] = [(); 2].map(|()| Calls::default());
        let mut graph = TestGraph::new();
        graph.add("source", |node| {
            let calls = calls.clone();
            node.event("tick", on(&tick)).lambda(
                async_lambda!(move |_| { calls = calls.clone() } => {
                    calls.bump();
                    Ok(())
                }),
            )
        });
        graph.add("subscriber", |node| node.sink().observes(|_| {}));
        // The later-declared root runs first.
        graph.add("gate", |node| {
            held(node.sink(), &gate_entered, &release, &others)
        });
        graph.subscribe("source", 0, "subscriber");
        let mut w = TestWorker::over(graph);
        w.settle([w.update(), WorkerMessage::StartEventLoop]).await;
        assert_eq!(calls.count(), 1);

        w.send_many([w.update(), TestWorker::sinks()]);
        entered(&gate_entered).await;
        w.worker.cancel();
        match behind {
            Behind::Update => w.send(w.update()),
            Behind::Nothing => {}
            Behind::Stop => w.send(WorkerMessage::StopEventLoop),
        }
        w.drain();
        release.notify_one();
        let run = w.run().await;
        assert!(run.cancelled, "{behind:?}");
        w.sync().await;
        assert_eq!(calls.count(), source_calls, "{behind:?}");
        match behind {
            Behind::Update | Behind::Nothing => assert_fires(&mut w, &tick).await,
            Behind::Stop => {
                assert!(matches!(
                    w.drain().as_slice(),
                    [WorkerReport::Activity(WorkerActivity {
                        run: None,
                        event_loop: false,
                    })]
                ));
            }
        }
    }
}

/// A cancel between the bodies of two sources arms neither: the run is done again whole, and each
/// source then fires.
#[tokio::test]
async fn a_cancel_between_two_sources_arms_both_in_the_end() {
    let [a_tick, b_tick, body_entered, release] = [(); 4].map(|()| Arc::new(Notify::new()));
    let calls = Calls::default();
    let mut graph = TestGraph::new();
    for (name, tick) in [("source_a", &a_tick), ("source_b", &b_tick)] {
        graph.add(name, |node| {
            held(
                node.event("tick", on(tick)),
                &body_entered,
                &release,
                &calls,
            )
        });
    }
    graph.add("subscriber", |node| node.sink().observes(|_| {}));
    graph.subscribe("source_a", 0, "subscriber");
    graph.subscribe("source_b", 0, "subscriber");
    let mut w = TestWorker::over(graph);

    w.send_many([w.update(), WorkerMessage::StartEventLoop]);
    entered(&body_entered).await;
    w.worker.cancel();
    release.notify_one();
    assert!(w.run().await.cancelled);
    for _ in 0..2 {
        entered(&body_entered).await;
        release.notify_one();
    }
    assert!(!w.run().await.cancelled);
    assert_eq!(calls.count(), 3, "one, then both again");
    for tick in [&a_tick, &b_tick] {
        assert_fires(&mut w, tick).await;
    }
}

/// A clear ends the loop also where the next program merges behind it, as a document opened while
/// the worker is busy does: the loop was the old program's.
#[tokio::test]
async fn a_clear_merged_with_an_update_ends_the_loop() {
    let mut w = TestWorker::frames();
    w.settle([w.update(), WorkerMessage::StartEventLoop]).await;

    w.settle([WorkerMessage::Clear(1), w.update()]).await;
    let last = w.drain().into_iter().rfind(|report| {
        matches!(
            report,
            WorkerReport::Activity(_) | WorkerReport::Completed(_)
        )
    });
    assert!(
        matches!(
            last,
            Some(WorkerReport::Activity(WorkerActivity {
                run: None,
                event_loop: false,
            }))
        ),
        "{last:?}"
    );
    w.assert_no_run().await;
}

/// The loop stays on over a program that arms no event, so the edit that lets its source fire again
/// is enough: with the source disabled nothing runs at a tick, and enabled the subscriber does.
#[tokio::test]
async fn a_loop_that_arms_nothing_stays_on() {
    let tick = Arc::new(Notify::new());
    let mut graph = TestGraph::new();
    graph.add("source", |node| node.event("tick", on(&tick)));
    graph.add("subscriber", |node| node.sink().observes(|_| {}));
    graph.subscribe("source", 0, "subscriber");
    let mut w = TestWorker::over(graph);
    w.settle([w.update(), WorkerMessage::StartEventLoop]).await;

    w.graph.disable("source");
    w.settle([w.update()]).await;
    let last = w.drain().into_iter().rev().find_map(|report| match report {
        WorkerReport::Activity(activity) => Some(activity),
        WorkerReport::Completed(summary) => Some(summary.activity),
        _ => None,
    });
    assert_eq!(
        last,
        Some(WorkerActivity {
            run: None,
            event_loop: true
        })
    );
    w.graph.enable("source");
    w.settle([w.update()]).await;
    assert_fires(&mut w, &tick).await;
}
