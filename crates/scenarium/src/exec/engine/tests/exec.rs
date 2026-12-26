use super::*;
use crate::exec::report::node_status::NodeExecStatus;
use crate::exec::report::run_reporter::RunPhase;

use std::hint;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A pure source whose value a test can move under it: a pure node's digest does not notice, so
/// the cached value stands until something re-keys it.
fn shifting_source(cell: Arc<AtomicI64>) -> impl FnOnce(NodeSpec) -> NodeSpec {
    move |n: NodeSpec| {
        n.pure()
            .cache(CacheMode::ALWAYS)
            .output(DataType::Int)
            .compute(move |_| cell.load(Ordering::Relaxed).into())
    }
}

#[tokio::test]
async fn simple_compute() {
    let b = Arc::new(AtomicI64::new(5));
    let mut g = TestGraph::new();
    g.add("a", shifting_source(Arc::new(AtomicI64::new(2))));
    g.add("b", shifting_source(Arc::clone(&b)));
    g.add("sum", |n| n.sum().cache(CacheMode::ALWAYS));
    g.add("mult", |n| n.mult().cache(CacheMode::ALWAYS));
    g.add("print", NodeSpec::records);
    g.wire("a", "sum");
    g.wire("b", ("sum", 1));
    g.wire("sum", "mult");
    g.wire("b", ("mult", 1));
    g.wire("mult", "print");

    let mut e = TestEngine::over(g);
    let run = e.run_sinks().await;
    assert_eq!(run.logs(), ["35"], "sum = 2 + 5 = 7, mult = 7 * 5 = 35");

    // Moving external state does not recompute: `b` is pure, so its digest is stable.
    b.store(7, Ordering::Relaxed);
    let run = e.run_sinks().await;
    assert_eq!(run.logs(), ["35"], "a pure node does not re-read the world");

    // Declaring `b` impure re-keys it: now it re-reads on every run.
    e.edit(|g| g.edit_func("b", |func| func.behavior = FuncBehavior::Impure));
    let run = e.run_sinks().await;
    assert_eq!(run.logs(), ["63"], "sum = 2 + 7 = 9, mult = 9 * 7 = 63");
}

#[tokio::test]
async fn schedule_stable_across_repeated_runs() {
    let mut e = TestEngine::over(TestGraph::sample());

    // Three runs held at once: an outcome is a snapshot, so they can be compared.
    let run1 = e.run_sinks().await;
    let run2 = e.run_sinks().await;
    let run3 = e.run_sinks().await;

    // The first run executes everything; runs 2 and 3 must schedule identically, guarding that the
    // reused per-run buffers are reset cleanly.
    assert_eq!(run1.ran(), ["get_b", "get_a", "sum", "mult", "Print"]);
    assert_eq!(run2.ran(), ["Print"]);
    assert_eq!(run2.ran(), run3.ran());
    assert_eq!(
        run2.cached(),
        ["get_a", "get_b", "mult", "sum"],
        "everything the second run did not re-run was served from cache"
    );

    // The cached product stays correct every run: sum(1 + 11 = 12) * get_b(11) = 132.
    assert_eq!(e.output_i64("mult", 0), Some(132));
}

/// Output buffers are wiped before a re-running node is invoked, so an unwritten output cannot
/// retain a prior run's value. This sink has no demanded outputs, so leaving one port `Unbound`
/// is valid.
#[tokio::test]
async fn unwritten_output_port_is_cleared_before_reexecution() {
    use crate::async_lambda;

    let invocations = Arc::new(AtomicUsize::new(0));
    let mut g = TestGraph::new();
    g.add("partial_writer", |n| {
        let invocations = Arc::clone(&invocations);
        n.pure()
            .sink()
            // Const-bound below; changing that const re-keys the digest between runs.
            .optional(DataType::Int)
            .output(DataType::Int)
            .output(DataType::Int)
            // Retained so the in-place buffer reuse is observable at all.
            .cache(CacheMode::ALWAYS)
            .lambda(async_lambda!(
                move |Invocation { outputs, .. }| { invocations = Arc::clone(&invocations) } => {
                    let run = invocations.fetch_add(1, Ordering::Relaxed);
                    outputs[0] = ConstValue::Int(100 + i64::try_from(run).unwrap()).into();
                    if run == 0 {
                        // Only the first run writes the second port.
                        outputs[1] = ConstValue::Int(20).into();
                    }
                    Ok(())
                }
            ))
    });
    g.constant("partial_writer", 0, 0i64);

    let mut e = TestEngine::over(g);

    let run = e.run_sinks().await;
    assert!(run.errored().is_empty());
    assert_eq!(e.output_i64("partial_writer", 0), Some(100));
    assert_eq!(
        e.output_i64("partial_writer", 1),
        Some(20),
        "run 1 writes both"
    );

    // Invalidate the pure node while keeping its resident buffer. Run 2 writes only port 0, so
    // port 1 must not retain run 1's value.
    e.edit(|g| g.constant("partial_writer", 0, 1i64));
    let run = e.run_sinks().await;

    assert!(run.errored().is_empty());
    assert_eq!(
        e.output_i64("partial_writer", 0),
        Some(101),
        "port 0 rewritten"
    );
    assert!(
        matches!(e.output("partial_writer", 1), Some(DynamicValue::Unbound)),
        "the unwritten port is cleared before invoke, not left holding 20"
    );
}

#[tokio::test]
async fn executed_nodes_reported() {
    let mut e = TestEngine::over(TestGraph::sample());

    let run = e.run_sinks().await;

    assert_eq!(run.ran(), ["get_b", "get_a", "sum", "mult", "Print"]);
    assert_eq!(run.executed_node_count, 5);
    assert!(run.errored().is_empty());
    assert!(run.missing_inputs().is_empty());

    for name in run.ran() {
        assert!(
            matches!(run.status(name), Some(NodeExecStatus::Executed { .. })),
            "{name}"
        );
    }
}

/// A node's time is its own lambda's: one that spins for 5 ms reports at least those and at most
/// what the whole run took, the same in its status and in its live progress.
#[tokio::test]
async fn a_node_reports_the_time_its_lambda_took() {
    let spin = Duration::from_millis(5);
    let mut g = TestGraph::new();
    g.add("spin", |n| {
        n.sink().observes(move |_| {
            let start = Instant::now();
            while start.elapsed() < spin {
                hint::spin_loop();
            }
        })
    });
    let mut e = TestEngine::over(g);

    let start = Instant::now();
    let ReportedRun { run, progress } = e.run_sinks_reporting().await;
    let total = start.elapsed().as_secs_f64();

    let Some(&NodeExecStatus::Executed { elapsed_secs }) = run.status("spin") else {
        panic!("{:?}", run.status("spin"));
    };
    assert!(elapsed_secs >= spin.as_secs_f64(), "{elapsed_secs}");
    assert!(elapsed_secs <= total, "{elapsed_secs} of {total}");
    let Some((_, RunPhase::Succeeded { elapsed_secs: live })) = progress.last() else {
        panic!("{progress:?}");
    };
    assert_eq!(live.to_bits(), elapsed_secs.to_bits());
}
