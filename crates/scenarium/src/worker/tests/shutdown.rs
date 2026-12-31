use super::*;
use std::future;

use tokio::task;
use tokio::time::Instant;

/// Notifies as it is dropped, as a future that holds it is.
#[derive(Debug)]
struct NotifyOnDrop(Arc<Notify>);

impl Drop for NotifyOnDrop {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

/// A worker inside a run whose lambda never returns.
struct StuckWorker {
    w: TestWorker,
    /// Notified as the lambda's future is dropped.
    dropped: Arc<Notify>,
}

impl StuckWorker {
    async fn start() -> Self {
        let entered = Arc::new(Notify::new());
        let dropped = Arc::new(Notify::new());
        let mut graph = TestGraph::new();
        graph.add("stuck", |node| {
            let entered = Arc::clone(&entered);
            let dropped = Arc::clone(&dropped);
            node.sink().lambda(async_lambda!(
                move |_| {
                    entered = Arc::clone(&entered),
                    dropped = NotifyOnDrop(Arc::clone(&dropped)),
                } => {
                    let _dropped = dropped;
                    entered.notify_one();
                    future::pending::<()>().await;
                    Ok(())
                }
            ))
        });
        let w = TestWorker::over(graph);
        w.send_many([w.update(), TestWorker::sinks()]);
        timeout(PATIENCE, entered.notified())
            .await
            .expect("the run did not start");
        Self { w, dropped }
    }
}

/// `exit` drains the event tasks, dropping their futures, and publishes idle and its end before
/// returning; after that the worker refuses messages.
#[tokio::test]
async fn exit_waits_for_active_event_cleanup_and_the_idle_report() {
    let entered = Arc::new(Notify::new());
    let dropped = Arc::new(Notify::new());
    let mut w = TestWorker::frames();
    w.graph.edit_func("Frame Event", |func| {
        let entered = Arc::clone(&entered);
        let dropped = Arc::clone(&dropped);
        func.event_lambdas[0] = EventLambda::new(move |_state| {
            let entered = Arc::clone(&entered);
            let dropped = Arc::clone(&dropped);
            async move {
                let _dropped = NotifyOnDrop(dropped);
                entered.notify_one();
                future::pending::<()>().await;
            }
        });
    });

    w.settle([w.update(), WorkerMessage::StartEventLoop]).await;
    timeout(PATIENCE, entered.notified())
        .await
        .expect("the event future did not start");

    w.worker.exit(PATIENCE).await.unwrap();

    timeout(Duration::ZERO, dropped.notified())
        .await
        .expect("exit returned before the event's future was dropped");
    let reports = w.drain();
    assert!(
        matches!(
            reports.as_slice(),
            [
                ..,
                WorkerReport::Activity(WorkerActivity {
                    run: None,
                    event_loop: false,
                }),
                WorkerReport::Ended
            ]
        ),
        "exit returned before publishing idle, then its end: {reports:?}"
    );
    assert!(w.worker.send(WorkerMessage::Clear(1)).is_err());
}

#[tokio::test]
async fn exit_cancels_active_execution_before_joining() {
    let entered = Arc::new(Notify::new());
    let observed_cancel = Arc::new(AtomicBool::new(false));

    let mut graph = TestGraph::new();
    graph.add("wait for cancellation", |node| {
        let entered = Arc::clone(&entered);
        let observed_cancel = Arc::clone(&observed_cancel);
        node.sink()
            .lambda(FuncLambda::new(move |Invocation { ctx, .. }| {
                let cancel = ctx.cancel_flag();
                let entered = Arc::clone(&entered);
                let observed_cancel = Arc::clone(&observed_cancel);
                Box::pin(async move {
                    entered.notify_one();
                    loop {
                        if cancel.is_cancelled() {
                            observed_cancel.store(true, Ordering::SeqCst);
                            return Err(InvokeError::Cancelled);
                        }
                        task::yield_now().await;
                    }
                })
            }))
    });

    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), TestWorker::sinks()]);
    timeout(PATIENCE, entered.notified())
        .await
        .expect("execution did not start");

    w.worker.exit(PATIENCE).await.unwrap();

    assert!(observed_cancel.load(Ordering::SeqCst));
}

/// Dropping a `Worker` without `exit` still shuts it down: the task reports its end and drops its
/// callback, so none fires afterwards. The callback holds a sender whose receiver closes exactly when it is dropped,
/// proving this without a wait. The callback is the subject, so this wires a raw worker.
#[tokio::test]
async fn drop_without_exit_shuts_down_cleanly() {
    let reports = Calls::default();
    let (sentinel, callback_dropped) = oneshot::channel::<()>();
    {
        let counter = reports.clone();
        let worker = Worker::new(move |report| {
            let _alive = &sentinel;
            assert!(matches!(report, WorkerReport::Ended), "{report:?}");
            counter.bump();
        });
        let (reply, ack) = oneshot::channel();
        worker.send(WorkerMessage::Sync { reply }).unwrap();
        ack.await.unwrap();
    }

    timeout(PATIENCE, callback_dropped)
        .await
        .expect("the dropped worker kept its callback")
        .expect_err("the callback's sender closes unused");
    assert_eq!(reports.count(), 1, "its end alone");
}

/// `exit` gives up on a lambda that never returns: at the deadline it aborts the task and says
/// so, where it waited for good. Under paused time the deadline passes as soon as nothing runs.
#[tokio::test(start_paused = true)]
async fn exit_gives_up_on_a_lambda_that_never_returns() {
    let StuckWorker { mut w, .. } = StuckWorker::start().await;
    let patience = Duration::from_secs(10);
    let asked = Instant::now();
    let exited = w.worker.exit(patience).await;
    assert!(matches!(exited, Err(ExitError::TimedOut)), "{exited:?}");
    assert_eq!(asked.elapsed(), patience);
}

/// An `exit` dropped while it waits leaves the task to the worker, whose drop aborts it: the
/// stuck lambda's future goes only then.
#[tokio::test]
async fn a_dropped_exit_leaves_the_task_to_the_workers_drop() {
    let StuckWorker { mut w, dropped } = StuckWorker::start().await;
    tokio::select! {
        biased;
        exited = w.worker.exit(PATIENCE) => panic!("the stuck task ended: {exited:?}"),
        () = task::yield_now() => {}
    }
    timeout(Duration::ZERO, dropped.notified())
        .await
        .expect_err("the dropped exit aborted the task");
    drop(w);
    timeout(PATIENCE, dropped.notified())
        .await
        .expect("the dropped worker left its task running");
}

/// A func lambda's panic ends the worker, which says so last, and `exit` hands it back for the host
/// to resume.
#[tokio::test]
async fn a_func_lambda_panic_ends_the_worker_with_it() {
    let mut graph = TestGraph::new();
    graph.add("boom", |node| {
        node.sink()
            .lambda(async_lambda!(|_| { panic!("node lambda failed") }))
    });
    let mut w = TestWorker::over(graph);
    w.send_many([w.update(), TestWorker::sinks()]);
    assert!(matches!(w.ended().await, Some(WorkerReport::Ended)));

    assert_panicked_with(w.worker.exit(PATIENCE).await, "node lambda failed");
}
