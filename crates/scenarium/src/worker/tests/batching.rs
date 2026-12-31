use super::*;
use std::iter;

#[tokio::test]
async fn clear_resets_the_execution_graph() {
    let mut w = TestWorker::frames();
    w.settle([w.update()]).await;
    w.send(w.fire("Frame Event", 0));
    assert_eq!(w.run().await.logs(), ["1"]);

    // After Clear the frame event has no subscribers, so nothing runs.
    let fire = w.fire("Frame Event", 0);
    w.settle_without_run([WorkerMessage::Clear(1), fire]).await;
}

/// Scan-then-commit ordering: `Clear` zeroes the execution graph, `Update` queues a replacement,
/// and the commit reports the one by its number, then the other, so the run asked for behind them is the
/// replacement's.
#[tokio::test]
async fn clear_then_update_in_one_batch_applies_the_update() {
    let mut w = TestWorker::frames();

    w.send_many([WorkerMessage::Clear(7), w.update(), TestWorker::sinks()]);

    assert!(matches!(w.report().await, WorkerReport::Cleared(7)));
    assert!(matches!(w.report().await, WorkerReport::Installed { .. }));
    let run = w.run().await;
    assert_eq!(run.executed_node_count, 3);
    assert_eq!(run.logs(), ["1"]);
}

#[tokio::test]
async fn update_then_clear_in_one_batch_leaves_the_graph_cleared() {
    let mut w = TestWorker::frames();

    let batch = [
        w.update(),
        WorkerMessage::Clear(1),
        w.fire("Frame Event", 0),
    ];
    w.settle_without_run(batch).await;
}

/// An empty batch must not panic, hang, or desynchronize the worker.
#[tokio::test]
async fn an_empty_batch_is_a_noop() {
    let w = TestWorker::over(TestGraph::new());

    w.send_many(iter::empty::<WorkerMessage>());

    // A subsequent Sync still fires, so the worker is alive.
    w.sync().await;
}

#[tokio::test]
async fn every_sync_in_a_batch_fires() {
    let w = TestWorker::over(TestGraph::new());
    let (reply_a, ack_a) = oneshot::channel();
    let (reply_b, ack_b) = oneshot::channel();

    w.send_many([
        WorkerMessage::Sync { reply: reply_a },
        WorkerMessage::Sync { reply: reply_b },
    ]);

    for (ack, which) in [(ack_a, "first"), (ack_b, "second")] {
        timeout(PATIENCE, ack)
            .await
            .unwrap_or_else(|_| panic!("the {which} Sync never fired"))
            .unwrap_or_else(|_| panic!("the {which} sender was dropped"));
    }
}

/// Messages ready at the same wake reduce into one batch, so the superseded update never runs.
#[tokio::test(flavor = "current_thread")]
async fn messages_ready_at_one_wake_reduce_together() {
    let mut w = TestWorker::printing("first");
    let first = w.graph.program();
    w.send(WorkerMessage::Update {
        compiled: Arc::clone(&first),
    });
    w.send(TestWorker::sinks());

    w.graph = TestWorker::print_graph("second");
    let second = w.graph.program();
    let second_print = w.id("Print");
    w.send(WorkerMessage::Update {
        compiled: Arc::clone(&second),
    });
    w.send(TestWorker::sinks());

    let run = w.run().await;
    assert!(!Arc::ptr_eq(w.installed(), &first));
    assert!(Arc::ptr_eq(w.installed(), &second));
    assert!(w.installed().contains(second_print));
    assert_eq!(run.logs(), ["second"]);
    w.assert_no_run().await;
}
