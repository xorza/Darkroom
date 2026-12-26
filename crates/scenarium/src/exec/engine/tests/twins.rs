//! Twins: a node whose digest an earlier node of the run shares takes that node's values.

use std::sync::atomic::{AtomicI64, Ordering};

use common::TempDir;

use super::*;
use crate::decl::cache_mode::Keep;
use crate::decl::func::event_lambda::EventLambda;

/// `src -> double` and its twin `double_2`, a second node of the same func on the same input, each
/// into a sink that adds what it reads to a total. The run invokes the func once: the twin takes
/// its 6, so the sinks read 6 each (total 12). `double_2` leads, as the planner's stack walks the
/// roots from the last placed, `sink_d`, down, and so reaches `sink_b` before `sink_a`. An impure
/// node has no digest, so its twin still runs.
#[tokio::test]
async fn a_twin_takes_its_leaders_values_and_runs_nothing() {
    let calls = Calls::default();
    let noisy = Calls::default();
    let total = Arc::new(AtomicI64::new(0));
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.pure().output(DataType::Int).compute(|_| 3.into())
    });
    g.add("double", |n| {
        n.pure()
            .input(DataType::Int)
            .output(DataType::Int)
            .compute(calls.counting(|inputs| (inputs[0].as_i64().unwrap() * 2).into()))
    });
    g.instance("double_2", "double");
    g.add("noisy", |n| {
        n.input(DataType::Int)
            .output(DataType::Int)
            .compute(noisy.returning(1))
    });
    g.instance("noisy_2", "noisy");
    for (from, sink) in [
        ("double", "sink_a"),
        ("double_2", "sink_b"),
        ("noisy", "sink_c"),
        ("noisy_2", "sink_d"),
    ] {
        let total = Arc::clone(&total);
        g.add(sink, |n| {
            n.sink().input(DataType::Int).observes(move |inputs| {
                total.fetch_add(inputs[0].as_i64().unwrap(), Ordering::Relaxed);
            })
        });
        g.wire("src", from);
        g.wire(from, sink);
    }
    let mut e = TestEngine::over(g);
    let run = e.run_sinks().await;
    assert_eq!(calls.count(), 1, "the twin runs nothing");
    assert_eq!(noisy.count(), 2, "an impure node has no digest to share");
    assert_eq!(total.load(Ordering::Relaxed), 6 + 6 + 1 + 1);
    assert_eq!(
        run.ran(),
        [
            "src", "noisy_2", "sink_d", "noisy", "sink_c", "double_2", "sink_b", "sink_a"
        ]
    );
    assert_eq!(run.cached(), ["double"]);
}

/// A leader that fails leaves its twin skipped as identical, and each sink as errored upstream, so
/// neither reads a value; the func ran once. `double_2` leads as above: it fails and `double` is
/// skipped.
#[tokio::test]
async fn a_failed_leader_skips_its_twin() {
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.pure().output(DataType::Int).compute(|_| 3.into())
    });
    g.add("double", |n| {
        n.pure().input(DataType::Int).output(DataType::Int)
    });
    g.instance("double_2", "double");
    for (from, sink) in [("double", "sink_a"), ("double_2", "sink_b")] {
        g.add(sink, |n| n.sink().input(DataType::Int));
        g.wire("src", from);
        g.wire(from, sink);
    }
    g.fails("double", "boom");
    let mut e = TestEngine::over(g);
    let run = e.run_sinks().await;
    assert!(
        matches!(run.error("double_2"), Some(RunError::Invoke(error)) if error.to_string() == "boom"),
        "{:?}",
        run.error("double_2")
    );
    assert!(matches!(run.error("double"), Some(RunError::SkippedTwin)));
    for sink in ["sink_a", "sink_b"] {
        assert!(
            matches!(run.error(sink), Some(RunError::SkippedUpstream)),
            "{sink}"
        );
    }
    assert_eq!(run.ran(), ["src"]);
}

/// A twin that saves to disk writes a blob of its own: with its leader gone, a fresh engine on the
/// folder serves the twin and invokes the func no more. `double_2` leads as above, so `double` is
/// the twin.
#[tokio::test]
async fn a_twin_saves_a_blob_of_its_own() {
    let dir = TempDir::new("scenarium-twin-blob");
    let calls = Calls::default();
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.pure().output(DataType::Int).compute(|_| 3.into())
    });
    g.add("double", |n| {
        n.pure()
            .cache(CacheMode {
                ram: Keep::Never,
                disk: true,
            })
            .input(DataType::Int)
            .output(DataType::Int)
            .compute(calls.counting(|inputs| (inputs[0].as_i64().unwrap() * 2).into()))
    });
    g.instance("double_2", "double");
    g.cache(
        "double_2",
        CacheMode {
            ram: Keep::Never,
            disk: true,
        },
    );
    for (from, sink) in [("double", "sink_a"), ("double_2", "sink_b")] {
        g.add(sink, |n| n.sink().input(DataType::Int));
        g.wire("src", from);
        g.wire(from, sink);
    }
    let mut e = TestEngine::over(g).with_disk_store(dir.path());
    let run = e.run_sinks().await;
    assert_eq!(run.cached(), ["double"], "the twin");
    assert_eq!(calls.count(), 1);

    e.edit(|g| {
        g.remove("sink_b");
        g.remove("double_2");
    });
    let mut e = e.reopen();
    let run = e.run_sinks().await;
    assert_eq!(run.cached(), ["double"]);
    assert_eq!(run.ran(), ["sink_a"]);
    assert_eq!(calls.count(), 1);
}

/// Clearing a node clears the twin that would serve it again: `double` and `double_2` hold one
/// value, so an eviction of either names both and both sinks, and the next run computes it anew.
#[tokio::test]
async fn an_eviction_reaches_a_twin() {
    let calls = Calls::default();
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.pure().output(DataType::Int).compute(|_| 3.into())
    });
    g.add("double", |n| {
        n.pure()
            .cache(CacheMode::ALWAYS)
            .input(DataType::Int)
            .output(DataType::Int)
            .compute(calls.counting(|inputs| (inputs[0].as_i64().unwrap() * 2).into()))
    });
    g.instance("double_2", "double");
    g.cache("double_2", CacheMode::ALWAYS);
    for (from, sink) in [("double", "sink_a"), ("double_2", "sink_b")] {
        g.add(sink, |n| n.sink().input(DataType::Int));
        g.wire("src", from);
        g.wire(from, sink);
    }
    let mut e = TestEngine::over(g);
    let mut cone = ["double", "double_2", "sink_a", "sink_b"].map(|name| e.id(name));
    cone.sort_unstable();

    e.run_sinks().await;
    assert_eq!(calls.count(), 1);
    for (evicted, runs) in [("double", 2), ("double_2", 3)] {
        let eviction = e.evict([evicted]).await;
        assert!(eviction.failures.is_empty());
        assert_eq!(eviction.evicted, cone, "{evicted}");
        e.run_sinks().await;
        assert_eq!(calls.count(), runs, "{evicted}");
    }
}

/// Twins read on different outputs still run once: the leader makes what either is read for, 3 x 2
/// and 3 x 3, and each sink reads its own.
#[tokio::test]
async fn twins_read_on_different_outputs_run_once() {
    let calls = Calls::default();
    let counted = calls.clone();
    let mut g = TestGraph::new();
    g.add("src", |n| {
        n.pure().output(DataType::Int).compute(|_| 3.into())
    });
    g.add("pair", |n| {
        n.pure()
            .input(DataType::Int)
            .output(DataType::Int)
            .output(DataType::Int)
            .lambda(async_lambda!(
                move |Invocation { inputs, demand, outputs, .. }| { calls = counted.clone() } => {
                    calls.bump();
                    let value = inputs[0].as_i64().unwrap();
                    for (idx, factor) in [2, 3].into_iter().enumerate() {
                        if !demand[idx].is_skip() {
                            outputs[idx] = ConstValue::Int(value * factor).into();
                        }
                    }
                    Ok(())
                }
            ))
    });
    g.instance("pair_2", "pair");
    for name in ["pair", "pair_2"] {
        g.wire("src", name);
    }
    g.add("sink_a", NodeSpec::records);
    g.add("sink_b", NodeSpec::records);
    g.wire("pair", "sink_a");
    g.wire(("pair_2", 1), "sink_b");
    let mut e = TestEngine::over(g);

    let run = e.run_sinks().await;
    assert_eq!(calls.count(), 1);
    let mut logs = run.logs();
    logs.sort_unstable();
    assert_eq!(logs, ["6", "9"]);
    let cached = run.cached();
    assert!(cached == ["pair"] || cached == ["pair_2"], "{cached:?}");
}

/// A root runs though an equal node ran before it: a sink acts, a seeded node was asked for, and an
/// event source arms events of its own. Each pair is one pure func on no input, so of one digest.
#[tokio::test]
async fn a_root_runs_beside_its_twin() {
    let pair = |calls: &Calls, spec: fn(NodeSpec) -> NodeSpec| {
        let body = calls.returning(3);
        let mut g = TestGraph::new();
        g.add("one", |n| {
            spec(n.pure().output(DataType::Int)).compute(body)
        });
        g.instance("two", "one");
        g
    };
    let both = |run: &RunRecord| {
        let mut ran: Vec<String> = run.ran().into_iter().map(str::to_owned).collect();
        ran.sort_unstable();
        ran
    };

    let calls = Calls::default();
    let mut e = TestEngine::over(pair(&calls, NodeSpec::sink));
    assert_eq!(both(&e.run_sinks().await), ["one", "two"]);
    assert_eq!(calls.count(), 2, "sinks");

    let calls = Calls::default();
    let mut g = pair(&calls, |n| n);
    g.add("reader", NodeSpec::records);
    g.wire("one", "reader");
    let mut e = TestEngine::over(g);
    let two = e.id("two");
    let run = e
        .run(RunSeeds {
            sinks: true,
            program_ids: vec![two],
            ..RunSeeds::default()
        })
        .await;
    assert_eq!(both(&run), ["one", "reader", "two"]);
    assert_eq!(calls.count(), 2, "a seeded node beside its twin");

    let calls = Calls::default();
    let mut g = pair(&calls, |n| {
        n.event("tick", EventLambda::new(|_state| async move {}))
    });
    g.add("listener", NodeSpec::sink);
    for name in ["one", "two"] {
        g.subscribe(name, 0, "listener");
    }
    let mut e = TestEngine::over(g);
    let ticks = ["one", "two"].map(|name| e.graph.event(name, 0));
    let run = e.run_event_sources().await;
    assert_eq!(both(&run), ["one", "two"]);
    assert_eq!(calls.count(), 2, "event sources");
    assert_eq!(run.armed_events.len(), 2);
    for tick in ticks {
        assert!(run.armed_events.contains(&tick), "{tick:?}");
    }
}
